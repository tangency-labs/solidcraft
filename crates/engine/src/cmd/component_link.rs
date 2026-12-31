//! Linked components whose bodies come from a design (Insert Design) or a STEP source.
//!
//! The linked design is opened and evaluated on its own, and its solid bodies, as placed in it,
//! join a new component through an Import feature (exact B-rep, kept in this design so it opens
//! without the part file). The link remembers the absolute file in a session and a path relative
//! to the design's folder on disk; Update Links reads it again and replaces the Import feature's
//! bodies, and Break Link brings the design's history in and forgets the file. The bodies' faces are named after the names
//! the design gives them (`Feature::link_faces`), so a joint on a linked face stays on that face
//! when the design changes, as it would inside the design, and reports it when the face is gone.
//!
//! A link keeps the components of a linked design that has some as components inside the linked
//! one (a linked subassembly), and each occurrence of it is rigid or flexible
//! (`component_link_tree`).

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{Value, json};
use solidcraft_doc::config::RowKey;
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::linked_face_numbers::{FaceNumbers, Numbered};
use solidcraft_doc::{DesignLink, Document, FeatureKind, LinkedBodyProperties, MeshData, UserMaterial};

use super::CommandSpec;
use super::design_link::{
    CycleWalkCache, LinkState, absolute, check_component_cycles, check_component_cycles_cached, component_cycle_error, inside_design_folder,
    link_presence, link_stat, link_target, read_linked_file, real_file, resolve, same_file, same_link_target, stored,
};
use crate::params::{bad, move3, str_};
use crate::schema::component_link::{
    BreakLinkParams, BreakLinkResult, CopiesParams, CopiesResult, DesignInserted, ExtractParams, ExtractResult, InsertDesignParams,
    InsertDesignResult, JointDeviation, JointDiagnostic, LinkFailure, LinkInfo, LinkModeParams, LinkModeResult, LinkSource, LinksParams, LinksResult,
    MovedOccurrence, RelinkParams, RelinkResult, RemovedMotionLink, ReplaceWithLinkParams, ReplaceWithLinkResult, SetLinkParametersParams,
    SetLinkParametersResult, UpdateLinksParams, UpdateLinksResult,
};
use crate::schema::{Contract, TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

#[path = "component_extract.rs"]
mod extract;
#[path = "link_parameters.rs"]
mod link_parameters;
#[path = "link_reads_cache.rs"]
mod link_reads_cache;
pub(super) use extract::extract as extract_component;
pub(super) use extract::extract_for_split;
pub(super) use extract::file_in_use;
pub(super) use extract::references;
pub(super) use extract::same_shape;
pub(super) use extract::touched;
pub(crate) use extract::unlinked;
#[path = "component_link_tree.rs"]
mod tree;
use link_parameters::{LinkParameters, link_parameters, parameters_json, parameters_map, with_parameters};

#[path = "robot_links.rs"]
pub(super) mod robot_links;

#[cfg(test)]
#[path = "component_relink_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod relink_tests;

#[cfg(test)]
#[path = "component_link_reads_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod reads_tests;

#[cfg(test)]
#[path = "component_link_tree_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tree_tests;

#[cfg(test)]
#[path = "component_link_materials_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod materials_tests;

const INSERT_DESIGN_CONTRACT: TypedContract<InsertDesignParams> = TypedContract::new();
const UPDATE_LINKS_CONTRACT: TypedContract<UpdateLinksParams> = TypedContract::new();
const RELINK_CONTRACT: TypedContract<RelinkParams> = TypedContract::new();
const BREAK_LINK_CONTRACT: TypedContract<BreakLinkParams> = TypedContract::new();
const SET_LINK_PARAMETERS_CONTRACT: TypedContract<SetLinkParametersParams> = TypedContract::new();
const EXTRACT_CONTRACT: TypedContract<ExtractParams> = TypedContract::new();
const COPIES_CONTRACT: TypedContract<CopiesParams> = TypedContract::new();
const REPLACE_WITH_LINK_CONTRACT: TypedContract<ReplaceWithLinkParams> = TypedContract::new();
const LINKS_CONTRACT: TypedContract<LinksParams> = TypedContract::new();
const LINK_MODE_CONTRACT: TypedContract<LinkModeParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("component.insert_design", "Insert Design", crate::checked!("component.insert_design", insert_design)).begins_edit()
        .at("SOLID", "ASSEMBLE")
        .icon("component")
        .contract(&INSERT_DESIGN_CONTRACT)
        .output(output_schema_for::<InsertDesignResult>)
        .params(
        "path: a .sc design, or a file an installed importer plugin reads (format?: its plugin.entry, default the importer that claims the extension; options?: its declared options) → a new component linked to it, holding its solid bodies as placed in that design, its canvases and decals where the design shows them, and a copy of its design properties; \
         document?: the design itself, as its JSON, for a design open in the session that has no file yet: its bodies come in as they are and the link names no file (not with path); \
         configuration?: a row name or id (null or omitted: the saved source state); configuration_identity?: expected row creation identity, an unsigned integer or null for a legacy row without one (requires an explicit non-null configuration; omitted: unchecked); \
         parameters?: {name: expression} values to build the design with on top of the row (kept with the link; refused outside the limits the design declares); \
         name? (default: the design's name); parent?: component id or name (default: the active one); \
         translate?: [x,y,z] in mm from the destination parent's origin (default [0,0,0], also with reuse); \
         axis?: [x,y,z], angle?: radians (a plain number; the reply adds angle_note saying so) or \"30 deg\", origin?: [x,y,z]; \
         matrix?: [12 or 16 numbers] (row-major 3x4 or 4x4, its translation column numbers or length expressions; component.list's transform is column-major: transpose it) or to_matrix?: [12 or 16 numbers]; \
         tolerance?: largest accepted |RᵀR − I| (default 1e-9, at most 1e-3); \
         reuse?: bool (default false): insert a free occurrence, reusing an existing link to the same file and configuration when available; \
         structure?: bool (default false: every body goes into the one new component, whatever components the design has; true: a \
         design with components of its own (an assembly) comes in as a subassembly: its components and their occurrences are kept as \
         components inside the new one, each with its part properties, and stay where that design has them, so it moves as one \
         (rigid; a joint made here to one of its components moves the whole of it) → subcomponents); \
         flexible?: bool (default false: rigid; true: the components are kept as with `structure`, and this occurrence is flexible: \
         the design's own joints are joints here too, on \
         this occurrence's own copy of its components, named as there or `<occurrence>: <name>` where the name is taken, so \
         joint.drive moves them; each occurrence is rigid or flexible on its own and has its own pose; also with reuse; a design \
         without joints stays rigid) → joints; with reuse and a link to the file there already → occurrence, component, and \
         warnings when `structure` is not how that link keeps the design (component.link_mode changes a link); a design with more \
         components than a link keeps (5000, or 20000 occurrences) is refused with `structure: true`, and with `flexible` alone \
         comes in as one component, with a warning",
    ),
    CommandSpec::new("component.update_links", "Update Links", crate::checked!("component.update_links", update_links))
        .icon("update")
        .contract(&UPDATE_LINKS_CONTRACT)
        .output(output_schema_for::<UpdateLinksResult>)
        .params(
        "component?: id or name (default: every linked component); components?: a list of ids or names, which goes on past a design it \
         cannot read (that one keeps its bodies, is named in failed and gets a warning); linked_bodies?: all|folder (a linked design that \
         was itself saved without the bodies of its linked designs: which of those files are read for them; default all; folder: only \
         files in this design's folder or the linked design's own, and a linked design reaching further is not read); keep_units?: \
         bool (default false: a STEP part saved by a version that read an inch as 1 mm gets its real size; true: it keeps the size it was \
         saved with, also where its file changed); allow_failing_features?: \
         bool (default false: refuses a linked design with a failing feature; true: updates from surviving solid bodies and records failing \
         features in warnings) — reads the linked design or STEP files again and replaces \
         their bodies where they changed, and their part properties (part number, revision…) where the design changed them and this \
         design did not, as one undo step; → updated, unchanged, failed ([{component, name, error}]), warnings (also \
         features that newly fail and joints whose faces are gone or that no longer solve); a file an importer plugin read is read again by that plugin when its bytes changed, not when they did not, and not at all, with no plugin run, while it is outside the design's folder and its folder is not allowed (Preferences, General); a plugin that is gone, turned off or not the one named keeps the bodies and is named in failed; a KiCad board opened from a .kicad_pcb is read again by SolidCraft with the options it was opened with, replacing the component's bodies, under the same folder rule",
    ),
    CommandSpec::new("component.relink", "Relink Source", crate::checked!("component.relink", relink))
        .icon("update")
        .contract(&RELINK_CONTRACT)
        .output(output_schema_for::<RelinkResult>)
        .params(
        "component: id or name of a linked component; path: a saved design (.sc or .json); configuration?: row name or id, null to follow the saved source state (omitted: keep the selection for the same file, otherwise follow the new file); parameters?: {name: expression} (omitted: keep the link's for the same file; null clears them) — replaces the source and linked bodies for all its occurrences, preserving identities and placements; names?: \"keep\" (default) leaves the body names as relinking always did (replaced only when the new source has another number of bodies), \"sync\" takes the new source's body names, renames what other features, materials and appearances keep under the old names with them, and gives the linked feature the source design's name when it still has its component's (component and placement names stay yours; only for the whole component, a placement relinked on its own shows a component made from the new source); occurrence?: one of its placements — when it has others, only that placement comes to show the design, as a placement of the component already linked to it or of a new one under the same parent, keeping its position and joints (component is then the one it shows, previous_component the one it showed); structure?: bool (default: as the link is; true keeps the design's own components as components inside the linked one, as component.insert_design does, false puts every body into the linked component itself; with occurrence it is for a link made new, one that is there stays as it is); flexible?: bool (default: each occurrence as it is; see component.insert_design; with occurrence: that occurrence, which comes rigid without it, since its joints and its pose were its old design's; a joint of this design that is on an occurrence inside it stays where it is, as a frame on the occurrence, and is named in warnings); returns path, previous_path, warnings, joint_errors, joint_conflicts, joint_deviations, moved_occurrences, removed_joints and removed_motion_links (each joint and motion link the relink removed, with why)",
    ),
    CommandSpec::new(
        "component.set_link_parameters",
        "Set Link Parameters",
        crate::checked!("component.set_link_parameters", link_parameters::set_link_parameters),
    )
    .begins_edit()
    .icon("update")
    .contract(&SET_LINK_PARAMETERS_CONTRACT)
    .output(output_schema_for::<SetLinkParametersResult>)
    .params(
        "component: id or name of a component linked to a design; parameters: the design's parameter names to expressions ({\"length\": \"800 mm\"}; null or {} clears them); merge?: bool (default false: the given parameters replace the link's; true: change only these) → component, parameters, updated. Replaces the link's parameters and builds the part again with them on top of its configuration row, as one undo step; a value outside the limits the design declares (a parameter_range or allowed-values configuration rule) is refused naming the rule and nothing changes",
    ),
    CommandSpec::new("component.link_mode", "Change Link Mode", crate::checked!("component.link_mode", link_mode))
        .icon("chain")
        .contract(&LINK_MODE_CONTRACT)
        .output(output_schema_for::<LinkModeResult>)
        .params(
        "component: id or name of a linked component; occurrence?: id or name of one of its occurrences, to make that one flexible or rigid \
         (default: every occurrence); structure?: bool (keep the linked design's own components as components inside it; default: as \
         the link is); flexible?: bool (true: the linked design's joints are joints here too, on that occurrence's own copy of its \
         components, so they move by them there and two occurrences can stand in different poses; false: rigid, it moves as one and \
         shows the design as it was saved, which needs no reading of the design; default: each occurrence as it is; needs structure) \
         — changes how the link keeps its design, reading the design again except to make an occurrence rigid, as one undo step → \
         component, structure, flexible (the flexible occurrences, by id), subcomponents, joints (the design's joints each flexible \
         occurrence has; 0 when none is flexible), warnings (also when the design has no components to keep, or no joints, so nothing is flexible)",    ),
    CommandSpec::new("component.break_link", "Break Link", crate::checked!("component.break_link", break_link))
        .icon("break")
        .contract(&BREAK_LINK_CONTRACT)
        .output(output_schema_for::<BreakLinkResult>)
        .params(
        "component: id or name of a linked component — its design's history comes in and becomes the component's own, as one \
         undo step: features, sketches, subcomponents and their joints and motion, looks, and the user parameters they use \
         (renamed `w_2` when this design has a `w`); the component keeps its id, name, placements (all of them stay placements \
         of this one component), joints and the looks given here; links inside that design are broken the same way, so nothing \
         stays linked; the design's drawings keep their dimensions, balloons and annotations on the part's edges and \
         faces, and warnings name a drawing with references the history doesn't build or on a body in a subcomponent \
         the part places more than once. A design that can't be read \
         (missing, unreadable, not allowed) or whose history can't come in keeps its \
         bodies as they are, without history, and warnings say which file and why; a STEP file or a file an importer read has \
         no history and keeps its bodies. A link that keeps the design's components is the exception: its components \
         are already components of this design, so they stay as ordinary components with the bodies the link read \
         and its history is not brought in (its components would come a second time; a notice says so), after every \
         flexible occurrence is made rigid: warnings name the joints that removes, and say that the components, held by \
         the link before, can now move on their own. Returns path, history (whether it came in), features, components, \
         parameters, renamed_parameters [{from, to}], nested_links, notices and warnings",
    ),
    CommandSpec::new("component.extract", "Extract to File", crate::checked!("component.extract", extract::extract))
        .icon("export")
        .contract(&EXTRACT_CONTRACT)
        .output(output_schema_for::<ExtractResult>)
        .params(
        "component: id or name of a component that is not linked; path: the .sc design to write → its history, subcomponents and their joints \
         move to that design, and the component becomes linked to it. A shared part linked to a file keeps its other placements here and \
         links to the same file in the new design. It must contain only the link's imported solids, with no local modeling history, mesh \
         bodies or subcomponents. Returns path, file, feature, bodies, notices, warnings and copies (see component.replace_with_link)",
    ),
    CommandSpec::new("component.copies", "Find Identical Copies", crate::checked!("component.copies", extract::copies))
        .icon("inspect")
        .noundo()
        .contract(&COPIES_CONTRACT)
        .output(output_schema_for::<CopiesResult>)
        .params(
        "component: id or name of a linked component → copies: [{component, name}], the components not linked whose own history builds the same bodies",
    ),
    CommandSpec::new("component.replace_with_link", "Replace with Link", crate::checked!("component.replace_with_link", extract::replace_with_link))
        .icon("chain")
        .contract(&REPLACE_WITH_LINK_CONTRACT)
        .output(output_schema_for::<ReplaceWithLinkResult>)
        .params(
        "component or components: [ids or names] of components that are not linked; with: a linked component, or path: a .sc design \
         (its link here, one that holds the design in one component first, else a new linked component) → each component's history goes \
         and its placements become placements of the linked component; refused when its bodies are not the same as the link's; returns \
         component, name, replaced and warnings",
    ),
    CommandSpec::new("component.links", "List Links", crate::checked!("component.links", list_links))
        .icon("chain")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&LINKS_CONTRACT)
        .output(output_schema_for::<LinksResult>)
        .params(
        "component?: id or name (default: every linked component): only the design file this one is made in; for a component a linked design \
         keeps, that is the file it is linked to there, at any depth, or else the design that holds it \
         → linked components: component, name, path, importer? ({format, plugin?, version?}: `step`, `kicad` (a board SolidCraft read, with no plugin) or the importer plugin that read the file; for a plugin also available (it is installed and on), installed_version (when it differs or it can't be used) and needs (which plugin and version the link needs and why it can't be used)), configuration (selected row id, omitted when following the saved source state), file (resolved), found (null when the file is on a network location not allowed, \
         or names a device: it is not looked for), changed (whether the file is no longer what this design last read: Update Links \
         reads it again; null when not found or the link is older than this record), structure (whether the link keeps the linked \
         design's components as components inside the linked one), flexible (its flexible occurrences, by id), then host (the \
         network location); state (missing, unreadable, not_allowed: a network location not allowed or outside the folders this \
         agent may use) and reason when the file can't be reached",
    ),
];

/// Why the file a stored link names may not be reached, from its text alone (`None`: it may): a
/// device, or a network location not allowed (`vfs::design_path_refusal`). Both the link as
/// stored and the file it resolves to are judged, before anything asks the disk or the network.
fn link_refusal(design: Option<&str>, link: &str) -> Option<solidcraft_io::vfs::Remote> {
    let file = resolve(design, link);
    solidcraft_io::vfs::design_path_refusal(link, design).or_else(|| solidcraft_io::vfs::design_path_refusal(&file.to_string_lossy(), design))
}

/// The error for a link [`link_refusal`] refuses.
fn link_refused(design: Option<&str>, link: &str) -> Result<()> {
    solidcraft_io::vfs::check_design_path(link, design).map_err(|e| EngineError::Other(e.to_string()))?;
    let file = resolve(design, link);
    solidcraft_io::vfs::check_design_path(&file.to_string_lossy(), design).map_err(|e| EngineError::Other(e.to_string()))
}

/// Compare an old link with an allowed replacement without probing a refused old source.
/// Repairing a blocked network link to a local file must not contact the old server.
fn same_link_source(s: &Session, link: &DesignLink, file: &Path) -> bool {
    let old = resolve(s.path.as_deref(), &link.path);
    absolute(&old) == file || (link_refused(s.path.as_deref(), &link.path).is_ok() && same_file(&old, file))
}

/// Resolve a design's links (its component links and its drawings' sources) against its original
/// file, before opening it from a different location (for example a recovery file) or keeping it
/// in session history.
pub fn resolve_design_links(doc: &mut Document, from: Option<&str>) {
    super::design_link::located(doc, from);
}

/// Whether `link`, of the component `comp`, has no bodies in `doc`: its Import feature holds
/// neither STEP text nor records, as a file saved without linked bodies keeps it. That holds
/// for a linked design and for a linked STEP file (Insert STEP) alike.
fn left_out(doc: &Document, comp: u64, link: &DesignLink) -> bool {
    link.importer.is_none()
        && doc
            .feature(link.feature)
            .filter(|f| f.component == comp)
            .is_some_and(|f| matches!(&f.kind, FeatureKind::Import { step, records: None, .. } if step.is_empty()))
}

/// The Mesh Import feature of the linked component `comp` in `doc` that holds the mesh bodies of
/// the design `link` names, beside its Import feature ([`set_link_meshes`] makes it). Matches a
/// feature whose file name matches `link.path` (or the link's Import feature file for session-only
/// links), with a design-path fallback for 0.62.0 relinked saves whose `MeshImport.file` kept the
/// previous design name. A mesh someone inserted in the component (an STL, a 3MF) names its own
/// file and stays untouched on update or save. Relinking keeps the feature's file name in sync with
/// `link.path`.
fn mesh_feature_of(doc: &Document, comp: u64, link: &DesignLink) -> Option<u64> {
    link_mesh_feature_in(doc, comp, link).map(|(id, _)| id)
}

/// The last path segment of `path`, splitting on both `/` and `\` so designs saved on Windows
/// match on Unix too.
fn file_name_str(path: &str) -> Option<&str> {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().filter(|name| !name.is_empty())
}

/// The name a link's Mesh Import feature keeps for the design `file` it shows: the file's name
/// alone, as every other mesh import keeps, so a saved design names no folder of the computer it
/// was made on. The feature is found by that name ([`is_link_mesh_file`]) and the meshes are read
/// again through the link's own path; a feature that kept a whole path takes the name at the next
/// Update Links or relink (#35923).
fn mesh_file_name(file: &Path) -> String {
    file.file_name().map_or_else(|| file.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// Whether `file` on a `MeshImport` feature belongs to `link` (not a mesh the user inserted from
/// its own file and moved into the linked component, #31094).
fn is_link_mesh_file(doc: &Document, file: &str, link: &DesignLink) -> bool {
    if link.path.is_empty() {
        return doc.feature(link.feature).is_some_and(|f| match &f.kind {
            FeatureKind::Import { file: import_file, .. } => file_name_str(import_file).is_some_and(|name| file_name_str(file) == Some(name)),
            _ => false,
        });
    }
    let Some(link_name) = file_name_str(&link.path) else {
        return false;
    };
    let Some(file_name) = file_name_str(file) else {
        return false;
    };
    file_name == link_name && (link.importer.is_some() || solidcraft_io::is_design_path(file))
}

/// Whether bodies of the linked import of `link` sit in components below `comp`.
fn step_import_nested(doc: &Document, comp: u64, link: &DesignLink) -> bool {
    doc.feature(link.feature)
        .is_some_and(|f| f.body_names.iter().any(|name| doc.body_components.get(name).is_some_and(|c| *c != comp && doc.component_within(*c, comp))))
}

/// Whether the linked STEP import of `link` skips no placement, as a flattened import
/// (`flatten: true`) never does: it builds every body where the file places it, with no
/// components below it to show a later placement of a part. The stored skip list says so, and
/// a save without linked bodies keeps it (only the STEP text is left out). A nested import whose
/// file placed no part twice skips nothing either; [`step_import_nested`] tells it apart.
fn step_import_flat(doc: &Document, link: &DesignLink) -> bool {
    doc.feature(link.feature).is_some_and(|f| matches!(&f.kind, FeatureKind::Import { skip, .. } if skip.is_empty()))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
struct StepImportMode {
    /// Keep every placement unskipped (`skip.is_empty()`).
    flat_skip: bool,
    /// Use [`solidcraft_io::flat_body_names`] (`flatten: true`: no child components under the link).
    flat_names: bool,
    /// The one body occurrence of the file the import reads (`body_index`), which its feature keeps.
    body_index: Option<usize>,
    /// Read by cadmpeg (`reader: cadmpeg`): the only reader whose STEP import holds records.
    cadmpeg: bool,
    /// Units are read as the import was saved with before #33773
    /// ([`solidcraft_doc::Feature::complex_unit_factors`]): opening the design keeps the part's size.
    #[serde(default)]
    first_record_units: bool,
}

/// Whether Update Links gives the STEP import of `link` another size or shape though its file is the
/// one it read (`step`, its text): the import keeps an older version's reading of the units
/// (#33773), and the text has some that reading can get wrong.
fn reads_units_anew(doc: &Document, link: &DesignLink, step: &str) -> bool {
    link.step_names.is_some()
        && doc.feature(link.feature).is_some_and(|f| matches!(f.kind, FeatureKind::Import { records: None, .. }) && !f.complex_unit_factors)
        && solidcraft_geom::step_text::complex_measures(step)
}

/// Whether `import`, a new read of the STEP file of `link`, takes other shapes of the file's parts
/// than the design holds ([`solidcraft_kernel::StepImport::chose_other_shapes_than`]). A body the
/// design selected is read whichever shape it is of.
fn reads_other_shapes(doc: &Document, link: &DesignLink, import: &solidcraft_kernel::StepImport) -> bool {
    matches!(doc.feature(link.feature).map(|f| &f.kind),
        Some(FeatureKind::Import { components, body_index: None, .. }) if import.chose_other_shapes_than(components))
}

fn step_import_mode(doc: &Document, comp: u64, link: &DesignLink) -> StepImportMode {
    if link.step_names.is_none() {
        return StepImportMode::default();
    }
    // A nested import that placed no part twice skips nothing either, but has components that
    // show a later placement of a part (#37184).
    let flat_skip = step_import_flat(doc, link) && !step_import_nested(doc, comp, link);
    let flat_names = flat_skip && !doc.components.iter().any(|c| c.parent == comp);
    let (body_index, cadmpeg) = match doc.feature(link.feature).map(|f| &f.kind) {
        Some(FeatureKind::Import { body_index, records, .. }) => (*body_index, records.is_some()),
        _ => (None, false),
    };
    let first_record_units = !cadmpeg && doc.feature(link.feature).is_some_and(|f| !f.complex_unit_factors);
    StepImportMode { flat_skip, flat_names, body_index, cadmpeg, first_record_units }
}

/// `design`, the copy of `doc` a save writes, without the bodies of its linked designs and
/// linked STEP files: each link's Import feature loses its STEP text and its records, the mesh
/// bodies a linked design brings (its Mesh Import feature beside the link) are left out too, and
/// the copy says so ([`Document::linked_bodies_left_out`]), so opening it reads them from the
/// linked files again ([`read_left_out_bodies`]). A link whose file cannot be reached now, or
/// changed since the link read it, keeps its bodies: they may be the only copy
/// ([`link_file_problem`]). `doc` is the design in the session, saved at `from`, whose link
/// paths are whole.
pub(super) fn leave_out_linked_bodies(design: &mut std::borrow::Cow<'_, Document>, doc: &Document, from: Option<&str>) {
    let features: Vec<u64> = doc
        .links
        .iter()
        .filter(|(comp, link)| link.importer.is_none() && link_file_problem(doc, **comp, link, from).is_none())
        .flat_map(|(comp, l)| {
            let meshes = if l.is_design() { mesh_feature_of(doc, *comp, l) } else { None };
            std::iter::once(l.feature).chain(meshes)
        })
        .collect();
    let design = design.to_mut();
    design.linked_bodies_left_out = true;
    for id in features {
        match design.feature_mut(id).map(|f| &mut f.kind) {
            Some(FeatureKind::Import { step, records, .. }) => {
                *step = "".into();
                *records = None;
            }
            Some(FeatureKind::MeshImport { meshes, .. }) => meshes.clear(),
            _ => {}
        }
    }
}

/// Why a save without linked bodies keeps the bodies of `link`, of the component `comp`, in the
/// file all the same: its design file cannot be reached now, or is no longer the file the link
/// read them from, so the file would not give these bodies back. A link older than the record of
/// what it read cannot tell, and keeps them until Update Links makes that record. `None` when it
/// is that file, and for a link whose bodies are gone.
fn link_file_problem(doc: &Document, comp: u64, link: &DesignLink, from: Option<&str>) -> Option<String> {
    let records = match doc.feature(link.feature).filter(|f| f.component == comp).map(|f| &f.kind) {
        Some(FeatureKind::Import { records, .. }) => records.is_some(),
        _ => return None,
    };
    // A STEP file read into records (`reader: cadmpeg`) is read again by SolidCraft's own
    // reader, which gives STEP text, not those records.
    if records && link.step_names.is_some() {
        return Some("its STEP file was read into B-rep records, which reading the file again does not give back".into());
    }
    let file = resolve(from, &link.path);
    if let Some(problem) = link_presence(&file, from) {
        let what = if link.step_names.is_some() { "STEP file" } else { "design" };
        return Some(format!("its linked {what} cannot be read now: {}", problem.reason));
    }
    let Some(kept) = link.file_sha256.as_ref() else {
        return Some(format!("this design has no record of which {} it read; run Update Links, then save again", file.display()));
    };
    (file_sha256_against(&file, from, link.importer.is_some(), kept).as_deref() != Some(kept.as_str()))
        .then(|| format!("{} changed since this design read it; run Update Links, then save again", file.display()))
}

/// What a save without linked bodies says of each link that keeps its bodies in the file
/// ([`leave_out_linked_bodies`]).
pub(super) fn kept_linked_bodies(s: &Session) -> Vec<String> {
    let from = s.path.as_deref();
    s.doc
        .links
        .iter()
        .filter(|(comp, link)| link.importer.is_none() && !left_out(&s.doc, **comp, link))
        .filter_map(|(comp, link)| {
            let why = link_file_problem(&s.doc, *comp, link, from)?;
            let name = s.doc.components.iter().find(|c| c.id == *comp).map_or_else(|| comp.to_string(), |c| c.name.clone());
            Some(format!("{name} keeps its bodies in the file: {why}"))
        })
        .collect()
}

/// What one linked design gave when it was read for a link saved without bodies: the parts of
/// its Import feature, its face names, its file's digest and its mesh bodies, or why it could
/// not be read. Repair notes are carried separately from ordinary feature warnings.
type ReadOnce = std::result::Result<
    (
        String,
        FeatureKind,
        Vec<String>,
        Vec<bool>,
        Vec<String>,
        std::sync::Arc<solidcraft_kernel::StepImport>,
        Vec<Vec<String>>,
        FileDigests,
        Vec<MeshData>,
        Vec<String>,
        tree::SourceTree,
    ),
    String,
>;

/// What one linked STEP file gave when it was read for a link saved without bodies: the parts of
/// its Import feature and its file's digest, or why it could not be read.
type StepReadOnce = std::result::Result<
    (String, FeatureKind, Vec<String>, Vec<bool>, Vec<String>, std::sync::Arc<solidcraft_kernel::StepImport>, FileDigests),
    String,
>;

/// What [`left_out_bodies`] gives for one link: its Import feature as the file gives it now,
/// the face names, whether the file changed since the link read it, the mesh bodies of a
/// linked design (none for a STEP file), its repair notes, and its component tree when structured.
type LeftOut = (solidcraft_io::StepFeature, Vec<Vec<String>>, bool, Vec<MeshData>, Vec<String>, tree::SourceTree);

/// Cache key for a linked design read during one open ([`Reading::read`]): target path,
/// configuration selection, allowed folder root, current nesting depth (`opening.len()`) so a
/// shallow read is never reused at a depth where nested links would exceed [`OPENING_DEPTH`],
/// whether the link keeps the design's components ([`read_once`]'s `structure`), and whether it
/// carries joints for flexible occurrences (`joints`).
type ReadKey = (PathBuf, Option<(Option<u64>, Option<u64>, Option<&'static LinkParameters>)>, Option<PathBuf>, usize, bool, bool);

/// Cache key for a linked STEP file read during one open: `(absolute_path, mode, step_names)`,
/// so a STEP file linked into many components is read, parsed and hashed once per open.
type StepReadKey = (PathBuf, StepImportMode, String);

/// Single-flight, deadlock-free memoization map shared across parallel branches of one open.
///
/// Acyclic diamond dependencies (e.g. `top -> {left, right} -> shared`) wait on the in-flight
/// reader and share its result so the shared part is evaluated exactly once. Both cache waits
/// (`waiting_on`) and nested worker join edges (`join_edges`: parent thread waiting on spawned
/// `map_on_threads` helpers) are tracked under the same lock so any cyclic wait chain—direct or
/// across nested worker pools—is detected before blocking and bypassed cleanly.
struct SharedReads {
    state: Mutex<SharedReadsState>,
    done: std::sync::Condvar,
}

#[derive(Default)]
struct SharedReadsState {
    ready: std::collections::HashMap<ReadKey, ReadOnce>,
    step_ready: std::collections::HashMap<StepReadKey, StepReadOnce>,
    /// Key -> `(owner_thread, owner_pool_depth_when_claimed)`.
    in_flight: std::collections::HashMap<ReadKey, (std::thread::ThreadId, usize)>,
    /// Waiter -> `(owner_thread, owner_claim_depth)`.
    waiting_on: std::collections::HashMap<std::thread::ThreadId, (std::thread::ThreadId, usize)>,
    /// Directed wait edges `parent -> (active child worker, parent pool depth)` while `parent` joins
    /// nested work. A parent claim acquired at depth `d` can only block behind children spawned at
    /// depth `s > d`; claims made inside the parent's own `map_on_threads` job have `d == s` and
    /// release before `parent` joins those siblings.
    join_edges: std::collections::HashMap<std::thread::ThreadId, Vec<(std::thread::ThreadId, usize)>>,
    /// Nesting depth of active `map_on_threads` pools currently executing on each thread.
    pool_depth: std::collections::HashMap<std::thread::ThreadId, usize>,
}

struct PoolDepthGuard {
    shared: SharedReadCache,
    tid: std::thread::ThreadId,
}

impl Drop for PoolDepthGuard {
    fn drop(&mut self) {
        let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(depth) = st.pool_depth.get_mut(&self.tid) {
            *depth = depth.saturating_sub(1);
            if *depth == 0 {
                st.pool_depth.remove(&self.tid);
            }
        }
    }
}

enum ReadAcquire {
    Ready(Box<ReadOnce>),
    Claimed(ReadClaim),
    Bypass,
}

struct ReadClaim {
    shared: SharedReadCache,
    key: Option<ReadKey>,
}

impl ReadClaim {
    fn finish(mut self, value: Option<ReadOnce>) {
        if let Some(key) = self.key.take() {
            let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            st.in_flight.remove(&key);
            if let Some(val) = value {
                st.ready.insert(key, val);
            }
            self.shared.done.notify_all();
        }
    }
}

impl Drop for ReadClaim {
    fn drop(&mut self) {
        if let Some(key) = self.key.take() {
            let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            st.in_flight.remove(&key);
            self.shared.done.notify_all();
        }
    }
}

impl SharedReads {
    fn new() -> SharedReadCache {
        std::sync::Arc::new(SharedReads { state: Mutex::new(SharedReadsState::default()), done: std::sync::Condvar::new() })
    }

    fn get_ready(&self, key: &ReadKey) -> Option<ReadOnce> {
        self.state.lock().ok().and_then(|st| st.ready.get(key).cloned())
    }

    fn get_step_ready(&self, key: &StepReadKey) -> Option<StepReadOnce> {
        self.state.lock().ok().and_then(|st| st.step_ready.get(key).cloned())
    }

    fn insert_step_ready(&self, key: StepReadKey, val: StepReadOnce) {
        if let Ok(mut st) = self.state.lock() {
            st.step_ready.insert(key, val);
        }
    }

    fn remove_ready(&self, key: &ReadKey) {
        if let Ok(mut st) = self.state.lock() {
            st.ready.remove(key);
        }
    }

    fn enter_pool(self: &SharedReadCache, parent: std::thread::ThreadId) -> (usize, PoolDepthGuard) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let entry = st.pool_depth.entry(parent).or_insert(0);
        *entry += 1;
        (*entry, PoolDepthGuard { shared: self.clone(), tid: parent })
    }

    fn register_join(&self, parent: std::thread::ThreadId, child: std::thread::ThreadId, pool_depth: usize) {
        if parent != child {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.join_edges.entry(parent).or_default().push((child, pool_depth));
        }
    }

    fn unregister_join(&self, parent: std::thread::ThreadId, child: std::thread::ThreadId, pool_depth: usize) {
        if parent != child {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(children) = st.join_edges.get_mut(&parent) {
                if let Some(pos) = children.iter().position(|&e| e == (child, pool_depth)) {
                    children.swap_remove(pos);
                }
                if children.is_empty() {
                    st.join_edges.remove(&parent);
                }
            }
        }
    }

    /// Whether `me` is reachable from `(owner, owner_claim_depth)` in the combined wait-for graph
    /// (`waiting_on` U depth-filtered `join_edges`), meaning waiting on `owner` would form a
    /// deadlock cycle.
    fn would_cycle(st: &SharedReadsState, owner: std::thread::ThreadId, owner_claim_depth: usize, me: std::thread::ThreadId) -> bool {
        let mut stack = vec![(owner, owner_claim_depth)];
        let mut min_seen: std::collections::HashMap<std::thread::ThreadId, usize> = std::collections::HashMap::new();
        while let Some((cur, min_depth)) = stack.pop() {
            if cur == me {
                return true;
            }
            if min_seen.get(&cur).is_some_and(|&prev| prev <= min_depth) {
                continue;
            }
            min_seen.insert(cur, min_depth);
            if let Some(&(next, next_depth)) = st.waiting_on.get(&cur) {
                stack.push((next, next_depth));
            }
            if let Some(children) = st.join_edges.get(&cur) {
                for &(child, spawn_depth) in children {
                    if spawn_depth > min_depth {
                        stack.push((child, 0));
                    }
                }
            }
        }
        false
    }

    fn acquire(self: &SharedReadCache, key: &ReadKey) -> ReadAcquire {
        let me = std::thread::current().id();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(val) = st.ready.get(key) {
                return ReadAcquire::Ready(Box::new(val.clone()));
            }
            if let Some(&(owner, owner_depth)) = st.in_flight.get(key) {
                if Self::would_cycle(&st, owner, owner_depth, me) {
                    return ReadAcquire::Bypass;
                }
                st.waiting_on.insert(me, (owner, owner_depth));
                st = self.done.wait(st).unwrap_or_else(|e| e.into_inner());
                st.waiting_on.remove(&me);
                continue;
            }
            let my_depth = st.pool_depth.get(&me).copied().unwrap_or(0);
            st.in_flight.insert(key.clone(), (me, my_depth));
            return ReadAcquire::Claimed(ReadClaim { shared: self.clone(), key: Some(key.clone()) });
        }
    }
}

type SharedReadCache = std::sync::Arc<SharedReads>;

/// Maximum worker threads used when evaluating independent linked files concurrently.
const MAX_LINK_WORKERS: usize = 16;

fn link_cores() -> usize {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::available_parallelism().map(usize::from).unwrap_or(1).min(MAX_LINK_WORKERS)
    }
    #[cfg(target_arch = "wasm32")]
    {
        1
    }
}

/// The reads of linked designs saved without bodies that one open, or one Update Links, makes
/// on this thread.
struct Reading {
    /// The design files being opened, outermost first (`None`: a design not saved yet). A design
    /// saved without linked bodies reads its linked designs as it opens, and each of those may do
    /// the same, so a chain of links that returns to one of these files would never end.
    opening: Vec<Option<PathBuf>>,
    /// Which files the outermost caller lets these reads take ([`LinkedRead`]); every design
    /// opened below it follows the same rule.
    which: LinkedRead,
    /// How many links were not read because of where they are in `opening`: one that returns to
    /// a file being opened, or one nested too deep. What a design gives after such a refusal
    /// holds for this chain of links only.
    refused: usize,
    /// How many links were not read because they are outside the folders `which` allows. Those
    /// folders are the same for every chain below one link of the outermost design
    /// ([`may_read`]), so what a design gives after such a refusal is kept for that link.
    outside: usize,
    /// How many reads were not kept in `read` because of a refusal below them. Each may be made
    /// again by another chain of links, so past [`READ_AGAIN`] no further design is read.
    again: usize,
    /// Worker thread budget for parallelizing links at or below this level, preventing nested
    /// thread explosion across sub-assembly hierarchies.
    budget: usize,
    /// What each linked design gave, by its file and configuration, so that a design many links
    /// lead to is read once: without it the reads grow with the number of ways to reach it. With
    /// [`LinkedRead::Folder`] a design below a link of the outermost design is kept for that link
    /// (the key's last part), whose folder decides what it may read.
    read: Option<SharedReadCache>,
    /// Whether `component.update_links` explicitly allowed linked designs with failing features
    /// to update from their surviving solid bodies and report those failures as warnings.
    allow_failing_features: bool,
    /// True while `settle_old_links` re-reads links on open, so any changed nested left-out link aborts settlement.
    only_if_unchanged: bool,
    /// Set when a nested left-out link changed or could not be verified unchanged under `only_if_unchanged`.
    nested_changed: bool,
}

impl Reading {
    fn empty() -> Self {
        Reading {
            opening: Vec::new(),
            which: LinkedRead::All,
            refused: 0,
            outside: 0,
            again: 0,
            budget: 1,
            read: None,
            allow_failing_features: false,
            only_if_unchanged: false,
            nested_changed: false,
        }
    }
}

fn allow_failing_features() -> bool {
    READING.with(|reading| reading.borrow().allow_failing_features)
}

thread_local! {
    static READING: std::cell::RefCell<Reading> = std::cell::RefCell::new(Reading::empty());
}

fn reading_read_get(key: &ReadKey) -> Option<ReadOnce> {
    READING.with(|reading| reading.borrow().read.clone())?.get_ready(key)
}

fn reading_read_acquire(key: &ReadKey) -> ReadAcquire {
    match READING.with(|reading| reading.borrow().read.clone()) {
        Some(cache) => cache.acquire(key),
        None => ReadAcquire::Bypass,
    }
}

fn reading_step_get(key: &StepReadKey) -> Option<StepReadOnce> {
    READING.with(|reading| reading.borrow().read.clone())?.get_step_ready(key)
}

fn reading_step_insert(key: StepReadKey, val: StepReadOnce) {
    if let Some(cache) = READING.with(|reading| reading.borrow().read.clone()) {
        cache.insert_step_ready(key, val);
    }
}

/// Temporarily installs a branch [`Reading`] snapshot on a worker thread (preserving `opening`,
/// `which`, shared memoization cache, and bounded `budget`), records the parent-to-child join
/// wait edge in [`SharedReads`] for deadlock detection, and restores the thread's prior
/// [`Reading`] state on drop — essential because `map_on_threads` also executes work on the
/// calling thread.
struct BranchReading {
    saved: Option<Reading>,
    join_edge: Option<(SharedReadCache, std::thread::ThreadId, std::thread::ThreadId, usize)>,
}

impl BranchReading {
    fn enter(
        opening: Vec<Option<PathBuf>>,
        which: LinkedRead,
        budget: usize,
        read: Option<SharedReadCache>,
        allow_failing_features: bool,
        only_if_unchanged: bool,
        parent_tid: std::thread::ThreadId,
        pool_depth: usize,
    ) -> Self {
        let me = std::thread::current().id();
        let join_edge = read.as_ref().filter(|_| me != parent_tid && pool_depth > 0).map(|cache| {
            cache.register_join(parent_tid, me, pool_depth);
            (cache.clone(), parent_tid, me, pool_depth)
        });
        let branch = Reading {
            opening,
            which,
            refused: 0,
            outside: 0,
            again: 0,
            budget,
            read,
            allow_failing_features,
            only_if_unchanged,
            nested_changed: false,
        };
        let saved = READING.with(|r| r.replace(branch));
        BranchReading { saved: Some(saved), join_edge }
    }

    fn finish(mut self) -> (usize, usize, usize, bool) {
        let stats = READING.with(|r| {
            let b = r.borrow();
            (b.refused, b.outside, b.again, b.nested_changed)
        });
        if let Some((cache, parent, child, pool_depth)) = self.join_edge.take() {
            cache.unregister_join(parent, child, pool_depth);
        }
        if let Some(saved) = self.saved.take() {
            READING.with(|r| *r.borrow_mut() = saved);
        }
        stats
    }
}

impl Drop for BranchReading {
    fn drop(&mut self) {
        if let Some((cache, parent, child, pool_depth)) = self.join_edge.take() {
            cache.unregister_join(parent, child, pool_depth);
        }
        if let Some(saved) = self.saved.take() {
            READING.with(|r| *r.borrow_mut() = saved);
        }
    }
}

#[cfg(test)]
fn measure_eval_counts<R>(f: impl FnOnce() -> R) -> (R, usize, usize, usize) {
    let saved_e = EVALUATED.with(|n| n.replace(0));
    let saved_r = REUSED.with(|n| n.replace(0));
    let saved_s = STEP_READS.with(|n| n.replace(0));
    struct Restore(usize, usize, usize);
    impl Drop for Restore {
        fn drop(&mut self) {
            EVALUATED.with(|n| n.set(self.0));
            REUSED.with(|n| n.set(self.1));
            STEP_READS.with(|n| n.set(self.2));
        }
    }
    let _restore = Restore(saved_e, saved_r, saved_s);
    let out = f();
    let e = EVALUATED.with(std::cell::Cell::get);
    let r = REUSED.with(std::cell::Cell::get);
    let s = STEP_READS.with(std::cell::Cell::get);
    (out, e, r, s)
}

#[cfg(test)]
fn add_eval_counts(evaluated: usize, reused: usize, step_reads: usize) {
    EVALUATED.with(|n| n.set(n.get() + evaluated));
    REUSED.with(|n| n.set(n.get() + reused));
    STEP_READS.with(|n| n.set(n.get() + step_reads));
}

/// How many designs deep [`read_left_out_bodies`] follows links saved without bodies.
const OPENING_DEPTH: usize = 32;

/// How many reads one open makes that it cannot keep for the next chain of links
/// ([`Reading::again`]): those with a link below them that returns to a design being opened, or
/// is nested too deep. Designs that link each other in a loop, each by several links, would
/// otherwise be read once for every way round it. A design without such a link is not counted.
const READ_AGAIN: usize = 64;

/// One entry of [`Reading::opening`], taken off when it goes out of scope.
pub(super) struct Opening;

impl Opening {
    /// `file` is being opened, or has its links read again. The outermost entry sets which files
    /// the reads below it may take; `which` of an entry inside another is not used.
    pub(super) fn enter(file: Option<&str>, which: LinkedRead) -> Opening {
        Self::enter_with_failing_features(file, which, false)
    }

    pub(super) fn enter_with_failing_features(file: Option<&str>, which: LinkedRead, allow_failing_features: bool) -> Opening {
        Self::enter_inner(file, which, allow_failing_features, false)
    }

    fn enter_inner(file: Option<&str>, which: LinkedRead, allow_failing_features: bool, only_if_unchanged: bool) -> Opening {
        READING.with(|reading| {
            let mut reading = reading.borrow_mut();
            if reading.opening.is_empty() {
                reading.which = which;
                reading.refused = 0;
                reading.outside = 0;
                reading.again = 0;
                reading.budget = link_cores();
                reading.read = Some(SharedReads::new());
                reading.allow_failing_features = allow_failing_features;
                reading.only_if_unchanged = only_if_unchanged;
                reading.nested_changed = false;
            }
            reading.opening.push(file.map(|file| absolute(Path::new(file))));
        });
        Opening
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        READING.with(|reading| {
            let mut reading = reading.borrow_mut();
            reading.opening.pop();
            if reading.opening.is_empty() {
                reading.read = None;
                reading.budget = 1;
                reading.allow_failing_features = false;
                reading.only_if_unchanged = false;
                reading.nested_changed = false;
            }
        });
    }
}

/// Whether the reads under way may take `file` for a link saved without bodies. With
/// [`LinkedRead::Folder`] it is in the folder of the outermost design, or in the folder of the
/// linked design that design reads: the caller chose to read that one, and a design below it
/// reaches no further than the two.
fn may_read(file: &Path) -> bool {
    READING.with(|reading| {
        let reading = reading.borrow();
        reading.which == LinkedRead::All
            || reading.opening.iter().take(2).flatten().any(|design| inside_design_folder(Some(&design.to_string_lossy()), file))
    })
}

/// Which linked design files a design saved without linked bodies reads as it opens
/// ([`read_left_out_bodies`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkedRead {
    /// Every link's file the caller may read.
    All,
    /// Only files in the design's own folder or below it. A design received from someone else
    /// names what files it likes, and one reaching out of its folder would copy another design
    /// of the user's into it unasked: the app asks before it reads those. A linked design that
    /// was itself saved without linked bodies reads its own links from that folder or its own
    /// ([`may_read`]).
    Folder,
}

impl LinkedRead {
    /// `linked_bodies` of `cmd` (`doc.open`, `component.update_links`): `all` (the default) or
    /// `folder`.
    pub(super) fn read(p: &Value, cmd: &str) -> Result<LinkedRead> {
        match p.get("linked_bodies") {
            None | Some(Value::Null) => Ok(LinkedRead::All),
            Some(Value::String(word)) if word == "all" => Ok(LinkedRead::All),
            Some(Value::String(word)) if word == "folder" => Ok(LinkedRead::Folder),
            Some(_) => Err(bad(cmd, "`linked_bodies` must be all or folder")),
        }
    }
}

/// Read the bodies of `doc`'s links that its file was saved without ([`left_out`]) from their
/// linked design files, before `doc`, opened from `from`, is evaluated. Each link takes the
/// bodies and face names its file gives now, as Update Links takes them. Returns what to tell
/// the user: a link whose file is not read (`which`, or the rule of the open this one is part
/// of) or cannot be read keeps no bodies, and its feature says so when it is evaluated; a file that changed since the design was saved is
/// named, because Update Links still has its materials and properties to take in. `doc`'s link
/// paths are whole.
pub(super) fn read_left_out_bodies(
    doc: &mut Document,
    from: Option<&str>,
    validation: solidcraft_kernel::Validation,
    which: LinkedRead,
) -> Vec<String> {
    read_left_out_bodies_with_repairs(doc, from, validation, which, &mut Vec::new())
}

#[cfg(test)]
thread_local! {
    // A one-shot fault between reading a valid source and evaluating its host Import. This
    // tests refusal reporting independently of whichever geometry bug caused a bad record.
    static LEFT_OUT_RECORD_EDIT: std::cell::RefCell<Option<(PathBuf, fn(&mut solidcraft_io::StepFeature))>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn with_left_out_record_edit<T>(file: &Path, edit: fn(&mut solidcraft_io::StepFeature), run: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            LEFT_OUT_RECORD_EDIT.with(|slot| *slot.borrow_mut() = None);
        }
    }
    LEFT_OUT_RECORD_EDIT.with(|slot| assert!(slot.replace(Some((file.to_path_buf(), edit))).is_none()));
    let _reset = Reset;
    run()
}

/// Read omitted bodies, retaining source repairs separately from other open warnings.
pub(super) fn read_left_out_bodies_with_repairs(
    doc: &mut Document,
    from: Option<&str>,
    validation: solidcraft_kernel::Validation,
    which: LinkedRead,
    repairs: &mut Vec<String>,
) -> Vec<String> {
    let links: Vec<(u64, DesignLink)> = doc.links.iter().filter(|(comp, link)| left_out(doc, **comp, link)).map(|(c, l)| (*c, l.clone())).collect();
    if links.is_empty() {
        return Vec::new();
    }
    let _opening = Opening::enter(from, which);
    let mut prefetched_steps: std::collections::HashMap<usize, StepReadOnce> = std::collections::HashMap::new();
    let mut prefetched_designs: std::collections::HashMap<usize, ReadOnce> = std::collections::HashMap::new();
    let (budget, parent_opening, parent_which, parent_refused, parent_again, shared_read, parent_allow_failing, parent_only_if_unchanged) = READING
        .with(|reading| {
            let r = reading.borrow();
            (r.budget, r.opening.clone(), r.which, r.refused, r.again, r.read.clone(), r.allow_failing_features, r.only_if_unchanged)
        });
    if links.len() > 1 && budget > 1 && parent_refused == 0 && parent_again == 0 && !solidcraft_doc::progress::cancelled() {
        enum LeftOutJob {
            Step {
                link_indices: Vec<usize>,
                key: StepReadKey,
                file: PathBuf,
                mode: StepImportMode,
                step_names: String,
            },
            Design {
                link_indices: Vec<usize>,
                key: ReadKey,
                file: PathBuf,
                configuration: Option<SelectedConfiguration>,
                structure: bool,
                joints: bool,
            },
        }
        enum LeftOutJobOut {
            Cancelled,
            Step {
                link_indices: Vec<usize>,
                key: StepReadKey,
                read: Box<StepReadOnce>,
                #[cfg(test)]
                evals: usize,
                #[cfg(test)]
                reuses: usize,
                #[cfg(test)]
                step_reads: usize,
            },
            Design {
                link_indices: Vec<usize>,
                key: ReadKey,
                read: Box<ReadOnce>,
                refused: usize,
                outside: usize,
                again: usize,
                nested_changed: bool,
                #[cfg(test)]
                evals: usize,
                #[cfg(test)]
                reuses: usize,
                #[cfg(test)]
                step_reads: usize,
            },
        }
        let allowed_by = (parent_which == LinkedRead::Folder).then(|| parent_opening.get(1).cloned().flatten()).flatten();
        let depth = parent_opening.len();
        let mut jobs: Vec<LeftOutJob> = Vec::new();
        let mut step_job_by_key: std::collections::HashMap<StepReadKey, usize> = std::collections::HashMap::new();
        let mut design_job_by_key: std::collections::HashMap<ReadKey, usize> = std::collections::HashMap::new();
        for (link_idx, (comp, link)) in links.iter().enumerate() {
            let file = resolve(from, &link.path);
            if !may_read(&file) || link_refused(from, &link.path).is_err() {
                continue;
            }
            if let Some(step_names) = &link.step_names {
                let mode = step_import_mode(doc, *comp, link);
                let key: StepReadKey = (absolute(&file), mode, step_names.clone());
                if reading_step_get(&key).is_some() {
                    continue;
                }
                if let Some(&job_idx) = step_job_by_key.get(&key) {
                    if let LeftOutJob::Step { link_indices, .. } = &mut jobs[job_idx] {
                        link_indices.push(link_idx);
                    }
                } else {
                    let job_idx = jobs.len();
                    step_job_by_key.insert(key.clone(), job_idx);
                    jobs.push(LeftOutJob::Step { link_indices: vec![link_idx], key, file, mode, step_names: step_names.clone() });
                }
                continue;
            }
            let target = absolute(&file);
            let is_cycle = parent_opening.iter().flatten().any(|open| *open == target || same_file(open, &target));
            if is_cycle || depth >= OPENING_DEPTH {
                continue;
            }
            let configuration = selected_configuration(link);
            let structure = link.tree.is_some();
            let joints = structure && link.tree.as_ref().is_some_and(|tree| !tree.flexible.is_empty());
            let key: ReadKey = (target, configuration.map(|c| (c.row, c.identity, c.parameters)), allowed_by.clone(), depth, structure, joints);
            if reading_read_get(&key).is_some() {
                continue;
            }
            if let Some(&job_idx) = design_job_by_key.get(&key) {
                if let LeftOutJob::Design { link_indices, .. } = &mut jobs[job_idx] {
                    link_indices.push(link_idx);
                }
            } else {
                let job_idx = jobs.len();
                design_job_by_key.insert(key.clone(), job_idx);
                jobs.push(LeftOutJob::Design { link_indices: vec![link_idx], key, file, configuration, structure, joints });
            }
        }
        if jobs.len() > 1 {
            let workers = budget.min(jobs.len());
            let child_budget = (budget / workers).max(1);
            let progress = solidcraft_doc::progress::current();
            let parent_tid = std::thread::current().id();
            let allowed_hosts = solidcraft_io::vfs::current_allowed_hosts();
            // Workers start unconfined: carry the caller's file scope so linked reads stay inside it.
            let scope = solidcraft_io::vfs::current_scope();
            let (pool_depth, _pool_guard) = shared_read.as_ref().map_or((0, None), |c| {
                let (d, g) = c.enter_pool(parent_tid);
                (d, Some(g))
            });
            let done = solidcraft_kernel::map_on_threads(&jobs, workers, |job| -> LeftOutJobOut {
                solidcraft_io::vfs::scoped(scope.clone(), || {
                    solidcraft_io::vfs::allowing_hosts(&allowed_hosts, || {
                        solidcraft_doc::progress::watch_nested(progress.clone(), || {
                            if solidcraft_doc::progress::cancelled() || solidcraft_kernel::watch::cancelled() {
                                return LeftOutJobOut::Cancelled;
                            }
                            match job {
                                LeftOutJob::Step { link_indices, key, file, mode, step_names } => {
                                    let run = || read_step_once(file, from, step_names, *mode, validation);
                                    #[cfg(test)]
                                    let (read, evals, reuses, step_reads) = measure_eval_counts(run);
                                    #[cfg(not(test))]
                                    let read = run();
                                    LeftOutJobOut::Step {
                                        link_indices: link_indices.clone(),
                                        key: key.clone(),
                                        read: Box::new(read),
                                        #[cfg(test)]
                                        evals,
                                        #[cfg(test)]
                                        reuses,
                                        #[cfg(test)]
                                        step_reads,
                                    }
                                }
                                LeftOutJob::Design { link_indices, key, file, configuration, structure, joints } => {
                                    let branch = BranchReading::enter(
                                        parent_opening.clone(),
                                        parent_which,
                                        child_budget,
                                        shared_read.clone(),
                                        parent_allow_failing,
                                        parent_only_if_unchanged,
                                        parent_tid,
                                        pool_depth,
                                    );
                                    let (read, evals, reuses, step_reads) = match reading_read_acquire(key) {
                                        ReadAcquire::Ready(read) => (*read, 0usize, 0usize, 0usize),
                                        ReadAcquire::Claimed(claim) => {
                                            let run = || read_once(file, from, *configuration, *structure, *joints, validation);
                                            #[cfg(test)]
                                            let (read, evals, reuses, step_reads) = measure_eval_counts(run);
                                            #[cfg(not(test))]
                                            let (read, evals, reuses, step_reads) = (run(), 0usize, 0usize, 0usize);
                                            let refused_here = READING.with(|r| {
                                                let r = r.borrow();
                                                r.refused != 0 || r.nested_changed
                                            });
                                            claim.finish((!refused_here).then(|| read.clone()));
                                            (read, evals, reuses, step_reads)
                                        }
                                        ReadAcquire::Bypass => {
                                            let run = || read_once(file, from, *configuration, *structure, *joints, validation);
                                            #[cfg(test)]
                                            let (read, evals, reuses, step_reads) = measure_eval_counts(run);
                                            #[cfg(not(test))]
                                            let (read, evals, reuses, step_reads) = (run(), 0usize, 0usize, 0usize);
                                            (read, evals, reuses, step_reads)
                                        }
                                    };
                                    #[cfg(not(test))]
                                    let _ = (evals, reuses, step_reads);
                                    let (refused, outside, again, nested_changed) = branch.finish();
                                    LeftOutJobOut::Design {
                                        link_indices: link_indices.clone(),
                                        key: key.clone(),
                                        read: Box::new(read),
                                        refused,
                                        outside,
                                        again,
                                        nested_changed,
                                        #[cfg(test)]
                                        evals,
                                        #[cfg(test)]
                                        reuses,
                                        #[cfg(test)]
                                        step_reads,
                                    }
                                }
                            }
                        })
                    })
                })
            });
            // Merge branch outcomes in deterministic link order.
            for out in done.into_iter().flatten() {
                match out {
                    LeftOutJobOut::Cancelled => {}
                    LeftOutJobOut::Step {
                        link_indices,
                        key,
                        read,
                        #[cfg(test)]
                        evals,
                        #[cfg(test)]
                        reuses,
                        #[cfg(test)]
                        step_reads,
                    } => {
                        #[cfg(test)]
                        add_eval_counts(evals, reuses, step_reads);
                        let read = *read;
                        reading_step_insert(key, read.clone());
                        for idx in link_indices {
                            prefetched_steps.insert(idx, read.clone());
                        }
                    }
                    LeftOutJobOut::Design {
                        link_indices,
                        key,
                        read,
                        refused,
                        outside,
                        again,
                        nested_changed,
                        #[cfg(test)]
                        evals,
                        #[cfg(test)]
                        reuses,
                        #[cfg(test)]
                        step_reads,
                    } => {
                        #[cfg(test)]
                        add_eval_counts(evals, reuses, step_reads);
                        let within_limit = READING.with(|reading| {
                            let mut r = reading.borrow_mut();
                            if r.again >= READ_AGAIN {
                                // Evict speculative worker entries past the sequential retry
                                // cutoff so fallback calls enforce `READ_AGAIN` identically.
                                if let Some(cache) = &r.read {
                                    cache.remove_ready(&key);
                                }
                                return false;
                            }
                            r.refused += refused;
                            r.outside += outside;
                            r.again += again;
                            r.nested_changed |= nested_changed;
                            if refused != 0 {
                                r.again += 1;
                            }
                            true
                        });
                        if within_limit {
                            let read = *read;
                            for idx in link_indices {
                                prefetched_designs.insert(idx, read.clone());
                            }
                        }
                    }
                }
            }
        }
    }
    let mut warnings = Vec::new();
    for (link_idx, (comp, link)) in links.into_iter().enumerate() {
        if solidcraft_doc::progress::cancelled() {
            break;
        }
        let name = doc.components.iter().find(|c| c.id == comp).map_or_else(|| comp.to_string(), |c| c.name.clone());
        if !may_read(&resolve(from, &link.path)) {
            READING.with(|reading| {
                let mut r = reading.borrow_mut();
                r.outside += 1;
                if r.only_if_unchanged {
                    r.nested_changed = true;
                }
            });
            if parent_only_if_unchanged {
                break;
            }
            let what = if link.step_names.is_some() { "STEP file" } else { "design" };
            warnings.push(format!("{name} has no bodies yet: its linked {what} is in another folder, and Update Links reads it"));
            continue;
        }
        let read_result = if let Some(step_res) = prefetched_steps.remove(&link_idx) {
            step_res.map_err(EngineError::Other).map(|(n, kind, body_names, invisible, w, import, digest)| {
                let changed = link.file_sha256.as_deref().is_some_and(|kept| !digest.matches(kept));
                (
                    solidcraft_io::StepFeature { name: n, kind, body_names, invisible, warnings: w, import },
                    Vec::new(),
                    changed,
                    Vec::new(),
                    Vec::new(),
                    tree::SourceTree::default(),
                )
            })
        } else if let Some(design_res) = prefetched_designs.remove(&link_idx) {
            design_res.map_err(EngineError::Other).map(
                |(n, kind, body_names, invisible, w, import, faces, digest, meshes, repair_notes, source_tree)| {
                    let changed = link.file_sha256.as_deref().is_some_and(|kept| !digest.matches(kept));
                    (
                        solidcraft_io::StepFeature { name: n, kind, body_names, invisible, warnings: w, import },
                        faces,
                        changed,
                        meshes,
                        repair_notes,
                        source_tree,
                    )
                },
            )
        } else {
            left_out_bodies(&link, from, step_import_mode(doc, comp, &link), validation)
        };
        let (feature, faces, changed, meshes, repair_notes, source_tree) = match read_result {
            Ok(read) => read,
            Err(e) => {
                if parent_only_if_unchanged {
                    READING.with(|reading| reading.borrow_mut().nested_changed = true);
                    break;
                }
                warnings.push(format!("{name} has no bodies: {e}"));
                continue;
            }
        };
        if parent_only_if_unchanged && (changed || link.file_sha256.is_none()) {
            READING.with(|reading| reading.borrow_mut().nested_changed = true);
            break;
        }
        #[cfg(test)]
        let feature = {
            let mut feature = feature;
            LEFT_OUT_RECORD_EDIT.with(|slot| {
                let mut slot = slot.borrow_mut();
                if slot.as_ref().is_some_and(|(file, _)| *file == resolve(from, &link.path))
                    && let Some((_, edit)) = slot.take()
                {
                    edit(&mut feature);
                }
            });
            feature
        };
        let step_file = link.step_names.is_some();
        // Repairs affect the bodies on every open; ordinary read warnings only repeat
        // when the source changed. Shared reads retain the two lists separately.
        repairs.extend(repair_notes.iter().cloned());
        warnings.extend(repair_notes);
        if changed {
            warnings.extend(feature.warnings.iter().cloned());
            if step_file {
                warnings.extend(features_on_numbered_faces(doc, link.feature, None).into_iter().map(|(_, on)| {
                    format!(
                        "{on} refers to faces of {name} by their place in its linked STEP file, which changed since this design was saved: check it"
                    )
                }));
            }
            warnings.push(if step_file {
                format!("{name}: its linked STEP file changed since this design was saved; its bodies are the new ones, and Update Links records that this design read it")
            } else {
                format!(
                    "{name}: its linked design changed since this design was saved; its bodies are the new ones, and Update Links takes in its materials and properties"
                )
            });
        }
        let mut realigned = None;
        let other_bodies: std::collections::HashSet<String> = doc
            .features
            .iter()
            .filter(|other| other.id != link.feature)
            .flat_map(|other| other.body_names.iter().filter(|n| !n.is_empty()).cloned())
            .collect();
        let mut unpinned_inherited = if !step_file { realign_unpinned_inherited(doc, &link.inherited, &feature.body_names) } else { None };
        let new_source_names = if step_file {
            step_source_names(&link, &feature.import, &feature.body_names, step_import_mode(doc, comp, &link).flat_names)
        } else {
            feature.body_names.clone()
        };
        let names_before = doc.feature(link.feature).map(|f| f.body_names.clone()).unwrap_or_default();
        let renamed_source = if step_file { None } else { source_names_as_now(&link.source_names, &feature.kind, &feature.body_names) };
        let old_source_names = renamed_source.as_deref().unwrap_or(&link.source_names);
        let mut update_source_names = false;
        // A STEP file that changed: what it made before, for its components to follow.
        let old_step = match doc.feature(link.feature).map(|f| &f.kind) {
            Some(FeatureKind::Import { components, skip, .. }) if step_file && changed => {
                Some(super::file::import::OldStep { tree: components.clone(), names: names_before.clone(), skip: skip.clone() })
            }
            _ => None,
        };
        let import = feature.import.clone();
        if let Some(f) = doc.feature_mut(link.feature) {
            match (&mut f.kind, feature.kind) {
                // An unchanged STEP file gives back the text it was saved without; the tree,
                // the skipped placements and the body names stay as the design saved them.
                (FeatureKind::Import { step, .. }, FeatureKind::Import { step: read, .. }) if step_file && !changed => {
                    *step = read;
                    update_source_names = link.source_names.is_empty();
                }
                (_, kind) => {
                    if f.body_names.is_empty() {
                        f.body_names = feature.body_names;
                        if let Some(next_inherited) = unpinned_inherited.take() {
                            realigned = Some((next_inherited, Vec::new()));
                        }
                    } else {
                        let old_records = match &f.kind {
                            FeatureKind::Import { records, .. } => records.as_deref(),
                            _ => None,
                        };
                        let new_records = match &kind {
                            FeatureKind::Import { records, .. } => records.as_deref(),
                            _ => None,
                        };
                        let out = realign_linked_bodies_with_records(
                            old_source_names,
                            "",
                            old_records,
                            new_records,
                            "",
                            solidcraft_io::StepNames::default(),
                            false,
                            &f.body_names,
                            &link.inherited,
                            &new_source_names,
                            &feature.body_names,
                            &other_bodies,
                            &f.link_faces,
                            &faces,
                            None,
                        );
                        f.body_names = out.body_names;
                        if !f.link_threads.is_empty() {
                            let remapped: Vec<Vec<solidcraft_doc::ThreadInfo>> =
                                out.old_slots.iter().map(|slot| slot.and_then(|k| f.link_threads.get(k)).cloned().unwrap_or_default()).collect();
                            f.link_threads = if remapped.iter().all(Vec::is_empty) { Vec::new() } else { remapped };
                        }
                        realigned = Some((out.inherited, out.removed));
                    }
                    f.kind = kind;
                    // A changed STEP file was read with the units the import had: only Update Links
                    // reads them anew. A design's bodies are this build's own text.
                    if !step_file {
                        f.complex_unit_factors = matches!(f.kind, FeatureKind::Import { records: None, .. });
                    }
                    f.link_faces = faces.into();
                    // The version these numbers were for is not at hand to match the faces to.
                    f.link_face_numbers = Default::default();
                    update_source_names = true;
                }
            }
        }
        let removed = if let Some((next_inherited, removed)) = realigned {
            if !step_file && let Some(kept) = doc.links.get_mut(&comp) {
                kept.inherited = next_inherited;
            }
            removed
        } else {
            Vec::new()
        };
        if update_source_names && let Some(kept) = doc.links.get_mut(&comp) {
            kept.source_names = new_source_names;
        }
        // The mesh bodies a linked design brings, left out with its solids. A design that has
        // mesh bodies only since this one was saved has no Mesh Import feature here: the link
        // is reported as changed, and Update Links brings them in. One that has none left loses
        // the feature, as Update Links deletes it ([`set_link_meshes`]): left empty, Update Links
        // would find nothing changed and keep it.
        if !step_file && let Some(id) = mesh_feature_of(doc, comp, &link) {
            match doc.feature_mut(id).map(|f| &mut f.kind) {
                Some(FeatureKind::MeshImport { meshes: held, .. }) if held.is_empty() && !meshes.is_empty() => *held = meshes,
                Some(FeatureKind::MeshImport { meshes: held, .. }) if held.is_empty() => {
                    if let Err(e) = doc.delete_feature(id) {
                        warnings.push(format!("{name}: its design has no mesh bodies now, and its empty Mesh Import feature stays: {e}"));
                    }
                }
                _ => {}
            }
        }
        // Sync a structured link's component tree, occurrences, and body assignments before
        // evaluation so bodies or components added to a nested linked part reach every reused
        // subassembly placement (#29575).
        if !step_file && link.tree.is_some() {
            let removed_for_sync: Vec<String> = removed.iter().filter(|n| !other_bodies.contains(n.as_str())).cloned().collect();
            if let Err(e) = tree::sync_doc_before_eval(
                doc,
                comp,
                link.feature,
                &source_tree,
                tree::Keep::of(link.tree.as_ref()),
                &removed_for_sync,
                &mut warnings,
            ) {
                warnings.push(format!("{name}: {e}"));
            }
        }
        if let Some(old) = old_step
            && let Some(f) = doc.feature(link.feature)
            && let FeatureKind::Import { skip, body_index, .. } = &f.kind
        {
            let built: std::collections::BTreeMap<usize, String> = f
                .body_names
                .iter()
                .enumerate()
                .take(import.bodies.len())
                .filter(|(k, _)| !skip.contains(&(*k as u64)))
                .map(|(k, name)| (k, name.clone()))
                .collect();
            let selected = body_index.is_some();
            match super::file::import::sync_step_structure(doc, comp, &old, &import, selected, &built) {
                Ok(notes) => warnings.extend(notes.into_iter().map(|note| format!("{name}: {note}"))),
                Err(e) => warnings.push(format!("{name}: {e}")),
            }
        }
        let lost = lost_body_overrides(doc, link.feature, &removed, &other_bodies, &names_before, &link.inherited);
        warnings.extend(lost.into_iter().map(|lost| format!("{name}: {lost}")));
        remove_stale_body_properties(doc, link.feature, &removed, &other_bodies);
    }
    warnings
}

/// The Import feature and face names the file of `link` gives now, and whether that file
/// changed since the link last read it, for a design opened from `from`; `mode` as in [`source_bodies`].
fn left_out_bodies(link: &DesignLink, from: Option<&str>, mode: StepImportMode, validation: solidcraft_kernel::Validation) -> Result<LeftOut> {
    link_refused(from, &link.path)?;
    let file = resolve(from, &link.path);
    if link.step_names.is_some() {
        // A STEP file links nothing, so it needs none of the guards against loops below.
        return left_out_step(link, &file, from, mode, validation);
    }
    let target = absolute(&file);
    let (depth, again) = READING.with(|reading| {
        let reading = reading.borrow();
        (reading.opening.len(), reading.opening.iter().flatten().any(|open| *open == target || same_file(open, &target)))
    });
    let refuse = |why: String| {
        READING.with(|reading| reading.borrow_mut().refused += 1);
        Err(EngineError::Other(why))
    };
    if again {
        return refuse(format!("{}: it links back to a design that links it, so its bodies cannot be read", file.display()));
    }
    if depth >= OPENING_DEPTH {
        return refuse(format!("{}: linked designs saved without bodies are nested more than {OPENING_DEPTH} deep", file.display()));
    }
    let configuration = selected_configuration(link);
    let structure = link.tree.is_some();
    let joints = structure && link.tree.as_ref().is_some_and(|tree| !tree.flexible.is_empty());
    let allowed_by = READING.with(|reading| {
        let reading = reading.borrow();
        (reading.which == LinkedRead::Folder).then(|| reading.opening.get(1).cloned().flatten()).flatten()
    });
    let key = (target, configuration.map(|c| (c.row, c.identity, c.parameters)), allowed_by, depth, structure, joints);
    let read = match reading_read_acquire(&key) {
        ReadAcquire::Ready(read) => *read,
        acquired => {
            let (refused, again) = READING.with(|reading| {
                let reading = reading.borrow();
                (reading.refused, reading.again)
            });
            if again >= READ_AGAIN {
                drop(acquired);
                return refuse(format!(
                    "{}: the linked designs saved without bodies link each other in too many ways to read them all; Update Links reads it once the loop is gone",
                    file.display()
                ));
            }
            let read = read_once(&file, from, configuration, structure, joints, validation);
            // What a design gives after a link below it was refused for its place in this chain
            // is not what another chain gets.
            let cacheable = READING.with(|reading| {
                let mut reading = reading.borrow_mut();
                if reading.refused == refused {
                    true
                } else {
                    reading.again += 1;
                    false
                }
            });
            if let ReadAcquire::Claimed(claim) = acquired {
                claim.finish(cacheable.then(|| read.clone()));
            }
            read
        }
    };
    let (name, kind, body_names, invisible, warnings, import, faces, digest, meshes, repair_notes, source_tree) = read.map_err(EngineError::Other)?;
    let changed = link.file_sha256.as_deref().is_some_and(|kept| !digest.matches(kept));
    Ok((solidcraft_io::StepFeature { name, kind, body_names, invisible, warnings, import }, faces, changed, meshes, repair_notes, source_tree))
}

/// [`left_out_step`]'s single read of a linked STEP file at `file`, for a design opened from `from`.
fn read_step_once(
    file: &Path,
    from: Option<&str>,
    step_names: &str,
    mode: StepImportMode,
    validation: solidcraft_kernel::Validation,
) -> StepReadOnce {
    let bytes = read_link(file, from, false).map_err(|e| e.to_string())?;
    let probe = DesignLink { step_names: Some(step_names.to_string()), ..Default::default() };
    let ((_, feature, ..), ..) = source_bodies(file, &bytes, &probe, mode, validation, false, false).map_err(|e| e.to_string())?;
    let solidcraft_io::StepFeature { name, kind, body_names, invisible, warnings, import } = feature;
    Ok((name, kind, body_names, invisible, warnings, import, FileDigests::of_with_whole(&bytes, false, true)))
}

/// [`left_out_bodies`] for a linked STEP file at `file`: read again as Update Links reads it
/// ([`source_bodies`]), with the link's naming rule; `mode` as there.
fn left_out_step(
    link: &DesignLink,
    file: &Path,
    from: Option<&str>,
    mode: StepImportMode,
    validation: solidcraft_kernel::Validation,
) -> Result<LeftOut> {
    let step_names = link.step_names.as_deref().unwrap_or_default();
    let key = (absolute(file), mode, step_names.to_string());
    let read = match reading_step_get(&key) {
        Some(read) => read,
        None => {
            let read = read_step_once(file, from, step_names, mode, validation);
            reading_step_insert(key, read.clone());
            read
        }
    };
    let (name, kind, body_names, invisible, warnings, import, digest) = read.map_err(EngineError::Other)?;
    let changed = link.file_sha256.as_deref().is_some_and(|kept| !digest.matches(kept));
    Ok((
        solidcraft_io::StepFeature { name, kind, body_names, invisible, warnings, import },
        Vec::new(),
        changed,
        Vec::new(),
        Vec::new(),
        tree::SourceTree::default(),
    ))
}

/// [`left_out_bodies`]' read of the design at `file`, for a design opened from `from`.
/// `structure`: the link keeps the design's components (`DesignLink::tree`), so its Import
/// feature holds the bodies of each component's first placement only, and the link shows the
/// other placements itself ([`session_bodies`]). Read flat, every placement would be a body of
/// its own there, and a component placed twice would show its second placement twice (#25325).
fn read_once(
    file: &Path,
    from: Option<&str>,
    configuration: Option<SelectedConfiguration>,
    structure: bool,
    joints: bool,
    validation: solidcraft_kernel::Validation,
) -> ReadOnce {
    let bytes = read_link(file, from, false).map_err(|e| e.to_string())?;
    let ((_, feature, faces, _, _, meshes, repair_notes), source_tree, _) =
        design_bodies_reusing(&Source::File(file.to_path_buf()), &bytes, configuration, validation, structure, joints, true)
            .map_err(|e| e.to_string())?;
    let solidcraft_io::StepFeature { name, kind, body_names, invisible, warnings, import } = feature;
    Ok((
        name,
        kind,
        body_names,
        invisible,
        warnings,
        import,
        faces,
        FileDigests::of_with_whole(&bytes, false, true),
        meshes,
        repair_notes,
        source_tree,
    ))
}

/// The bodies of a linked design: its name, the Import feature that holds its solids and the
/// names the design gives their faces (`Feature::link_faces`), with the source's design
/// properties, its mesh bodies as placed in it, and source repair notes.
type Linked = (String, solidcraft_io::StepFeature, Vec<Vec<String>>, solidcraft_doc::Metadata, Vec<SourceProperties>, Vec<MeshData>, Vec<String>);

/// A linked design's canvases and decals, each on a plane in the design's own coordinates (the
/// frame its linked bodies come in) and with the face it is attached to there.
#[derive(Clone, Default)]
struct LinkedImages {
    images: Vec<LinkedImage>,
    /// The images the design has that have no place in it now, as one on a suppressed body.
    unplaced: Vec<ObjectId>,
    /// What could not be carried as it is.
    warnings: Vec<String>,
}

#[derive(Clone)]
struct LinkedImage {
    canvas: solidcraft_doc::canvas::Canvas,
    face: Option<solidcraft_doc::canvas::LinkedCanvasFace>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct SourceProperties {
    material: String,
    definition: Option<UserMaterial>,
    /// The material's contact properties in the linked design (`material.contact`).
    contact: Option<solidcraft_doc::ContactProperties>,
    appearance: Option<solidcraft_doc::appearance::Look>,
    /// Resolved authored overrides, by the face index in this imported body.
    faces: Vec<(usize, solidcraft_doc::appearance::Look)>,
    threads: Vec<solidcraft_doc::ThreadInfo>,
    /// The design shows this body hidden: Insert Design places it hidden too (#25107).
    hidden: bool,
    /// For a link that keeps the design's components: the design's placements (paths of its own
    /// occurrence ids) at which it shows this body hidden, whatever hides it there (#29358).
    hidden_at: Vec<Vec<u64>>,
    /// Names of the browser body groups from the top of the body's component folder down to the
    /// group holding it (empty when ungrouped), carried into the linked component (#26207).
    folder: Vec<String>,
    /// The design leaves this body out of the mass (`body.mass`), so the link does too (#37781).
    massless: bool,
    /// The mass the design gives this body with `body.mass` (kg).
    mass: Option<f64>,
}

struct LruNode<K, V> {
    key: K,
    value: V,
    prev: Option<usize>,
    next: Option<usize>,
}

/// Bounded O(1) `HashMap`-indexed LRU cache used by [`READS`] and [`DIGESTS`].
struct LruCache<K, V> {
    capacity: usize,
    map: std::collections::HashMap<K, usize>,
    nodes: Vec<Option<LruNode<K, V>>>,
    free: Vec<usize>,
    head: Option<usize>,
    tail: Option<usize>,
}

impl<K: Eq + Hash + Clone, V> LruCache<K, V> {
    fn new(capacity: usize) -> Self {
        Self { capacity, map: std::collections::HashMap::new(), nodes: Vec::new(), free: Vec::new(), head: None, tail: None }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.map.len()
    }

    fn clear(&mut self) {
        self.map.clear();
        self.nodes.clear();
        self.free.clear();
        self.head = None;
        self.tail = None;
    }

    fn peek(&self, key: &K) -> Option<&V> {
        let &idx = self.map.get(key)?;
        self.nodes.get(idx).and_then(Option::as_ref).map(|node| &node.value)
    }

    fn peek_mut(&mut self, key: &K) -> Option<&mut V> {
        let &idx = self.map.get(key)?;
        self.nodes.get_mut(idx).and_then(Option::as_mut).map(|node| &mut node.value)
    }

    fn get(&mut self, key: &K) -> Option<&V> {
        let &idx = self.map.get(key)?;
        self.move_to_front(idx);
        self.nodes.get(idx).and_then(Option::as_ref).map(|node| &node.value)
    }

    fn insert(&mut self, key: K, value: V) {
        if self.capacity == 0 {
            return;
        }
        if let Some(&idx) = self.map.get(&key) {
            if let Some(node) = self.nodes.get_mut(idx).and_then(Option::as_mut) {
                node.value = value;
            }
            self.move_to_front(idx);
            return;
        }
        let idx = if self.map.len() >= self.capacity {
            let Some(evict_idx) = self.tail else {
                return;
            };
            self.detach(evict_idx);
            if let Some(old) = self.nodes.get_mut(evict_idx).and_then(Option::take) {
                self.map.remove(&old.key);
            }
            evict_idx
        } else if let Some(slot) = self.free.pop() {
            slot
        } else {
            let slot = self.nodes.len();
            self.nodes.push(None);
            slot
        };
        self.map.insert(key.clone(), idx);
        if let Some(slot) = self.nodes.get_mut(idx) {
            *slot = Some(LruNode { key, value, prev: None, next: None });
        }
        self.attach_front(idx);
    }

    fn detach(&mut self, idx: usize) {
        let Some((prev, next)) = self.nodes.get(idx).and_then(Option::as_ref).map(|node| (node.prev, node.next)) else {
            return;
        };
        if let Some(p) = prev {
            if let Some(node) = self.nodes.get_mut(p).and_then(Option::as_mut) {
                node.next = next;
            }
        } else {
            self.head = next;
        }
        if let Some(n) = next {
            if let Some(node) = self.nodes.get_mut(n).and_then(Option::as_mut) {
                node.prev = prev;
            }
        } else {
            self.tail = prev;
        }
        if let Some(node) = self.nodes.get_mut(idx).and_then(Option::as_mut) {
            node.prev = None;
            node.next = None;
        }
    }

    fn attach_front(&mut self, idx: usize) {
        let old_head = self.head;
        if let Some(node) = self.nodes.get_mut(idx).and_then(Option::as_mut) {
            node.prev = None;
            node.next = old_head;
        }
        if let Some(h) = old_head {
            if let Some(node) = self.nodes.get_mut(h).and_then(Option::as_mut) {
                node.prev = Some(idx);
            }
        } else {
            self.tail = Some(idx);
        }
        self.head = Some(idx);
    }

    fn move_to_front(&mut self, idx: usize) {
        if self.head == Some(idx) {
            return;
        }
        self.detach(idx);
        self.attach_front(idx);
    }
}

/// What a linked file last gave, by the file: digests of its bytes, of the STEP text it gave and
/// of its face names, and that read's warnings and source properties. Update Links evaluates
/// a file again only when its bytes or the linked bodies changed since (#5606). Bounded LRU.
static READS: std::sync::OnceLock<Mutex<LruCache<LinkReadKey, LinkRead>>> = std::sync::OnceLock::new();
const READS_SIZE: usize = 2048;

/// Tests that insert into [`READS`] and read it back across several operations take this lock,
/// so the 320-entry burst of `lru_cache_eviction_and_over_256_entry_hits_for_digests_and_reads`
/// cannot evict their entries while they run (#29786). Taken before [`FILE_DIGEST_TEST_LOCK`],
/// never the other way round.
#[cfg(test)]
static READS_TEST_LOCK: Mutex<()> = Mutex::new(());

fn reads_cache() -> &'static Mutex<LruCache<LinkReadKey, LinkRead>> {
    READS.get_or_init(|| Mutex::new(LruCache::new(READS_SIZE)))
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct LinkReadKey {
    file: PathBuf,
    configuration: Option<SelectedConfiguration>,
    step_names: Option<String>,
    step_mode: StepImportMode,
}

/// Bounded LRU negative cache of linked designs that deterministically failed evaluation (a
/// failing feature or failing link-parameter override). Keyed by exact file path, file byte
/// SHA-256, configuration, validation mode, tolerance-heal preference, rigor policy, and kernel, and only
/// populated for designs with no links of their own (`doc.links.is_empty()`), so any file edit or
/// nested link fix invalidates immediately (#27285).
#[derive(Clone, PartialEq, Eq, Hash)]
struct FailedDesignKey {
    file: PathBuf,
    bytes_sha256: String,
    configuration: Option<SelectedConfiguration>,
    validation: solidcraft_kernel::Validation,
    heals: bool,
    follow_designs: bool,
    made_by: solidcraft_doc::kernel_stamp::KernelKey,
}

#[derive(Clone)]
enum FailedDesignReason {
    FeatureFailed(String),
    LinkParametersFailed(String),
}

impl FailedDesignReason {
    fn to_error(&self, shown: &str) -> EngineError {
        match self {
            FailedDesignReason::FeatureFailed(e) => {
                EngineError::Other(format!("{shown}: the design has a feature that fails ({e}); fix it before linking it"))
            }
            FailedDesignReason::LinkParametersFailed(e) => {
                EngineError::Other(format!("{shown}: with the link's parameters the part fails to build: {e}"))
            }
        }
    }
}

static FAILED_DESIGN_READS: Mutex<Vec<(FailedDesignKey, FailedDesignReason)>> = Mutex::new(Vec::new());
const FAILED_DESIGN_READS_SIZE: usize = 64;

fn failed_design_key(
    source: &Source,
    bytes: &[u8],
    configuration: Option<SelectedConfiguration>,
    validation: solidcraft_kernel::Validation,
) -> Option<FailedDesignKey> {
    let file = source.file()?;
    Some(FailedDesignKey {
        file: absolute(file),
        bytes_sha256: DesignLink::file_digest(bytes),
        configuration,
        validation,
        heals: solidcraft_kernel::heals_tolerance_defects(),
        follow_designs: solidcraft_kernel::rigor::for_design(false) == solidcraft_kernel::rigor::Rigor::Fast,
        made_by: solidcraft_doc::kernel_stamp::KernelKey::here(),
    })
}

fn lookup_failed_design_read(key: &FailedDesignKey) -> Option<FailedDesignReason> {
    let mut cache = FAILED_DESIGN_READS.lock().ok()?;
    let pos = cache.iter().position(|(k, _)| k == key)?;
    let entry = cache.remove(pos);
    let reason = entry.1.clone();
    cache.push(entry);
    Some(reason)
}

fn remember_failed_design_read(key: FailedDesignKey, reason: FailedDesignReason) {
    let Ok(mut cache) = FAILED_DESIGN_READS.lock() else { return };
    cache.retain(|(k, _)| k != &key);
    if cache.len() >= FAILED_DESIGN_READS_SIZE {
        cache.remove(0);
    }
    cache.push((key, reason));
}

#[cfg(test)]
static FAILED_DESIGN_TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
fn clear_failed_design_reads() {
    if let Ok(mut cache) = FAILED_DESIGN_READS.lock() {
        cache.clear();
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct SelectedConfiguration {
    /// The source's configuration row, when the link selects one.
    row: Option<u64>,
    identity: Option<u64>,
    /// The values the part is built with on top of the row ([`LinkParameters`]).
    parameters: Option<&'static LinkParameters>,
}

/// Why the row a link selected no longer matches its source: the source deleted the row (nothing
/// has its id), or another row now has that id (a row made again after an undo).
fn configuration_mismatch(doc: &Document, row: u64) -> &'static str {
    if doc.configs.rows.iter().any(|r| r.id == row) { "was replaced" } else { "was deleted from the source design" }
}

pub(super) fn selected_configuration(link: &DesignLink) -> Option<SelectedConfiguration> {
    let parameters = LinkParameters::intern(&link.parameters);
    (link.configuration.is_some() || parameters.is_some()).then_some(SelectedConfiguration {
        row: link.configuration,
        identity: link.configuration_identity,
        parameters,
    })
}

#[derive(Clone)]
struct LinkRead {
    bytes: u64,
    step: u64,
    faces: u64,
    warnings: Vec<String>,
    /// Source repairs, reported even when opening an unchanged link.
    repair_notes: Vec<String>,
    properties: Vec<SourceProperties>,
    metadata: solidcraft_doc::Metadata,
    /// Deterministic content digest of the mesh bodies it gave, avoiding retaining full mesh
    /// coordinate/triangle buffers in [`READS`].
    meshes: u64,
    body_names: Vec<String>,
    /// The design's images, when the read was of a design ([`remember_images`]).
    images: Option<std::sync::Arc<SourceImages>>,
}

/// What a read of a linked design keeps of its images, without their pictures.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct SourceImages {
    /// Each image's id in the design, with a digest of its picture.
    pictures: Vec<(ObjectId, u64)>,
    /// [`LinkedImages::unplaced`].
    unplaced: Vec<ObjectId>,
    on_faces: ImagesOnFaces,
}

impl SourceImages {
    /// Whether the images `link` brought into `comp` are the design's, with the same pictures. One
    /// deleted here stays deleted, and a link that records none has none to follow.
    fn same_pictures(&self, doc: &Document, comp: u64, link: &DesignLink) -> bool {
        let Some(brought) = &link.canvases else { return true };
        brought.iter().all(|(from, here)| {
            self.pictures.iter().any(|(source, _)| source == from) || (self.unplaced.contains(from) && waits_for_its_face(doc, comp, *here))
        }) && self.pictures.iter().all(|(source, picture)| {
            brought.iter().find(|(from, _)| from == source).is_some_and(|(_, here)| {
                doc.canvases.iter().find(|c| c.id == *here && c.component == comp).is_none_or(|c| picture_digest(c) == *picture)
            })
        })
    }

    /// Whether an image the design has on a face is on a fixed plane here, as links brought them
    /// before.
    fn any_unattached(&self, doc: &Document, comp: u64, link: &DesignLink) -> bool {
        self.on_faces.iter().any(|(source, _)| {
            link.canvases.iter().flatten().filter(|(from, _)| from == source).any(|(_, here)| {
                doc.canvases.iter().any(|c| c.id == *here && c.component == comp && matches!(c.plane, solidcraft_doc::PlaneRef::Custom { .. }))
            })
        })
    }
}

fn picture_digest(canvas: &solidcraft_doc::canvas::Canvas) -> u64 {
    let photo = digest(&(&canvas.format, &canvas.data, canvas.pixels));
    let Some((corners, size)) = laid_flat(canvas) else { return photo };
    digest(&(photo, corners.map(|p| [p.x, p.y].map(f64::to_bits)), size.map(f64::to_bits)))
}

/// How `canvas` lays its photo flat (#39296): the rectangle's corners in it, and its size.
fn laid_flat(canvas: &solidcraft_doc::canvas::Canvas) -> Option<([cad_values::Vec2; 4], [f64; 2])> {
    canvas.perspective.as_ref().map(|p| (p.corners, [p.width, p.height]))
}

#[cfg(test)]
thread_local! {
    /// Linked designs read and evaluated on this thread, for tests.
    static EVALUATED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Linked designs that fast-failed from a current saved model cache before evaluation, for tests.
    static FAST_FAILED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Linked designs that hit `FAILED_DESIGN_READS` before parsing/evaluation, for tests.
    static FAILED_CACHE_HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Of those, the ones whose evaluation came from the local store, for tests.
    static REUSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Linked STEP files parsed on this thread, for tests.
    static STEP_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Uncached file SHA-256 digests computed on this thread, for tests.
    static FILE_HASH_COMPUTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// `Session::refresh()` calls made inside `update_links` on this thread, for tests.
    static UPDATE_LINKS_REFRESHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Run `f` over `items` in parallel when there is more than one item, propagating this thread's
/// `vfs::ThreadContext` (path scope and one-action allowed network hosts) and merging test
/// counters from helper threads back into the calling thread.
fn map_link_work<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<Option<R>> {
    if items.len() <= 1 {
        return items.iter().map(|item| Some(f(item))).collect();
    }
    let caller = std::thread::current().id();
    let vfs_ctx = solidcraft_io::vfs::ThreadContext::current();
    #[cfg(test)]
    {
        let raw = solidcraft_kernel::map_on_threads(items, MAX_LINK_WORKERS, |item| {
            if std::thread::current().id() == caller {
                (f(item), 0usize, 0usize, 0usize, 0usize)
            } else {
                vfs_ctx.run(|| {
                    let eval_before = EVALUATED.with(std::cell::Cell::get);
                    let reused_before = REUSED.with(std::cell::Cell::get);
                    let step_before = STEP_READS.with(std::cell::Cell::get);
                    let hash_before = FILE_HASH_COMPUTED.with(std::cell::Cell::get);
                    let out = f(item);
                    let eval_delta = EVALUATED.with(std::cell::Cell::get).saturating_sub(eval_before);
                    let reused_delta = REUSED.with(std::cell::Cell::get).saturating_sub(reused_before);
                    let step_delta = STEP_READS.with(std::cell::Cell::get).saturating_sub(step_before);
                    let hash_delta = FILE_HASH_COMPUTED.with(std::cell::Cell::get).saturating_sub(hash_before);
                    (out, eval_delta, reused_delta, step_delta, hash_delta)
                })
            }
        });
        let (mut eval_add, mut reused_add, mut step_add, mut hash_add) = (0usize, 0usize, 0usize, 0usize);
        let out = raw
            .into_iter()
            .map(|entry| {
                entry.map(|(value, e, r, s, h)| {
                    eval_add = eval_add.saturating_add(e);
                    reused_add = reused_add.saturating_add(r);
                    step_add = step_add.saturating_add(s);
                    hash_add = hash_add.saturating_add(h);
                    value
                })
            })
            .collect();
        if eval_add > 0 {
            EVALUATED.with(|n| n.set(n.get().saturating_add(eval_add)));
        }
        if reused_add > 0 {
            REUSED.with(|n| n.set(n.get().saturating_add(reused_add)));
        }
        if step_add > 0 {
            STEP_READS.with(|n| n.set(n.get().saturating_add(step_add)));
        }
        if hash_add > 0 {
            FILE_HASH_COMPUTED.with(|n| n.set(n.get().saturating_add(hash_add)));
        }
        out
    }
    #[cfg(not(test))]
    {
        solidcraft_kernel::map_on_threads(items, MAX_LINK_WORKERS, |item| {
            if std::thread::current().id() == caller { f(item) } else { vfs_ctx.run(|| f(item)) }
        })
    }
}

fn digest<T: Hash + ?Sized>(value: &T) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

fn canon_f32(v: f32) -> u32 {
    if v == 0.0 { 0.0f32.to_bits() } else { v.to_bits() }
}

/// Deterministic content digest of linked [`MeshData`] slices matching [`MeshData::eq`] without
/// retaining vertex/triangle buffers in [`READS`].
fn meshes_digest(meshes: &[MeshData]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    meshes.len().hash(&mut h);
    for mesh in meshes {
        mesh.name.hash(&mut h);
        mesh.color.map(|c| c.map(canon_f32)).hash(&mut h);
        solidcraft_doc::mesh_content_digest(mesh).hash(&mut h);
    }
    h.finish()
}

/// Warnings, source properties and design properties of the last read of `file`, when it had these
/// bytes and gave the STEP text `step`, the face names `faces` and the mesh bodies `meshes`: the
/// bodies it gives are the ones the link holds.
#[allow(clippy::too_many_arguments)]
fn unchanged_read(
    file: &Path,
    configuration: Option<SelectedConfiguration>,
    step_names: Option<&str>,
    step_mode: StepImportMode,
    bytes: u64,
    step: u64,
    faces: u64,
    meshes: &[MeshData],
) -> Option<(Vec<String>, Vec<SourceProperties>, solidcraft_doc::Metadata, Vec<String>)> {
    let key = LinkReadKey { file: link_target(file), configuration, step_names: step_names.map(str::to_string), step_mode };
    let meshes = meshes_digest(meshes);
    {
        let mut reads = reads_cache().lock().ok()?;
        if let Some(r) = reads.get(&key)
            && r.bytes == bytes
            && r.step == step
            && r.faces == faces
            && r.meshes == meshes
        {
            return Some((
                r.warnings.iter().chain(&r.repair_notes).cloned().collect(),
                r.properties.clone(),
                r.metadata.clone(),
                r.body_names.clone(),
            ));
        }
    }
    let loaded = link_reads_cache::load(&key, bytes, step, faces, meshes)?;
    let out = (
        loaded.warnings.iter().chain(&loaded.repair_notes).cloned().collect(),
        loaded.properties.clone(),
        loaded.metadata.clone(),
        loaded.body_names.clone(),
    );
    if let Ok(mut reads) = reads_cache().lock() {
        reads.insert(key, loaded);
    }
    Some(out)
}

fn read_was_remembered(
    file: &Path,
    configuration: Option<SelectedConfiguration>,
    step_names: Option<&str>,
    step_mode: StepImportMode,
    bytes: u64,
) -> bool {
    let key = LinkReadKey { file: link_target(file), configuration, step_names: step_names.map(str::to_string), step_mode };
    reads_cache().lock().ok().is_some_and(|reads| reads.peek(&key).is_some_and(|r| r.bytes == bytes))
}

fn import_source_digest(step: &str, records: Option<&solidcraft_kernel::ImportRecords>) -> u64 {
    match records {
        Some(r) => {
            let key = solidcraft_kernel::records_digest(r).map_or((0, 0), |d| (d.hash, d.bytes));
            digest(&(1u8, step.as_bytes(), key))
        }
        None => digest(&(0u8, step.as_bytes())),
    }
}

#[allow(clippy::too_many_arguments)]
fn remember_read_parts(
    file: &Path,
    configuration: Option<SelectedConfiguration>,
    step_names: Option<&str>,
    step_mode: StepImportMode,
    bytes: u64,
    kind: &FeatureKind,
    body_names: &[String],
    warnings: &[String],
    repair_notes: &[String],
    faces: &[Vec<String>],
    properties: &[SourceProperties],
    metadata: &solidcraft_doc::Metadata,
    meshes: &[MeshData],
) {
    let FeatureKind::Import { step, records, .. } = kind else { return };
    let key = LinkReadKey { file: link_target(file), configuration, step_names: step_names.map(str::to_string), step_mode };
    let meshes = meshes_digest(meshes);
    let entry = LinkRead {
        bytes,
        step: import_source_digest(step, records.as_deref()),
        faces: digest(faces),
        warnings: warnings.to_vec(),
        repair_notes: repair_notes.to_vec(),
        properties: properties.to_vec(),
        metadata: metadata.clone(),
        meshes,
        body_names: body_names.to_vec(),
        images: None,
    };
    if let Ok(mut reads) = reads_cache().lock() {
        reads.insert(key.clone(), entry.clone());
    }
    link_reads_cache::store(&key, &entry);
}

/// Keeps what Update Links needs of a design's images with the read just remembered.
fn remember_images(
    file: &Path,
    configuration: Option<SelectedConfiguration>,
    step_names: Option<&str>,
    step_mode: StepImportMode,
    bytes: u64,
    images: &LinkedImages,
) {
    let key = LinkReadKey { file: link_target(file), configuration, step_names: step_names.map(str::to_string), step_mode };
    let pictures = images.images.iter().map(|image| (image.canvas.id, picture_digest(&image.canvas))).collect();
    let images = std::sync::Arc::new(SourceImages { pictures, unplaced: images.unplaced.clone(), on_faces: images_on_faces(&images.images) });
    let read = reads_cache().lock().ok().and_then(|mut reads| {
        let read = reads.peek_mut(&key).filter(|read| read.bytes == bytes)?;
        read.images = Some(images);
        Some(read.clone())
    });
    // Kept on disk too: after a restart, other pictures on the same bodies are still told apart.
    if let Some(read) = read {
        link_reads_cache::store(&key, &read);
    }
}

/// The images kept with the last read of `file` ([`remember_images`]), when it had these bytes.
fn remembered_images(
    file: &Path,
    configuration: Option<SelectedConfiguration>,
    step_names: Option<&str>,
    step_mode: StepImportMode,
    bytes: u64,
) -> Option<std::sync::Arc<SourceImages>> {
    let key = LinkReadKey { file: link_target(file), configuration, step_names: step_names.map(str::to_string), step_mode };
    let reads = reads_cache().lock().ok()?;
    reads.peek(&key).filter(|read| read.bytes == bytes)?.images.clone()
}

#[allow(clippy::too_many_arguments)]
fn remember_read(
    file: &Path,
    configuration: Option<SelectedConfiguration>,
    step_names: Option<&str>,
    step_mode: StepImportMode,
    bytes: u64,
    feature: &solidcraft_io::StepFeature,
    faces: &[Vec<String>],
    properties: &[SourceProperties],
    metadata: &solidcraft_doc::Metadata,
    meshes: &[MeshData],
    repair_notes: &[String],
) {
    remember_read_parts(
        file,
        configuration,
        step_names,
        step_mode,
        bytes,
        &feature.kind,
        &feature.body_names,
        &feature.warnings,
        repair_notes,
        faces,
        properties,
        metadata,
        meshes,
    );
}

/// The bytes of the source at `file`, which must not be the design saved at `own`.
/// `any`: an importer plugin's file, which may have any name.
fn read_link(file: &Path, own: Option<&str>, any: bool) -> Result<Vec<u8>> {
    let shown = file.display().to_string();
    // A network location only when its server is allowed, a device never: judged from the text
    // before anything is asked of the disk (on Windows, resolving or reading `\\host\share\x`
    // connects to the host), so a refused path skips the self-link check, which resolves it, and
    // `read_linked_file` says why it is refused.
    let reachable = solidcraft_io::vfs::design_path_refusal(&shown, own).is_none();
    if reachable && let Some(own) = own.filter(|o| same_file(Path::new(o), file)) {
        return Err(component_cycle_error([absolute(Path::new(own)), file.to_path_buf()]));
    }
    read_linked_file(file, own, any).map_err(|e| EngineError::Other(e.reason))
}

/// [`read_link`] of a design, which must not link back to the design saved at `own` through
/// any chain of links. The walk reads only the link lists of the designs it visits.
fn read_link_checked(file: &Path, own: Option<&str>) -> Result<Vec<u8>> {
    let bytes = read_link(file, own, false)?;
    // Linking is refused only for a proven loop; an unfinished check is reported where it matters.
    let _ = check_link_candidate(file, own, &bytes)?;
    Ok(bytes)
}

/// A failed read as a [`LinkFailure`] reports it: the words, and the cycle when it is one.
fn link_failure(e: EngineError) -> (String, Option<Vec<String>>) {
    let cycle = match &e {
        EngineError::LinkCycle { paths } => Some(paths.clone()),
        _ => None,
    };
    (e.to_string(), cycle)
}

/// Whether the check finished (`false`: it stopped at a limit, so no loop was ruled out).
fn check_link_candidate(file: &Path, own: Option<&str>, bytes: &[u8]) -> Result<bool> {
    // A source that can't be read gets its usual detailed error when it is imported.
    match solidcraft_io::read_design_link_paths_bytes(bytes) {
        Ok(paths) => check_component_cycles(own, file, paths),
        Err(_) => Ok(true),
    }
}

type FileReadKey = (PathBuf, Option<std::ffi::OsString>);
/// The file's bytes, its digests, the hash of its bytes, and whether it is a design with links of
/// its own to files.
type FileReadResult = std::result::Result<(std::sync::Arc<Vec<u8>>, FileDigests, u64, bool), (String, Option<Vec<String>>)>;

/// Phase 2A reader for `update_links`: reads `file` once, queries/populates [`DIGESTS`] (keyed by
/// `(path, stamp, bytes_hash)`), uses single-pass ZIP inspection on a cache miss to extract both
/// outgoing link paths and the authored content SHA-256 without opening the container twice,
/// skips whole-file SHA-256 unless `need_whole` or non-design bytes require it, and runs cycle
/// detection through the shared [`CycleWalkCache`].
fn read_and_inspect_native_link(file: &Path, own: Option<&str>, need_whole: bool, cycle_cache: &CycleWalkCache) -> FileReadResult {
    let abs = absolute(file);
    let pre_generation = digests_cache().lock().ok().map(|cache| cache.generation);
    let pre_stamp = solidcraft_io::vfs::design_path_stamp(&abs.to_string_lossy(), own);
    let bytes = read_link(file, own, false).map_err(link_failure)?;
    let bytes_hash = digest(bytes.as_slice());
    let (link_paths, sha256) = match lookup_cached_for_bytes(&abs, own, false, bytes_hash, need_whole, pre_generation, pre_stamp) {
        Some(DigestBytesLookup::Hit { digests, link_paths: Some(paths), .. }) => (Some(paths), digests),
        Some(DigestBytesLookup::Hit { digests, link_paths: None, generation, stamp }) => {
            let paths = solidcraft_io::read_design_link_paths_bytes(&bytes).ok();
            if let Some(parsed) = paths.as_ref() {
                store_cached_entry(
                    abs,
                    false,
                    generation,
                    DigestEntry { stamp, bytes_hash, digests: digests.clone(), link_paths: Some(parsed.clone()) },
                );
            }
            (paths, digests)
        }
        Some(DigestBytesLookup::Miss { generation, stamp }) => {
            let (paths_res, content_res) = solidcraft_io::inspect_design_links_and_content_sha256(&bytes);
            let paths = paths_res.ok();
            let content = content_res.ok().map(|d| format!("{CONTENT_DIGEST_PREFIX}{d}"));
            let digests = FileDigests::from_content_and_bytes(content, &bytes, need_whole);
            if let Some(stamp) = stamp
                && (paths.is_some() || digests.content.is_some() || !solidcraft_io::is_design_path(&abs.to_string_lossy()))
            {
                store_cached_entry(abs, false, generation, DigestEntry { stamp, bytes_hash, digests: digests.clone(), link_paths: paths.clone() });
            }
            (paths, digests)
        }
        None => {
            let (paths_res, content_res) = solidcraft_io::inspect_design_links_and_content_sha256(&bytes);
            let paths = paths_res.ok();
            let content = content_res.ok().map(|d| format!("{CONTENT_DIGEST_PREFIX}{d}"));
            let digests = FileDigests::from_content_and_bytes(content, &bytes, need_whole);
            (paths, digests)
        }
    };
    let has_links = link_paths.as_ref().is_some_and(|paths| paths.iter().any(|path| !path.is_empty()));
    // A design's links must not lead back to this design: the link then keeps its bodies.
    if let Some(paths) = link_paths {
        let _ = check_component_cycles_cached(own, file, paths, cycle_cache).map_err(link_failure)?;
    }
    Ok((std::sync::Arc::new(bytes), sha256, bytes_hash, has_links))
}

/// The files of the links of `file`, a linked design read as `bytes`, that it holds older bodies
/// of: each link whose bodies the design keeps in its own file and whose file changed since the
/// design read it. Update Links takes such a design as it was saved, without going through its
/// links, so the design that links it says what it is behind on. One level: the nested design
/// says the same of its own links when it is updated. A nested file is read again only when its
/// time or size changed since it was last looked at ([`file_sha256_against`]). Nested importer
/// links follow the same consent rule as top-level ones ([`importer_file_refusal_for`]), judged
/// against the open design (`own`), and are neither read nor hashed until their folder is allowed.
fn stale_nested_links(
    file: &Path,
    bytes: &[u8],
    own: Option<&str>,
    link_folders: &[PathBuf],
    linked_files: &std::collections::BTreeSet<PathBuf>,
) -> Vec<PathBuf> {
    let Ok(kept) = solidcraft_io::read_design_kept_links_bytes(bytes) else {
        return Vec::new();
    };
    let from = file.to_string_lossy().into_owned();
    let from = Some(from.as_str());
    let mut stale: Vec<PathBuf> = Vec::new();
    for link in kept {
        if is_cancelled() {
            break;
        }
        let Some(read) = link.file_sha256 else { continue };
        if link_refusal(from, &link.path).is_some() {
            continue;
        }
        let nested = resolve(from, &link.path);
        if link.importer && importer_file_refusal_for(own, link_folders, linked_files, &nested).is_some() {
            continue;
        }
        // A file that cannot be read now is not said to be newer.
        let now = file_sha256_against(&nested, from, link.importer, &read);
        if now.is_some_and(|now| now != read) && !stale.contains(&nested) {
            stale.push(nested);
        }
    }
    stale
}

/// Read a configuration selector before any I/O. An explicit null follows the saved state.
fn configuration_key<'a>(p: &'a Value, default: Option<u64>, cmd: &str) -> Result<Option<RowKey<'a>>> {
    match p.get("configuration") {
        None => Ok(default.map(RowKey::Id)),
        Some(Value::Null) => Ok(None),
        Some(value) => RowKey::read(value).map(Some).ok_or_else(|| bad(cmd, "`configuration` must be a row name, id, or null")),
    }
}

/// Resolve a name once. Links keep the row's stable id through source row renames.
fn configuration_id(bytes: &[u8], key: Option<RowKey<'_>>, expected: Option<Option<u64>>) -> Result<Option<SelectedConfiguration>> {
    let Some(key) = key else { return Ok(None) };
    let doc = solidcraft_io::read_design(bytes).map_err(|e| EngineError::Other(e.to_string()))?;
    let selected = doc
        .configs
        .row(key)
        .map(|row| SelectedConfiguration { row: Some(row.id), identity: doc.configs.row_identity(row.id), parameters: None })
        .ok_or_else(|| EngineError::Other(format!("configuration `{key}` does not exist in the source design")))?;
    if expected.is_some_and(|identity| identity != selected.identity) {
        return Err(EngineError::Other(format!("configuration `{key}` was replaced; select a configuration again")));
    }
    Ok(Some(selected))
}

/// Validate a generator preview with the same source selection and evaluation as insertion.
pub(super) fn validate_generator(s: &Session, file: &Path, row: Option<&str>, parameters: &std::collections::BTreeMap<String, String>) -> Result<()> {
    let bytes = read_link(file, s.path.as_deref(), false)?;
    let selected = configuration_id(&bytes, row.map(RowKey::Name), None)?;
    let selected = with_parameters(selected, parameters);
    design_bodies(&Source::File(file.to_path_buf()), &bytes, selected, s.validation(), false, false)?;
    Ok(())
}

const CONTENT_DIGEST_PREFIX: &str = "content-v1:";

/// A design's content fingerprint: a SHA-256 of its authored parts, which a save that only
/// changes caches, signatures or container metadata leaves as it was. `None` when the bytes
/// are not a design that can be read.
fn content_fingerprint(bytes: &[u8]) -> Option<String> {
    solidcraft_io::design_content_sha256(bytes).ok().map(|digest| format!("{CONTENT_DIGEST_PREFIX}{digest}"))
}

/// What a linked file's bytes say of it now. A link keeps one of the two, by the version it was
/// saved with: older links keep the whole file's digest, newer ones the content fingerprint.
///
/// When `content` is `Some`, `whole` is computed lazily only if a legacy (non-`content-v1:`)
/// digest comparison actually requests it. When `content` is `None`, `whole` is always `Some`.
#[derive(Clone, Debug, PartialEq)]
struct FileDigests {
    /// `None` for an importer's file, a STEP file, or a design that can't be read.
    content: Option<String>,
    /// Whole-file SHA-256; `Some` whenever `content` is `None` or a legacy digest was requested.
    whole: Option<String>,
}

impl FileDigests {
    fn from_content_and_bytes(content: Option<String>, bytes: &[u8], need_whole: bool) -> Self {
        let whole = if content.is_none() || need_whole { Some(DesignLink::file_digest(bytes)) } else { None };
        FileDigests { content, whole }
    }

    /// The digests of `bytes`; `any`: an importer's file, which has no content fingerprint.
    fn of(bytes: &[u8], any: bool) -> Self {
        Self::of_with_whole(bytes, any, false)
    }

    /// [`Self::of`], computing the legacy whole-file SHA-256 immediately when `need_whole` is set.
    fn of_with_whole(bytes: &[u8], any: bool, need_whole: bool) -> Self {
        let content = if any { None } else { content_fingerprint(bytes) };
        Self::from_content_and_bytes(content, bytes, need_whole)
    }

    /// What a link made now keeps.
    fn current(&self) -> &str {
        self.content.as_deref().or(self.whole.as_deref()).unwrap_or("")
    }

    fn has_whole(&self) -> bool {
        self.whole.is_some()
    }

    /// The digest of the version `kept` was saved with, to compare it with. `None` only when
    /// `kept` is a legacy whole-file digest and `whole` was deferred.
    fn against(&self, kept: &str) -> Option<&str> {
        if kept.starts_with(CONTENT_DIGEST_PREFIX) { Some(self.current()) } else { self.whole.as_deref() }
    }

    fn matches(&self, kept: &str) -> bool {
        self.against(kept) == Some(kept)
    }

    fn matches_with_bytes(&self, kept: &str, bytes: &[u8]) -> bool {
        match self.against(kept) {
            Some(now) => now == kept,
            None => DesignLink::file_digest(bytes) == kept,
        }
    }
}

fn is_cancelled() -> bool {
    solidcraft_doc::progress::cancelled() || solidcraft_kernel::watch::cancelled()
}

fn check_cancelled(cmd: &str) -> Result<()> {
    if is_cancelled() {
        return Err(EngineError::Other(format!("{cmd} cancelled")));
    }
    Ok(())
}

#[derive(Clone, PartialEq, Eq)]
struct LinkedDesignKey {
    file: PathBuf,
    sha256: String,
    configuration: Option<SelectedConfiguration>,
    validation: solidcraft_kernel::Validation,
    structure: bool,
    joints: bool,
}

type LinkedDesignEntry = (LinkedDesignKey, Linked, tree::SourceTree);
const LINKED_DESIGN_CACHE_SIZE: usize = 8;

/// Per-command linked-design read cache stored on [`solidcraft_doc::KeptResults`]: shared between
/// an off-thread `Work::Ahead` run (`Session::ahead`) and its window-thread repeat, then dropped
/// automatically when that command finishes or is cancelled so nested linked-design edits on disk
/// are never masked across commands. It keeps only a design whose bodies follow from its own bytes:
/// one saved without its linked bodies reads those files as it opens, and one of them may be saved
/// again between the two runs, so the window's run evaluates it again.
#[derive(Default)]
struct LinkedDesignCache(Vec<LinkedDesignEntry>);

/// The solid bodies of the design at `file`, in `configuration`, evaluated under `s.validation()`,
/// as an Import feature, with the design's structure when `structure` asks for it
/// ([`session_bodies`]) and the digest of the bytes read, which the link keeps
/// ([`DesignLink::file_sha256`], #9739).
fn linked_bodies_read(
    s: &Session,
    file: &Path,
    configuration: Option<SelectedConfiguration>,
    structure: bool,
    joints: bool,
) -> Result<(Linked, tree::SourceTree, String)> {
    if is_cancelled() {
        return Err(EngineError::Other("cancelled".into()));
    }
    let own = s.path.as_deref();
    let validation = s.validation();
    let kept = s.model.kept();
    let bytes = read_link(file, own, false)?;
    let sha = FileDigests::of(&bytes, false).current().to_string();
    let key = kept.as_ref().map(|_| LinkedDesignKey { file: absolute(file), sha256: sha.clone(), configuration, validation, structure, joints });
    if let (Some(kept), Some(key)) = (kept.as_deref(), key.as_ref())
        && let Some(Some((linked, source))) = kept.with_attached::<LinkedDesignCache, _>(|cache| {
            cache.0.iter().find(|(k, _, _)| k == key).map(|(_, linked, source)| (linked.clone(), source.clone()))
        })
    {
        return Ok((linked, source, sha));
    }
    let (linked, source, _images, _failing, reads_links) =
        design_bodies_reading(&Source::File(file.to_path_buf()), &bytes, configuration, validation, structure, joints, true)?;
    if is_cancelled() {
        return Err(EngineError::Other("cancelled".into()));
    }
    // The key holds the digest of this design's bytes only, not of the linked files a design saved
    // without their bodies read as it opened: those bodies are not kept ([`LinkedDesignCache`]).
    if !reads_links && let (Some(kept), Some(key)) = (kept.as_deref(), key) {
        let _ = kept.with_attached::<LinkedDesignCache, _>(|cache| {
            cache.0.retain(|(k, _, _)| *k != key);
            if cache.0.len() >= LINKED_DESIGN_CACHE_SIZE {
                cache.0.remove(0);
            }
            cache.0.push((key, linked.clone(), source.clone()));
        });
    }
    Ok((linked, source, sha))
}

/// How a command's `structure` and `flexible` say a link keeps its design: `default` for what
/// is left out. A link that keeps no components has no placements for the design's joints.
fn keep_param(p: &Value, default: tree::Keep, cmd: &str) -> Result<tree::Keep> {
    let flag = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(on)) => Ok(Some(*on)),
        Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
    };
    let structure = flag("structure")?.unwrap_or(default.structure());
    match (structure, flag("flexible")?) {
        (false, Some(true)) => Err(bad(cmd, "`flexible` needs the design's components (`structure: true`)")),
        (false, _) => Ok(tree::Keep { structure: false, flexible: None, ..default }),
        (true, flexible) => Ok(tree::Keep { structure: true, flexible, ..default }),
    }
}

/// Linked files' digests as [`file_digests`] or `update_links` last worked them out, by file and
/// whether it is an importer's, with the time, size and byte-hash the file had then, paired with a
/// generation bumped on every save invalidation so an overlapping read cannot repopulate a stale
/// entry. Bounded LRU.
#[derive(Clone)]
struct DigestEntry {
    stamp: (std::time::SystemTime, u64),
    bytes_hash: u64,
    digests: FileDigests,
    /// Cached [`solidcraft_io::read_design_link_paths_bytes`] result (`Some(paths)` only when
    /// parsing succeeded; `None` when not yet parsed or when inspection failed).
    link_paths: Option<Vec<String>>,
}

struct DigestCache {
    generation: u64,
    entries: LruCache<(PathBuf, bool), DigestEntry>,
}

static DIGESTS: std::sync::OnceLock<Mutex<DigestCache>> = std::sync::OnceLock::new();
const DIGESTS_SIZE: usize = 2048;

fn digests_cache() -> &'static Mutex<DigestCache> {
    DIGESTS.get_or_init(|| Mutex::new(DigestCache { generation: 0, entries: LruCache::new(DIGESTS_SIZE) }))
}

enum DigestLookup {
    Hit(FileDigests),
    Miss { generation: u64, stamp: Option<(std::time::SystemTime, u64)> },
}

enum DigestBytesLookup {
    Hit { digests: FileDigests, link_paths: Option<Vec<String>>, generation: u64, stamp: (std::time::SystemTime, u64) },
    Miss { generation: u64, stamp: Option<(std::time::SystemTime, u64)> },
}

fn lookup_cached_sha256(file: &Path, own: Option<&str>, any: bool, need_whole: bool) -> Option<DigestLookup> {
    let mut cache = digests_cache().lock().ok()?;
    let generation = cache.generation;
    let stamp = solidcraft_io::vfs::design_path_stamp(&file.to_string_lossy(), own);
    if let Some(stamp) = stamp
        && let Some(entry) = cache.entries.get(&(file.to_path_buf(), any))
        && entry.stamp == stamp
        && (!need_whole || entry.digests.has_whole())
    {
        return Some(DigestLookup::Hit(entry.digests.clone()));
    }
    Some(DigestLookup::Miss { generation, stamp })
}

fn lookup_cached_for_bytes(
    file: &Path,
    own: Option<&str>,
    any: bool,
    bytes_hash: u64,
    need_whole: bool,
    pre_generation: Option<u64>,
    pre_stamp: Option<(std::time::SystemTime, u64)>,
) -> Option<DigestBytesLookup> {
    let mut cache = digests_cache().lock().ok()?;
    let generation = cache.generation;
    let post_stamp = solidcraft_io::vfs::design_path_stamp(&file.to_string_lossy(), own);
    let publish_stamp = match (pre_generation, pre_stamp, post_stamp) {
        (Some(pre_gen), Some(before), Some(after)) if pre_gen == generation && before == after => Some(before),
        _ => None,
    };
    if let Some(stamp) = publish_stamp
        && let Some(entry) = cache.entries.get(&(file.to_path_buf(), any))
        && entry.stamp == stamp
        && entry.bytes_hash == bytes_hash
        && (!need_whole || entry.digests.has_whole())
    {
        return Some(DigestBytesLookup::Hit { digests: entry.digests.clone(), link_paths: entry.link_paths.clone(), generation, stamp });
    }
    Some(DigestBytesLookup::Miss { generation, stamp: publish_stamp })
}

fn store_cached_entry(file: PathBuf, any: bool, generation: u64, mut entry: DigestEntry) {
    if let Ok(mut cache) = digests_cache().lock()
        && cache.generation == generation
    {
        let key = (file, any);
        if let Some(existing) = cache.entries.peek(&key)
            && existing.stamp == entry.stamp
            && existing.bytes_hash == entry.bytes_hash
        {
            if entry.digests.whole.is_none() {
                entry.digests.whole.clone_from(&existing.digests.whole);
            }
            if entry.link_paths.is_none() {
                entry.link_paths.clone_from(&existing.link_paths);
            }
        }
        cache.entries.insert(key, entry);
    }
}

fn compute_file_sha256(file: &Path, own: Option<&str>, any: bool, need_whole: bool) -> Option<(FileDigests, u64)> {
    #[cfg(test)]
    FILE_HASH_COMPUTED.with(|n| n.set(n.get() + 1));
    let bytes = read_link(file, own, any).ok()?;
    let bytes_hash = digest(bytes.as_slice());
    Some((FileDigests::of_with_whole(&bytes, any, need_whole), bytes_hash))
}

/// The digests of the file at `file` now, `None` when it can't be read. `component.links` asks
/// each time a tab is shown, so a file is read again only when its time or size changed since;
/// the browser build keeps no times and reads it each time.
fn file_digests(file: &Path, own: Option<&str>, any: bool, need_whole: bool) -> Option<FileDigests> {
    let file = absolute(file);
    let (generation, stamp) = match lookup_cached_sha256(&file, own, any, need_whole)? {
        DigestLookup::Hit(known) => return Some(known),
        DigestLookup::Miss { generation, stamp } => (generation, stamp),
    };
    let (digests, bytes_hash) = compute_file_sha256(&file, own, any, need_whole)?;
    if let Some(stamp) = stamp {
        store_cached_entry(file, any, generation, DigestEntry { stamp, bytes_hash, digests: digests.clone(), link_paths: None });
    }
    Some(digests)
}

/// What a link made from the file at `file` now keeps as its digest, `None` when it can't be read.
pub(super) fn file_sha256(file: &Path, own: Option<&str>, any: bool) -> Option<String> {
    file_digests(file, own, any, false).map(|d| d.current().to_string())
}

/// The digest of the file at `file` now in the version `kept` was saved with, to compare with it.
pub(super) fn file_sha256_against(file: &Path, own: Option<&str>, any: bool, kept: &str) -> Option<String> {
    let need_whole = !kept.starts_with(CONTENT_DIGEST_PREFIX);
    file_digests(file, own, any, need_whole).and_then(|d| d.against(kept).map(str::to_string))
}

#[cfg(test)]
static FILE_DIGEST_TEST_LOCK: Mutex<()> = Mutex::new(());

fn clear_file_digests() {
    if let Ok(mut cache) = digests_cache().lock() {
        cache.generation = cache.generation.wrapping_add(1);
        cache.entries.clear();
    }
}

impl<K: Eq + Hash + Clone, V> LruCache<K, V> {
    /// Drop the entries `keep` refuses; the others keep their place in the use order.
    fn retain(&mut self, mut keep: impl FnMut(&K, &V) -> bool) {
        let mut at = self.head;
        while let Some(idx) = at {
            let Some((next, kept)) = self.nodes.get(idx).and_then(Option::as_ref).map(|node| (node.next, keep(&node.key, &node.value))) else {
                break;
            };
            if !kept {
                self.detach(idx);
                if let Some(node) = self.nodes.get_mut(idx).and_then(Option::take) {
                    self.map.remove(&node.key);
                }
                self.free.push(idx);
            }
            at = next;
        }
    }
}

impl DigestCache {
    /// Forget what a save wrote (`written`: each file with its length on disk once written).
    ///
    /// Why the entries kept are still right (#28206). An entry is used only while its file has the
    /// time and length it was stored with ([`lookup_cached_sha256`], [`lookup_cached_for_bytes`]).
    /// Every file whose bytes the save changed is still named by a written path when this runs (the
    /// design and the drawing files, each also where its link led before the save, and the `.bak`),
    /// and every other name of that file (a symbolic or hard link, another spelling or share of the
    /// path) reports the same length. So an entry about such a file, under whatever path it was
    /// stored, either has a written length, and goes here, or has another length than its file has
    /// now, and misses on its next lookup as it would after a clear. The entries under a written
    /// path go too. Files no save wrote keep the time and length check they had before. The
    /// generation still moves on, so a read that overlapped the save publishes nothing.
    fn forget_written(&mut self, written: &[(PathBuf, u64)]) {
        self.generation = self.generation.wrapping_add(1);
        let paths: Vec<PathBuf> = written.iter().map(|(path, _)| absolute(path)).collect();
        self.entries.retain(|(file, _), entry| !(paths.contains(file) || written.iter().any(|&(_, len)| len == entry.stamp.1)));
    }
}

/// [`DigestCache::forget_written`] on the cache; `None` (a written file could not be measured)
/// forgets every entry.
fn forget_written_digests(written: Option<&[(PathBuf, u64)]>) {
    let Some(written) = written else {
        clear_file_digests();
        return;
    };
    if let Ok(mut cache) = digests_cache().lock() {
        cache.forget_written(written);
    }
}

/// Drop the cached file digests a save of SolidCraft's could have made wrong, under any path
/// alias of the files it wrote ([`forget_written_digests`]), and prevent an overlapping
/// [`file_sha256`] read from publishing a stale digest under the same timestamp tick and size.
pub(super) fn forget_file_digests(written: Option<&[(PathBuf, u64)]>) {
    #[cfg(test)]
    let _guard = FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    forget_written_digests(written);
}

/// Only STEP has a source link; other formats accepted by Insert STEP, a packed STEP file
/// (`.stpZ`, `.step.gz`) among them, come in without one.
pub(super) fn is_step_source(path: &str) -> bool {
    Path::new(path).extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("step") || x.eq_ignore_ascii_case("stp"))
}

/// Read either kind of linked source into the same replacement and reference-matching path.
/// `mode`: how a linked STEP import skips repeated placements and names flattened bodies ([`step_import_mode`]).
/// The last value: the design, or one it links, has a failing feature
/// (`allow_failing_features`, [`design_bodies_failing`]); a STEP file has none.
#[allow(clippy::too_many_arguments)]
fn source_bodies(
    file: &Path,
    bytes: &[u8],
    link: &DesignLink,
    mode: StepImportMode,
    validation: solidcraft_kernel::Validation,
    structure: bool,
    joints: bool,
) -> Result<(Linked, tree::SourceTree, LinkedImages, bool)> {
    let Some(names) = &link.step_names else {
        let source = Source::File(file.to_path_buf());
        let config = selected_configuration(link);
        return design_bodies_failing(&source, bytes, config, validation, structure, joints, false);
    };
    #[cfg(test)]
    STEP_READS.with(|n| n.set(n.get() + 1));
    // Only some files read otherwise: the rest share one kept read.
    let first_record_units = mode.first_record_units && solidcraft_geom::step_text::complex_measures(&String::from_utf8_lossy(bytes));
    let mode = StepImportMode { first_record_units, ..mode };
    let read_mode = solidcraft_kernel::StepReadMode { complex_unit_factors: !first_record_units, ..Default::default() };
    let parsed_names = solidcraft_io::StepNames::parse(names).ok_or_else(|| EngineError::Other("invalid linked STEP naming policy".into()))?;
    let shown = file.to_string_lossy();
    let reader = if mode.cadmpeg { solidcraft_io::StepReader::Cadmpeg } else { solidcraft_io::StepReader::SolidCraft };
    let mut feature = solidcraft_io::step_import_feature_selection(bytes, &shown, parsed_names, reader, mode.body_index, read_mode)
        .map_err(|e| EngineError::Other(format!("{shown}: {e}")))?;
    // Assembly body slots and offsets are retained by the Import feature, like body names.
    // Repeated placements must remain skipped rather than being imported a second time, where
    // components below the link's show them; a flattened import has none, and builds them all.
    if let FeatureKind::Import { skip, .. } = &mut feature.kind {
        *skip = if mode.flat_skip { Vec::new() } else { super::file::import::step_skip(&feature.import) };
    }
    if mode.flat_names {
        feature.body_names = solidcraft_io::flat_body_names(&feature.import, &feature.body_names);
    }
    remember_read(file, None, Some(names.as_str()), mode, digest(bytes), &feature, &[], &[], &Default::default(), &[], &[]);
    Ok((
        (feature.name.clone(), feature, Vec::new(), Default::default(), Vec::new(), Vec::new(), Vec::new()),
        tree::SourceTree::default(),
        LinkedImages::default(),
        false,
    ))
}

/// Read a link's source again by what read it: the importer plugin it names (which writes the design
/// the bodies come from), else the built-in reader. The link keeps the version of the plugin that
/// read it last. `bytes` are the source file's own, whose digest decides when it was read last.
/// The last value: the design has a failing feature (`allow_failing_features`), so neither
/// this read nor the file's digest may stand for a later update.
fn linked_bodies(
    s: &mut Session,
    comp: u64,
    file: &Path,
    bytes: &[u8],
    link: &DesignLink,
    structure: bool,
    joints: bool,
) -> Result<(Linked, tree::SourceTree, LinkedImages, bool)> {
    let Some(importer) = &link.importer else {
        let mode = step_import_mode(&s.doc, comp, link);
        return source_bodies(file, bytes, link, mode, s.validation(), structure, joints);
    };
    if let Some(why) = importer_file_refusal(s, file) {
        return Err(EngineError::Other(why));
    }
    let slot = linked_importer(s, importer)?;
    let options = if importer.options.is_null() { json!({}) } else { importer.options.clone() };
    // Another version of the plugin that can't read the file says so beside its own words.
    let other_version = |s: &Session, e: EngineError| {
        let now = crate::plugin::importer_status(s, &slot.plugin_id, &slot.id).installed_version;
        match (&importer.version, now) {
            (Some(was), Some(now)) if *was != now => {
                EngineError::Other(format!("{e} (this link was read with version {was} of the plugin; version {now} is installed)"))
            }
            _ => e,
        }
    };
    let made = crate::plugin::import_design_bytes(s, &slot, &file.to_string_lossy(), &options).map_err(|e| other_version(s, e))?;
    // An importer's file keeps no components (Insert Design refuses `structure` for one).
    let (mut read, source, images, failing) =
        design_bodies_failing(&Source::File(file.to_path_buf()), &made.design, None, s.validation(), false, false, false)?;
    read.1.warnings.extend(made.notes);
    if let Some(kept) = s.doc_mut().links.get_mut(&comp).and_then(|l| l.importer.as_mut()) {
        kept.version = Some(made.version);
    }
    Ok((read, source, images, failing))
}

/// The installed, enabled importer a link names, to read its file again: one of the plugin the
/// record names. A record that names no plugin is not one this build reads, and runs nothing.
fn linked_importer(s: &Session, importer: &solidcraft_doc::LinkImporter) -> Result<crate::plugin::Importer> {
    let Some(plugin) = importer.plugin.as_deref() else {
        return Err(EngineError::Other(format!(
            "this link's record names no importer plugin for `{}`, so nothing can read its file again; break the link and insert the file again; the component keeps its last bodies",
            importer.format
        )));
    };
    let status = crate::plugin::importer_status(s, plugin, &importer.format);
    let needs = importer_needs(importer, &status);
    crate::plugin::importers(s).into_iter().find(|i| i.id == importer.format && i.plugin_id == plugin && needs.is_none()).ok_or_else(|| {
        let what = needs.unwrap_or_else(|| format!("the importer `{}` is not offered by plugin `{plugin}`", importer.format));
        EngineError::Other(format!("{what}; the component keeps its last bodies"))
    })
}

/// The caller named `file` for a link: Update Links may read it again in this session, wherever it is.
pub(super) fn allow_linked_file(s: &mut Session, file: &Path) {
    s.plugin_state.linked_files.insert(link_target(&absolute(file)));
}

/// Read the KiCad board a link names again, when its file changed. Whether the component's
/// bodies were replaced (`true`) or the board is the one the link read (`false`). Nothing
/// changes when the board can't be read.
fn update_kicad_link(
    s: &mut Session,
    comp: u64,
    link: &DesignLink,
    importer: &solidcraft_doc::LinkImporter,
    only_if_unchanged: bool,
) -> std::result::Result<(bool, Vec<String>), String> {
    link_refused(s.path.as_deref(), &link.path).map_err(|e| e.to_string())?;
    let file = resolve(s.path.as_deref(), &link.path);
    // The board the import reads: a `.kicad_pro` stands for its same-stem `.kicad_pcb`. That file,
    // not the one the link names, is judged (its place and every link in its path) and read, once,
    // and the import builds from those bytes.
    let board = solidcraft_io::kicad_board_path(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let shown = board.to_string_lossy().into_owned();
    solidcraft_io::vfs::check_design_path(&shown, s.path.as_deref()).map_err(|e| e.to_string())?;
    if let Some(why) = importer_file_refusal(s, &file).or_else(|| importer_file_refusal(s, &board)) {
        return Err(why);
    }
    let bytes = read_link(&board, s.path.as_deref(), true).map_err(|e| e.to_string())?;
    let read = DesignLink::file_digest(&bytes);
    if link.file_sha256.as_deref() == Some(read.as_str()) || only_if_unchanged {
        return Ok((false, Vec::new()));
    }
    let done = super::file::replace_kicad(s, comp, &shown, bytes, &importer.options).map_err(|e| e.to_string())?;
    if let Some(kept) = s.doc_mut().links.get_mut(&comp) {
        kept.file_sha256 = Some(done.digest);
    }
    Ok((true, done.warnings))
}

/// A linked file may be read by an importer only with consent.
/// Both the link and its resolved target must be inside the design folder or an allowed folder,
/// unless the caller explicitly chose the file in this session. A received design can name
/// arbitrary files, so check before reading the file or running a plugin.
fn importer_file_refusal(s: &Session, file: &Path) -> Option<String> {
    importer_file_refusal_for(s.path.as_deref(), &s.plugin_state.link_folders, &s.plugin_state.linked_files, file)
}

fn importer_file_refusal_for(
    own: Option<&str>,
    link_folders: &[PathBuf],
    linked_files: &std::collections::BTreeSet<PathBuf>,
    file: &Path,
) -> Option<String> {
    let target = link_target(file);
    // The file the read opens, every link in its path followed, must be in a consented place too.
    let real = real_file(file).unwrap_or_else(|| target.clone());
    let consented = |p: &Path| {
        inside_design_folder(own, p) || link_folders.iter().any(|folder| p.starts_with(real_file(folder).unwrap_or_else(|| absolute(folder))))
    };
    let allowed = linked_files.contains(&target) || (consented(&target) && consented(&real));
    (!allowed).then(|| {
        format!(
            "{}: this file is outside the design's folder and its folder is not allowed yet. \
             If you trust this design, use Save As to save a copy in the project folder containing the linked files, \
             then run Update Links in the copy.",
            file.display()
        )
    })
}

/// Where the design a link takes comes from: a file on disk, or a design the caller holds in
/// memory (one open in this session that has no file yet, #16829). A design in memory has no
/// file to read, to refuse or to link to: the link that holds it names no file.
enum Source {
    /// A saved design, by path.
    File(PathBuf),
    /// A design held in memory: its name, and its JSON as the caller holds it.
    Session { name: String, text: String },
}

impl Source {
    /// The name the messages about this design use.
    fn shown(&self) -> String {
        match self {
            Source::File(file) => file.display().to_string(),
            Source::Session { name, .. } => name.clone(),
        }
    }
    /// What the link's Mesh Import feature names: the file's name ([`mesh_file_name`]), or the
    /// name of a design in memory.
    fn mesh_file(&self) -> String {
        match self {
            Source::File(file) => mesh_file_name(file),
            Source::Session { name, .. } => name.clone(),
        }
    }
    /// The file the design is read from and remembered by (`None`: a design in memory, which no
    /// file holds and no read remembers).
    fn file(&self) -> Option<&Path> {
        match self {
            Source::File(file) => Some(file),
            Source::Session { .. } => None,
        }
    }
    /// The bytes of the design: the file's, or the JSON the caller holds, under the design size
    /// limit as a file is.
    fn bytes(&self, own: Option<&str>) -> Result<Vec<u8>> {
        match self {
            Source::File(file) => read_link(file, own, false),
            Source::Session { text, .. } => {
                let bytes = text.as_bytes().to_vec();
                let limit = solidcraft_io::limits::max_design_bytes();
                if bytes.len() > limit {
                    return Err(bad("component.insert_design", format!("the design is larger than the design size limit ({limit} bytes)")));
                }
                Ok(bytes)
            }
        }
    }
}

/// The solid bodies of `bytes`, the design `source` names, as an Import feature, with the design's
/// structure when `structure` asks for it ([`session_bodies`]) and its canvases and decals
/// ([`design_images`]). The model the file keeps is its evaluation when this build saved it for
/// exactly that design, as when it is opened.
fn design_bodies(
    source: &Source,
    bytes: &[u8],
    configuration: Option<SelectedConfiguration>,
    validation: solidcraft_kernel::Validation,
    structure: bool,
    joints: bool,
) -> Result<(Linked, tree::SourceTree, LinkedImages)> {
    design_bodies_reusing(source, bytes, configuration, validation, structure, joints, false)
}

/// The local store's key for the evaluation of `bytes`, the linked design at `file`
/// ([`design_bodies_reusing`]), and the store. The file's whole path is part of the key: a design
/// may read files beside it (a font), so the same bytes elsewhere are another evaluation.
fn linked_evaluation(file: &Path, bytes: &[u8]) -> Option<(solidcraft_io::ImportCache, String)> {
    let cache = super::file::import_cache().filter(|_| solidcraft_geom::env::var_os("NO_MODEL_CACHE").is_none())?;
    let shown = file.display().to_string();
    let key = solidcraft_io::ImportCache::key(bytes, &shown, &json!({"linked_design": absolute(file).to_string_lossy()}));
    Some((cache, key))
}

fn parse_design_bytes(source: &Source, bytes: &[u8]) -> Result<(Document, Option<solidcraft_doc::SavedModel>)> {
    let shown = source.shown();
    let fail = |e: solidcraft_io::IoError| EngineError::Other(format!("{shown}: {e}"));
    if solidcraft_io::is_design_container(bytes) {
        solidcraft_io::read_design_with_model(bytes).map_err(fail)
    } else {
        Ok((solidcraft_io::read_design(bytes).map_err(fail)?, None))
    }
}

/// First saved feature error in `saved` when `saved` is a current model cache matching `doc`,
/// `validation`, and the active tolerance-heal preference (#27285). Returns `None` if any check
/// disagrees or if the first errored feature did not save its exact error string (for example a
/// kernel panic or repair refusal), so the caller falls back to full evaluation.
fn saved_errored_feature(doc: &Document, saved: &solidcraft_doc::SavedModel, validation: solidcraft_kernel::Validation) -> Option<String> {
    if doc.features.iter().any(|f| matches!(f.kind, FeatureKind::FrameMember { .. } | FeatureKind::FrameCope { .. }))
        && saved.records.get("round_member_records").and_then(Value::as_u64) != Some(1)
    {
        return None;
    }
    let saved_validation = saved.records.get("validation").and_then(Value::as_str).and_then(solidcraft_kernel::Validation::parse)?;
    if saved_validation != validation {
        return None;
    }
    let saved_heal = saved.records.get("tolerance_heal").and_then(Value::as_bool).unwrap_or(true);
    if saved_heal != solidcraft_kernel::heals_tolerance_defects() {
        return None;
    }
    if saved.records.get("states").and_then(Value::as_array).is_none() || saved.records.get("named_faces").and_then(Value::as_array).is_none() {
        return None;
    }
    let features = saved.records.get("features").and_then(Value::as_array)?;
    if features.len() != doc.features.len() {
        return None;
    }
    let marker = doc.marker.unwrap_or(usize::MAX);
    // Features whose cached fingerprint depends on compile-time Cargo flags (`mesh-convert`)
    // decline the fast path so a cache written without the feature falls back to full adoption.
    if doc.features.iter().enumerate().any(|(i, f)| !f.suppressed && i < marker && matches!(f.kind, FeatureKind::MeshConvert { .. })) {
        return None;
    }
    let mut first_error: Option<String> = None;
    for (i, (f, r)) in doc.features.iter().zip(features).enumerate() {
        if r.get("id").and_then(Value::as_u64) != Some(f.id) {
            return None;
        }
        let skipped = r.get("skipped").and_then(Value::as_bool)?;
        let expected_skipped = f.suppressed || i >= marker;
        if skipped != expected_skipped {
            return None;
        }
        let errored = match r.get("errored") {
            None => false,
            Some(v) => v.as_bool()?,
        };
        if !errored {
            if r.get("error").is_some() {
                return None;
            }
            continue;
        }
        if skipped {
            return None;
        }
        if first_error.is_none() {
            let error = r.get("error").and_then(Value::as_str).filter(|s| !s.is_empty())?;
            first_error = Some(error.to_owned());
        }
    }
    first_error
}

/// The design in `bytes` as the model cache another build saved for it has it, nothing evaluated
/// ([`solidcraft_doc::Model::adopt_for_link_recovery`]). `None` when the file keeps no such model, one saved
/// while its checks ran, one this build cannot take, or one with a failing feature of its own.
fn saved_by_another_build(bytes: &[u8], validation: solidcraft_kernel::Validation) -> Option<Session> {
    let (mut doc, stale) = solidcraft_io::read_design_with_stale_model(bytes)?;
    doc.runs_on = solidcraft_doc::kernel_stamp::RunsOn::as_here();
    if stale.is_unchecked() {
        return None;
    }
    let mut part = Session::from_other_build_cache(doc, &stale, validation, solidcraft_doc::Model::adopt_for_link_recovery).ok()?;
    settle_pending_import_checks(&mut part);
    part.model.results.iter().all(|r| r.error.is_none()).then_some(part)
}

/// `doc`, the design `source` holds, evaluated for the design that links it, on that one's kernel.
fn evaluate_parsed_design(
    source: &Source,
    bytes: &[u8],
    doc: Document,
    saved: Option<solidcraft_doc::SavedModel>,
    configuration: Option<SelectedConfiguration>,
    validation: solidcraft_kernel::Validation,
    structure: bool,
    joints: bool,
    reuse: bool,
    failed_key: Option<FailedDesignKey>,
) -> Result<(Linked, tree::SourceTree, LinkedImages, bool)> {
    let shown = source.shown();
    if let Some(selected) = configuration
        && let Some(row) = selected.row
        && doc.configs.row_identity(row) != selected.identity
    {
        let why = configuration_mismatch(&doc, row);
        return Err(EngineError::Other(format!("{shown}: configuration `{row}` {why}; select a configuration again")));
    }
    let has_own_links = !doc.links.is_empty();
    let has_left_out_links = doc.links.iter().any(|(c, l)| left_out(&doc, *c, l));
    let allow_failing = allow_failing_features();
    // Fast-fail before adopting states or evaluating features when this build's current saved
    // model cache already records a non-suppressed feature failure for the exact same settings
    // (only for leaf designs with no links of their own, so fixing a nested link takes effect).
    if !allow_failing
        && configuration.is_none()
        && !has_own_links
        && solidcraft_geom::env::var_os("NO_MODEL_CACHE").is_none()
        && let Some(saved_ref) = saved.as_ref()
        && let Some(err) = saved_errored_feature(&doc, saved_ref, validation)
    {
        #[cfg(test)]
        FAST_FAILED.with(|n| n.set(n.get() + 1));
        let reason = FailedDesignReason::FeatureFailed(err);
        if let Some(key) = failed_key
            && !has_own_links
            && !is_cancelled()
        {
            remember_failed_design_read(key, reason.clone());
        }
        return Err(reason.to_error(&shown));
    }
    #[cfg(test)]
    EVALUATED.with(|n| n.set(n.get() + 1));
    // The evaluation cache serializes the repaired document, so retain the notes from
    // the source bytes before adopting its cached document.
    let mut load_warnings: Vec<String> = doc.load_warnings.iter().map(|note| format!("{}: {note}", doc.name)).collect();
    let file = source.file();
    let store = if reuse && saved.is_none() && configuration.is_none() && doc.links.is_empty() {
        file.and_then(|f| linked_evaluation(f, bytes))
    } else {
        None
    };
    let kept = store.as_ref().and_then(|(cache, key)| cache.read(key));
    let fresh = kept.is_none();
    #[cfg(test)]
    REUSED.with(|n| n.set(n.get() + usize::from(!fresh)));
    let (mut doc, saved) = match kept {
        Some((doc, model, _)) => (doc, Some(model)),
        None => (doc, saved),
    };
    doc.runs_on = solidcraft_doc::kernel_stamp::RunsOn::as_here();
    // A design in memory has no file: its own links stay as they are, as they do in the session
    // that holds it.
    let path = file.map(|f| f.display().to_string());
    let (outside, nested_changed_before, settle_unchanged) = READING.with(|reading| {
        let r = reading.borrow();
        (r.outside, r.nested_changed, r.only_if_unchanged)
    });
    let design_name = doc.name.clone();
    let (mut part, nested_repairs) = if configuration.is_none() {
        Session::opened_at_validating_with_repairs_final_only(doc, saved.as_ref(), path.as_deref(), validation)
    } else {
        Session::opened_at_validating_with_repairs_no_provenance(doc, saved.as_ref(), path.as_deref(), validation)
    };
    load_warnings.extend(nested_repairs.into_iter().map(|note| format!("{design_name}: {note}")));
    if READING.with(|reading| reading.borrow().outside) != outside {
        // Part of the design would pass for the whole of it.
        return Err(EngineError::Other(format!(
            "{shown}: it was saved without the bodies of its own linked designs, and some of those are in another folder, which is not read unasked; Update Links reads them"
        )));
    }
    if settle_unchanged && READING.with(|reading| reading.borrow().nested_changed) != nested_changed_before {
        return Err(EngineError::Other(SETTLE_NESTED_CHANGED.into()));
    }
    // The pieces a join of an older design split a body into, named as that design has them.
    let mut to_check = Vec::new();
    if part.doc.has_names_to_settle() {
        let stale = solidcraft_io::read_design_with_stale_model(bytes).map(|(_, model)| model);
        to_check = super::piece_names::settle(&mut part, stale.as_ref());
        // A body kept as one is linked as the design had it: there is nothing to check here.
        to_check.retain(|note| !note.contains(super::KEPT_AS_ONE));
    }
    to_check.extend(super::kept_body::settle_linked(&mut part, bytes));
    // Nothing here compares the part with the model an older build saved in its file.
    to_check.extend(super::open_saved_model::picks_to_check(&part, None));
    // What to check is said at each read, so an evaluation that says it is not kept.
    if fresh
        && to_check.is_empty()
        && let Some((cache, key)) = store
        && part.model.results.iter().all(|r| r.error.is_none())
        && let Some((model, pending)) = super::file::saved_geometry_now(&part, &part.doc)
    {
        super::file::write_import_cache(&cache, key, &part.doc, model, pending, &json!({}));
    }
    load_warnings.extend(to_check.into_iter().map(|note| format!("{design_name}: {note}")));
    let as_designed = configuration.is_none();
    if let Some(selected) = configuration {
        if let Some(row) = selected.row {
            // Use the same rule, rebuild and style validation as an interactive activation.
            // Its scratch evaluation cannot use the saved geometry of another row.
            part.execute("config.activate", &json!({"row": row})).map_err(|e| EngineError::Other(format!("{shown}: {e}")))?;
        }
        if let Some(values) = selected.parameters {
            // The link's values on top of the row, within the limits the part declares.
            let mut next: Document = (*part.doc).clone();
            next.set_parameters_within_limits(values.pairs()).map_err(|e| EngineError::Other(format!("{shown}: {e}")))?;
            *part.doc_mut() = next;
            part.refresh();
            // A driven dimension reads what the sketch measures as stored: store it as these
            // values solve it, for the quantities and part numbers taken from this copy.
            part.model.adopt_solved_sketches_shared(&mut part.doc);
            if !allow_failing
                && let Some(failed) = part.model.results.iter().find(|r| r.error.is_some())
                && let Some(e) = failed.error.clone()
            {
                let reason = FailedDesignReason::LinkParametersFailed(e);
                if let Some(key) = failed_key
                    && !has_own_links
                    && !is_cancelled()
                    && !failed.internal
                {
                    remember_failed_design_read(key, reason.clone());
                }
                return Err(reason.to_error(&shown));
            }
        }
    }
    settle_pending_import_checks(&mut part);
    if !allow_failing
        && let Some(failed) = part.model.results.iter().find(|r| r.error.is_some())
        && let Some(e) = failed.error.clone()
    {
        // A design another build saved without a failure, whose rebuild here fails a feature:
        // linked as that build saved it, as a link inside a saved assembly already has it, and
        // the failure is said.
        let as_saved = if as_designed && !has_own_links && !is_cancelled() { saved_by_another_build(bytes, validation) } else { None };
        match as_saved {
            Some(saved_part) => {
                load_warnings.push(format!(
                    "{design_name}: a feature fails when this version of SolidCraft rebuilds the design ({e}); its bodies are linked as the version that saved it built them"
                ));
                part = saved_part;
            }
            None => {
                let reason = FailedDesignReason::FeatureFailed(e);
                if let Some(key) = failed_key
                    && !has_own_links
                    && !is_cancelled()
                    && !failed.internal
                {
                    remember_failed_design_read(key, reason.clone());
                }
                return Err(reason.to_error(&shown));
            }
        }
    }
    record_failing_feature_warnings(&part, &shown, &mut load_warnings);
    record_left_out_welds(&part, &shown, &mut load_warnings);
    // A failing feature of its own, or of a design it links and reads as it opens (saved without
    // that design's bodies): the notes of those reads come up with the design's own. Without
    // `allow_failing_features` a design with either is refused, so a default read skips the notes.
    let has_failing_features = allow_failing && notes_failing_feature(&load_warnings);
    // These bodies were refused during this evaluation, not merely mentioned in historical
    // reader warnings. Keep their reasons with recurring source notes even for an unchanged
    // file: packaging only the surviving bodies cannot carry the missing ones' import issues.
    let lost = super::file::lost_imported_bodies(&part, part.doc.features.iter().map(|f| f.id));
    load_warnings.extend(lost.iter().cloned());
    // With every body refused, the link itself fails: its error names the refusals, since no
    // warnings travel with an error.
    let ((name, feature, faces, metadata, properties, meshes, _), source_tree) = session_bodies(&part, &shown, structure, joints)
        .map_err(|e| if lost.is_empty() { e } else { EngineError::Other(format!("{e}; refused: {}", lost.join("; "))) })?;
    let images = design_images(&part, &shown);
    // A design saved without its own linked bodies reads nested files on open, so its bodies do
    // not depend on `bytes` alone and must not short-circuit future `update_links` via `READS`.
    if let Some(file) = source.file()
        && !has_left_out_links
        && !has_failing_features
    {
        remember_read(
            file,
            configuration,
            None,
            StepImportMode::default(),
            digest(bytes),
            &feature,
            &faces,
            &properties,
            &metadata,
            &meshes,
            &load_warnings,
        );
        remember_images(file, configuration, None, StepImportMode::default(), digest(bytes), &images);
    }
    Ok(((name, feature, faces, metadata, properties, meshes, load_warnings), source_tree, images, has_failing_features))
}

/// What a design read with `allow_failing_features` says of each feature that fails.
const FAILING_FEATURE_NOTE: &str = "linked with failing feature";

fn record_failing_feature_warnings(part: &Session, shown: &str, warnings: &mut Vec<String>) {
    for r in &part.model.results {
        if let Some(err) = r.error.as_deref() {
            warnings.push(format!("{shown}: {FAILING_FEATURE_NOTE} `{}` ({err})", r.name));
        }
    }
}

/// A link does not bring the design's welds yet (#36843): say so, or their beads are missing
/// without a word. A weld converted to a body comes in as that body.
fn record_left_out_welds(part: &Session, shown: &str, warnings: &mut Vec<String>) {
    let converted = part.converted_welds();
    let left_out: Vec<String> = part.doc.welds.iter().filter(|w| !w.suppressed && !converted.contains(&w.id)).map(|w| w.name()).collect();
    if !left_out.is_empty() {
        warnings.push(format!(
            "{shown}: a linked design doesn't bring its welds yet: {} left out (weld.to_bodies in that design makes their beads bodies, which do come in)",
            left_out.join(", ")
        ));
    }
}

/// Whether the notes of a read say that a feature fails in the design or in a design it links
/// ([`record_failing_feature_warnings`]).
fn notes_failing_feature(notes: &[String]) -> bool {
    notes.iter().any(|note| note.contains(FAILING_FEATURE_NOTE))
}

/// [`design_bodies`], with `reuse` taking the design's evaluation from the local store of reused
/// imports when it holds one for these bytes, and keeping it there otherwise
/// (`solidcraft_io::ImportCache`, with its trust rules: only this build's evaluation of exactly
/// this design is adopted). A design saved without linked bodies reads every link as it opens,
/// and a plain JSON part keeps no model of its own, so each open would evaluate each part's whole
/// timeline again. Only a design whose model depends on its bytes alone is kept: one with links
/// of its own, read in a chosen configuration, or held in memory, is evaluated each time.
fn design_bodies_reusing(
    source: &Source,
    bytes: &[u8],
    configuration: Option<SelectedConfiguration>,
    validation: solidcraft_kernel::Validation,
    structure: bool,
    joints: bool,
    reuse: bool,
) -> Result<(Linked, tree::SourceTree, LinkedImages)> {
    design_bodies_failing(source, bytes, configuration, validation, structure, joints, reuse).map(|(read, tree, images, _)| (read, tree, images))
}

/// [`design_bodies_reusing`], and whether a feature fails in the design or in a design it links
/// and reads as it opens: only `allow_failing_features` lets such a design through, and what it
/// read is not remembered.
fn design_bodies_failing(
    source: &Source,
    bytes: &[u8],
    configuration: Option<SelectedConfiguration>,
    validation: solidcraft_kernel::Validation,
    structure: bool,
    joints: bool,
    reuse: bool,
) -> Result<(Linked, tree::SourceTree, LinkedImages, bool)> {
    design_bodies_reading(source, bytes, configuration, validation, structure, joints, reuse)
        .map(|(read, tree, images, failing, _)| (read, tree, images, failing))
}

/// [`design_bodies_failing`], and whether the design was saved without the bodies of some of its
/// own links ([`left_out`]): it read those linked files as it opened, so its bodies do not follow
/// from `bytes` alone.
fn design_bodies_reading(
    source: &Source,
    bytes: &[u8],
    configuration: Option<SelectedConfiguration>,
    validation: solidcraft_kernel::Validation,
    structure: bool,
    joints: bool,
    reuse: bool,
) -> Result<(Linked, tree::SourceTree, LinkedImages, bool, bool)> {
    let allow_failing = allow_failing_features();
    let failed_key = (!allow_failing).then(|| failed_design_key(source, bytes, configuration, validation)).flatten();
    if let Some(key) = failed_key.as_ref()
        && !is_cancelled()
        && let Some(reason) = lookup_failed_design_read(key)
    {
        #[cfg(test)]
        FAILED_CACHE_HITS.with(|n| n.set(n.get() + 1));
        return Err(reason.to_error(&source.shown()));
    }
    let (doc, saved) = match parse_design_bytes(source, bytes) {
        Ok(parsed) => parsed,
        Err(e) => {
            #[cfg(test)]
            EVALUATED.with(|n| n.set(n.get() + 1));
            return Err(e);
        }
    };
    let reads_links = doc.links.iter().any(|(c, l)| left_out(&doc, *c, l));
    evaluate_parsed_design(source, bytes, doc, saved, configuration, validation, structure, joints, reuse, failed_key)
        .map(|(linked, tree, images, failing)| (linked, tree, images, failing, reads_links))
}

/// The canvases and decals of `part`, the design saved as `shown`, each where the design shows
/// it, on a fixed plane in the design's own coordinates: the frame its linked bodies come in, so
/// added to the linked component they sit on the bodies as in the design and move with each
/// placement. One attached to a face says which, so that it is attached to the linked body's face
/// once that is there ([`attach_design_images`]). One that follows sketch points comes in where
/// they put it now and no longer follows them; one those points stretch keeps its image's own
/// shape, and is named in the warnings. Hidden ones come in hidden.
fn design_images(part: &Session, shown: &str) -> LinkedImages {
    use cad_values::{Plane, Vec2};
    let (vals, _) = part.doc.param_values();
    let state = part.model.state();
    let LinkedImages { mut images, mut unplaced, mut warnings } = LinkedImages::default();
    for c in &part.doc.canvases {
        let mut image = c.clone();
        image.anchor = None;
        image.component = 0;
        match c.anchor.as_ref().and_then(|a| part.doc.canvas_anchor_corners(c, a, &state).ok()) {
            Some(k) => {
                // The frame unmirrored: a mirrored image's bottom-left corner is its bottom-right.
                let (bl, br, tl) = if c.flip { (k[1], k[0], k[2]) } else { (k[0], k[1], k[3]) };
                let [w, h] = c.shown_pixels();
                let aspect = if w == 0 { 1.0 } else { f64::from(h) / f64::from(w) };
                let at = |p: cad_values::Vec3| [p.x, p.y, p.z];
                let (Some(plane), Some((width, stretched))) =
                    (Plane::new(bl, br - bl, tl - bl), solidcraft_kernel::affine::fit_aspect(at(bl), at(br), at(tl), aspect))
                else {
                    warnings.push(format!("{shown}: image `{}` has no area where its sketch puts it: left out", c.name));
                    continue;
                };
                image.plane = solidcraft_doc::PlaneRef::Custom { plane };
                image.width = width;
                image.angle = 0.0;
                // the fitted width at the image's own aspect: no stretch of its own
                image.height = None;
                let height = image.height();
                image.center = Vec2::new(image.width / 2.0, height / 2.0);
                if stretched {
                    warnings.push(format!("{shown}: image `{}` is stretched by its sketch there; it comes in with its image's own shape", c.name));
                }
            }
            None => match part.doc.canvas_plane(&vals, c, &state) {
                Ok(plane) => image.plane = solidcraft_doc::PlaneRef::Custom { plane },
                Err(e) => {
                    warnings.push(format!("{shown}: image `{}`: {e}: left out", c.name));
                    unplaced.push(c.id);
                    continue;
                }
            },
        }
        images.push(LinkedImage { canvas: image, face: part.doc.linked_canvas_face(&vals, c, &state) });
    }
    LinkedImages { images, unplaced, warnings }
}

/// The name to read the STEP text of a design's bodies under: `shown`, unless its extension names a
/// format with its own reader (FreeCAD, Rhino, IGES). The text is STEP whatever the design came
/// from: a design an importer plugin wrote from `part.FCStd` is linked as `part.FCStd`, and routing
/// that STEP by the name sent it to the FreeCAD reader, which refused it.
#[cfg(test)]
fn step_label(shown: &str) -> String {
    if solidcraft_io::is_native_cad_path(shown) || solidcraft_io::is_iges_path(shown) {
        Path::new(shown).with_extension("step").to_string_lossy().into_owned()
    } else {
        shown.to_string()
    }
}

fn settle_pending_import_checks(part: &mut Session) {
    let pending: Vec<_> = part.model.results.iter().filter_map(|r| r.import_report.clone().filter(|rep| rep.checking())).collect();
    for report in pending {
        let _ = report.settled();
    }
    part.settle_import_checks();
}

/// What a body kept as records says is wrong with it: what its own import said of it (a repair the
/// import made aside) and, when that is not already that it needs repair, SMLib's refusal of it, or
/// with `checked` the check it fails. So a flaw is never hidden behind records taken as they are.
pub(super) fn record_issues(
    model: &solidcraft_doc::Model,
    name: &str,
    body: &solidcraft_kernel::Body,
    checked: bool,
) -> Vec<solidcraft_kernel::ImportIssue> {
    let mut issues: Vec<solidcraft_kernel::ImportIssue> = solidcraft_doc::import_defects::kernel_body_import_issues(model, body)
        .into_iter()
        .filter(|issue| issue.kind != solidcraft_kernel::IssueKind::Repaired)
        .cloned()
        .collect();
    if !issues.iter().any(|issue| issue.kind == solidcraft_kernel::IssueKind::NeedsRepair) {
        let kind_word = if body.is_surface() { "surface" } else { "solid" };
        if let Some(refusal) = body.smlib_refusal() {
            let at = refusal.face.map(|f| format!(" (face {})", f + 1)).unwrap_or_default();
            issues.push(solidcraft_kernel::ImportIssue {
                kind: solidcraft_kernel::IssueKind::NeedsRepair,
                item: None,
                part: name.to_string(),
                paths: Vec::new(),
                faces: usize::from(refusal.face.is_some()),
                times: 1,
                detail: format!("{kind_word} '{name}': needs repair before it can be modelled: {}{at}", refusal.why),
            });
        } else if checked
            && !body.is_mesh()
            && let Ok(solidcraft_kernel::Checked::Failed(check)) = solidcraft_kernel::failing_check(body)
        {
            issues.push(solidcraft_kernel::ImportIssue {
                kind: solidcraft_kernel::IssueKind::NeedsRepair,
                item: None,
                part: name.to_string(),
                paths: Vec::new(),
                faces: 0,
                times: 1,
                detail: format!("{kind_word} '{name}': needs repair before it can be modelled: SMLib's check fails it: {check}"),
            });
        }
    }
    issues
}

/// The solid bodies of `part`, the design saved as `shown`, as an Import feature.
///
/// With `structure`, a design that places components also gives its structure
/// ([`tree::SourceTree`]): the feature then holds the bodies of each component's first placement
/// only, where the design has them, and the link shows the component's other placements itself
/// ([`tree::sync`]). Without it, or for a design without components, the structure is empty and
/// the feature holds every body the design shows, each placement of a component a body of its own.
///
/// With `joints` too, the structure has the design's joints, for a link one of whose
/// occurrences is flexible ([`tree::SourceTree::with_joints`]): they cost a solve of the design,
/// which a link that is rigid throughout has no use for.
fn session_bodies(part: &Session, shown: &str, structure: bool, joints: bool) -> Result<(Linked, tree::SourceTree)> {
    let name = part.doc.name.clone();
    if !allow_failing_features()
        && let Some(e) = part.model.results.iter().find_map(|r| r.error.clone())
    {
        return Err(EngineError::Other(format!("{shown}: the design has a feature that fails ({e}); fix it before linking it")));
    }
    // Use the same first surviving placement for the tree, body names and inverse
    // transform. A configuration can suppress the original and keep a translated copy.
    let doc = part.doc.active_assembly();
    let mut source = match (structure, joints) {
        (false, _) => tree::SourceTree::default(),
        (true, false) => tree::SourceTree::of(&doc),
        (true, true) => tree::SourceTree::of(&doc).with_joints(&doc, &part.model.state()),
    };
    // A subassembly's bodies are taken where the design has them, each in its component's own
    // frame: a flexible subassembly inside that design is as its own design was saved, not in the
    // pose it stands in there, which the frames below do not know.
    let world = if source.is_empty() {
        part.world_state()?
    } else {
        std::sync::Arc::new(solidcraft_doc::world_state_as_designed(&doc, &part.model.state())?)
    };
    // Each body the design shows, by the name it is shown under: its component, and whether this
    // is that component's first placement (where a body keeps its own name). A link that keeps the
    // components takes those bodies only, and finds each one's component frame below.
    let mut owners: std::collections::HashMap<String, (u64, bool)> = std::collections::HashMap::new();
    if !source.is_empty() {
        let mut first: std::collections::BTreeMap<u64, Vec<u64>> = std::collections::BTreeMap::new();
        for (shown_as, _, component, path, _) in doc.body_frames_with_source(&part.model.state()) {
            let primary = *first.entry(component).or_insert_with(|| doc.first_path(component)) == path;
            owners.insert(shown_as, (component, primary));
        }
    }
    let linked = |b: &solidcraft_doc::ModelBody| source.is_empty() || owners.get(&b.name).is_some_and(|(_, primary)| *primary);
    if !world.bodies.iter().any(|b| !b.body.is_mesh() && linked(b)) {
        return Err(EngineError::Other(format!("{shown}: the design has no solid bodies to link")));
    }
    let painted = part.doc.painted_for_link(&world);
    // Package each evaluated solid body's exact B-rep record directly into native import records
    // instead of round-tripping through STEP export + re-import and tessellating every face in
    // `carried_face_names` (#21375). Multi-lump bodies split into one record per lump using exact
    // lump history so face names, per-face paint and thread-split warnings match STEP.
    let mut record_bodies: Vec<(String, solidcraft_kernel::Body)> = Vec::new();
    let mut faces: Vec<Vec<String>> = Vec::new();
    let mut sources: Vec<&solidcraft_doc::ModelBody> = Vec::new();
    for (body, painted_b) in world.bodies.iter().zip(&painted.bodies) {
        if body.body.is_mesh() || !linked(body) {
            continue;
        }
        let source_faces = solidcraft_doc::naming::face_names(body);
        let multi_lump = painted_b.body.material_region_count() >= 2;
        let lumps = if multi_lump { painted_b.body.lumps().map_err(|e| EngineError::Other(format!("{shown}: {e}")))? } else { Vec::new() };
        if lumps.len() <= 1 {
            record_bodies.push((body.name.clone(), painted_b.body.clone()));
            faces.push(source_faces.as_ref().clone());
            sources.push(body);
            continue;
        }
        let body_color = painted_b.body.color();
        let body_paint = painted_b.body.paint();
        for lump in lumps {
            let origin_faces: Vec<Option<usize>> = match lump.history() {
                Some(history) if history.faces.len() == lump.face_count() => history
                    .faces
                    .iter()
                    .map(|prov| match prov.origins.as_slice() {
                        [solidcraft_kernel::history::FaceOrigin::Face { operand: 0, face }] => Some(*face),
                        _ => None,
                    })
                    .collect(),
                _ => vec![None; lump.face_count()],
            };
            let carried: Vec<String> = origin_faces.iter().map(|orig| orig.and_then(|i| source_faces.get(i)).cloned().unwrap_or_default()).collect();
            let lump_paint = body_paint.map(|paint| {
                let by_orig: std::collections::HashMap<usize, &solidcraft_kernel::FacePaint> = paint.faces.iter().map(|fp| (fp.face, fp)).collect();
                let remapped = origin_faces
                    .iter()
                    .enumerate()
                    .filter_map(|(i, orig)| {
                        let orig = (*orig)?;
                        let fp = by_orig.get(&orig)?;
                        Some(solidcraft_kernel::FacePaint { face: i, color: fp.color, opacity: fp.opacity, name: fp.name.clone() })
                    })
                    .collect();
                solidcraft_kernel::Paint { opacity: paint.opacity, faces: remapped, name: paint.name.clone(), layer: paint.layer.clone() }
            });
            record_bodies.push((body.name.clone(), lump.with_color(body_color).with_paint(lump_paint)));
            faces.push(carried);
            sources.push(body);
        }
    }
    let has_repair = part.doc.features.iter().any(|f| !f.suppressed && matches!(f.kind, FeatureKind::Repair { .. }));
    let inputs: Vec<solidcraft_kernel::NativeRecordBody<'_>> = record_bodies
        .iter()
        .map(|(body_name, body)| {
            let issues = record_issues(&part.model, body_name, body, has_repair);
            solidcraft_kernel::NativeRecordBody { name: body_name.clone(), body, issues }
        })
        .collect();
    let mut feature = solidcraft_io::native_records_import_feature(&name, &inputs, shown).map_err(|e| EngineError::Other(format!("{shown}: {e}")))?;
    // The import names a placeholder body (`Body1`) after the design, its product. That fits the
    // design's own bodies only: a body of a component placed in it keeps the name the design
    // shows it under, as its other placements do (#29450).
    for (body_name, source) in feature.body_names.iter_mut().zip(&sources) {
        if part.doc.model_body_component(source) != 0 {
            body_name.clone_from(&source.name);
        }
    }
    // Placed bodies already carry indexed triangles in world coordinates. Their display meshes
    // duplicate shared vertices and have generated normals even when the source has none.
    let (mesh_sources, meshes): (Vec<_>, Vec<_>) = world
        .bodies
        .iter()
        .filter_map(|body| {
            let (positions, triangles) = body.body.triangle_mesh()?;
            if !linked(body) {
                return None;
            }
            let mesh = MeshData {
                name: body.name.clone(),
                positions: positions.iter().flat_map(|point| [point.x, point.y, point.z]).collect(),
                triangles: triangles.iter().flatten().copied().collect(),
                color: part.doc.body_color(body),
                corner_normals: body
                    .body
                    .triangle_corner_normals()
                    .unwrap_or_default()
                    .iter()
                    .flatten()
                    .flat_map(|normal| [normal.x, normal.y, normal.z])
                    .collect(),
                // The placed body's diagonals name the same vertices as its triangles, so the
                // link keeps them and the copy draws the same edges (#26924).
                fan_diagonals: body.body.fan_diagonals().unwrap_or_default().iter().flat_map(|d| d.iter().copied()).collect(),
            };
            Some((body, mesh))
        })
        .unzip();
    // Each kept solid and mesh body's component and the frame that takes it from where the design
    // shows it into that component's own frame, in the order its feature builds it (#25326).
    if !source.is_empty() {
        let mut frames: std::collections::BTreeMap<u64, solidcraft_doc::Mat> = std::collections::BTreeMap::new();
        let mut body_owner = |body: &solidcraft_doc::ModelBody| -> Result<(u64, solidcraft_doc::Mat)> {
            let component = owners.get(&body.name).map_or(0, |(component, _)| *component);
            let frame = match frames.get(&component) {
                Some(frame) => *frame,
                None => {
                    let placed = if component == 0 { solidcraft_doc::IDENTITY } else { doc.component_transform(component) };
                    let frame = solidcraft_doc::mat_inverse(&placed)
                        .ok_or_else(|| EngineError::Other(format!("{shown}: the placement of linked body {} can't be inverted", body.name)))?;
                    frames.insert(component, frame);
                    frame
                }
            };
            Ok((component, frame))
        };
        for body in &sources {
            source.bodies.push(body_owner(body)?);
        }
        for body in &mesh_sources {
            source.mesh_bodies.push(body_owner(body)?);
        }
    }
    // A link that keeps the components shows each placement as the design does (#29358): its
    // hidden placements, and each body's placements where the design shows it hidden.
    let mut shown_hidden = None;
    let mut source_paths: std::collections::HashMap<u64, Vec<Vec<u64>>> = std::collections::HashMap::new();
    if !source.is_empty() {
        let placed: std::collections::HashSet<u64> = source.occurrences.iter().map(|o| o.id).collect();
        source.hidden =
            part.visibility.hidden_occurrences.iter().filter(|path| !path.is_empty() && path.iter().all(|o| placed.contains(o))).cloned().collect();
        for (component, path, _) in part.doc.placements() {
            source_paths.entry(component).or_default().push(path);
        }
        shown_hidden = Some(part.design_hidden());
    }
    let mut properties: Vec<SourceProperties> = sources
        .iter()
        .zip(&faces)
        .map(|(source, carried)| {
            let key = source.definition_name();
            let material = part.doc.body_material(key);
            let definition = if solidcraft_doc::material_density(&material).is_none() { part.doc.user_material(&material).cloned() } else { None };
            let contact = part.doc.material_contact(&material);
            let appearance = part
                .doc
                .appearances
                .bodies
                .get(key)
                .cloned()
                .or_else(|| part.doc.appearances.components.get(&part.doc.model_body_component(source)).cloned());
            let names = solidcraft_doc::naming::face_names(source);
            let authored: std::collections::BTreeMap<_, _> = part
                .doc
                .authored_face_colors(source)
                .into_iter()
                .filter_map(|(index, look)| names.get(index).map(|name| (name.clone(), look)))
                .collect();
            let faces = carried.iter().enumerate().filter_map(|(index, name)| authored.get(name).map(|look| (index, look.clone()))).collect();
            let hidden = !part.body_visible(&source.name);
            let hidden_at = match &shown_hidden {
                Some(shown_hidden) => {
                    let component = owners.get(&source.name).map_or(0, |(component, _)| *component);
                    source_paths.get(&component).into_iter().flatten().filter(|path| shown_hidden.hides(path, key)).cloned().collect()
                }
                None => Vec::new(),
            };
            let folder = part.doc.model_body_group_path(source);
            let massless = !part.doc.adds_mass(key);
            let mass = part.doc.body_mass(key);
            SourceProperties { material, definition, contact, appearance, faces, threads: Vec::new(), hidden, hidden_at, folder, massless, mass }
        })
        .collect();
    let mut counts = std::collections::HashMap::new();
    for source in &sources {
        counts.entry(source.name.as_str()).and_modify(|n: &mut usize| *n = n.saturating_add(1)).or_insert(1);
    }
    let mut threads: std::collections::HashMap<&str, Vec<solidcraft_doc::ThreadInfo>> = std::collections::HashMap::new();
    for thread in &world.threads {
        threads.entry(&thread.body).or_default().push(thread.clone());
    }
    for (source, properties) in sources.iter().zip(&mut properties) {
        let Some(records) = threads.remove(source.name.as_str()) else { continue };
        if counts.get(source.name.as_str()) == Some(&1) {
            properties.threads = records;
        } else {
            // A record names its source body, not a face. Assigning it to every imported
            // lump would invent threads on unrelated bodies. Keep the solids and report it.
            feature
                .warnings
                .push(format!("cosmetic threads on {} are not linked because the source body was split into several bodies", source.name));
        }
    }
    // The root component's free properties are the linked design's, mirrored under
    // `step.properties` so Insert Design and Update Links carry them beside the metadata.
    let mut metadata = part.doc.metadata.clone();
    part.doc.settle_part_properties([&mut metadata]);
    if metadata.get("step.properties").is_none()
        && let Some(root) = part.doc.components.iter().find(|c| c.parent == 0)
        && !root.properties.is_empty()
    {
        let props: serde_json::Map<String, Value> = root.properties.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect();
        metadata.0.insert("step.properties".to_string(), Value::Object(props));
    }
    Ok(((name, feature, faces, metadata, properties, meshes, Vec::new()), source))
}

fn material_fingerprint(doc: &Document, material: &str) -> Result<Option<String>> {
    if solidcraft_doc::material_density(material).is_some() {
        return Ok(None);
    }
    // Contact properties changed here are a change made here, which an update leaves alone.
    doc.user_material(material)
        .map(|m| LinkedBodyProperties::fingerprint_with_contact(m, doc.material_contact(&m.name)))
        .transpose()
        .map_err(|e| EngineError::Other(e.to_string()))
}

/// `name` without the ` (linked N)` suffixes inheriting a linked material may have added.
fn linked_stem(name: &str) -> &str {
    let mut stem = name;
    while let Some(rest) = stem.strip_suffix(')')
        && let Some((head, n)) = rest.rsplit_once(" (linked ")
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
    {
        stem = head;
    }
    stem
}

/// Whether this thread reads evaluations and occurrences as an update did before #27260, for the
/// tests that compare the two. Never outside tests.
#[cfg(test)]
fn old_link_reads() -> bool {
    reads_tests::old_paths()
}

#[cfg(not(test))]
fn old_link_reads() -> bool {
    false
}

fn is_linked_copy(name: &str) -> bool {
    linked_stem(name) != name
}

/// Whether the design holds a material named like a `(linked N)` copy.
fn has_linked_material_copy(doc: &Document) -> bool {
    doc.user_materials.iter().any(|m| is_linked_copy(&m.name))
}

/// Whether `a`, with the contact properties `contact`, is the design's material `b` but for its
/// name. Two materials that differ only in friction are not the same.
fn same_material_properties(doc: &Document, a: &UserMaterial, contact: Option<solidcraft_doc::ContactProperties>, b: &UserMaterial) -> bool {
    let mut candidate = a.clone();
    candidate.name.clone_from(&b.name);
    &candidate == b && contact == doc.material_contact(&b.name)
}

/// Take the contact properties of the materials `gone` with them, so a later one of the name
/// starts without.
fn forget_contacts(doc: &mut Document, gone: &[String]) {
    for name in gone {
        doc.set_material_contact(name, None);
    }
}

fn referenced_materials(doc: &Document) -> std::collections::HashSet<String> {
    let mut referenced: std::collections::HashSet<String> = doc.materials.values().map(|m| m.to_ascii_lowercase()).collect();
    for link in doc.links.values() {
        for snap in &link.inherited {
            if !snap.material.is_empty() {
                referenced.insert(snap.material.to_ascii_lowercase());
            }
        }
    }
    let material_cols: Vec<usize> =
        doc.configs.columns.iter().enumerate().filter_map(|(i, c)| matches!(c, solidcraft_doc::config::Column::Material(_)).then_some(i)).collect();
    for row in &doc.configs.rows {
        for &ci in &material_cols {
            if let Some(cell) = row.cells.get(ci) {
                referenced.insert(cell.trim().to_ascii_lowercase());
            }
        }
    }
    referenced
}

fn link_inherited_linked_copies(doc: &Document) -> std::collections::HashSet<String> {
    doc.links
        .values()
        .flat_map(|l| &l.inherited)
        .filter(|snap| is_linked_copy(&snap.material))
        .map(|snap| snap.material.to_ascii_lowercase())
        .collect()
}

/// Whether `m` is an auto-generated `(linked N)` material the design no longer references and a
/// link held before (`candidates`).
fn unreferenced_linked_copy(
    m: &UserMaterial,
    candidates: &std::collections::HashSet<String>,
    referenced: &std::collections::HashSet<String>,
) -> bool {
    let lower = m.name.to_ascii_lowercase();
    is_linked_copy(&m.name) && candidates.contains(&lower) && !referenced.contains(&lower)
}

/// Remove unreferenced auto-generated `(linked N)` materials whose provenance is established via
/// `candidates` (lowercased names previously held by a link's `inherited` snapshots). User-created
/// materials — even if named with a `(linked N)` suffix — are never removed.
pub(super) fn prune_unused_linked_materials(doc: &mut Document, candidates: &std::collections::HashSet<String>) -> bool {
    if candidates.is_empty() {
        return false;
    }
    let referenced = referenced_materials(doc);
    let mut gone = Vec::new();
    doc.user_materials.retain(|m| {
        let unused = unreferenced_linked_copy(m, candidates, &referenced);
        if unused {
            gone.push(m.name.clone());
        }
        !unused
    });
    forget_contacts(doc, &gone);
    !gone.is_empty()
}

/// Which of the design's `(linked N)` material copies [`consolidate_and_prune_linked_materials`]
/// merges onto another (by position in `user_materials`), and where each one's name, and
/// fingerprints, go (by lowercased name). Reads the design only.
type LinkedCopyRemap = (Vec<bool>, std::collections::HashMap<String, (String, Option<String>, Option<String>)>);

fn linked_copy_remap(doc: &Document) -> Result<LinkedCopyRemap> {
    let proven = link_inherited_linked_copies(doc);
    let referenced = referenced_materials(doc);
    // First pick one canonical link-proven `(linked N)` entry per (exact linked_stem, properties).
    let mut canonicals: Vec<usize> = Vec::new();
    for (i, m) in doc.user_materials.iter().enumerate() {
        let lower = m.name.to_ascii_lowercase();
        if !is_linked_copy(&m.name) || !proven.contains(&lower) {
            continue;
        }
        let stem = linked_stem(&m.name);
        let already = canonicals.iter().any(|&j| {
            let c = &doc.user_materials[j];
            linked_stem(&c.name).eq_ignore_ascii_case(stem) && same_material_properties(doc, c, doc.material_contact(&c.name), m)
        });
        if !already {
            canonicals.push(i);
        }
    }
    let mut removed = vec![false; doc.user_materials.len()];
    let mut remap: std::collections::HashMap<String, (String, Option<String>, Option<String>)> = std::collections::HashMap::new();
    for (i, m) in doc.user_materials.iter().enumerate() {
        if !is_linked_copy(&m.name) || canonicals.contains(&i) {
            continue;
        }
        let lower = m.name.to_ascii_lowercase();
        if !proven.contains(&lower) && referenced.contains(&lower) {
            continue;
        }
        let stem = linked_stem(&m.name);
        let Some(&canon_idx) = canonicals.iter().find(|&&j| {
            let c = &doc.user_materials[j];
            linked_stem(&c.name).eq_ignore_ascii_case(stem) && same_material_properties(doc, c, doc.material_contact(&c.name), m)
        }) else {
            continue;
        };
        let canon = &doc.user_materials[canon_idx];
        let dup_fp = material_fingerprint(doc, &m.name)?;
        let canon_fp = material_fingerprint(doc, &canon.name)?;
        remap.insert(lower, (canon.name.clone(), dup_fp, canon_fp));
        removed[i] = true;
    }
    Ok((removed, remap))
}

/// Whether [`consolidate_and_prune_linked_materials`] would change `doc`: some copy to merge, or
/// some copy to prune. Reads the design only, so a design it would not change is not written
/// (and not copied, while an undo step holds it).
fn linked_materials_need_consolidation(doc: &Document, prune_candidates: &std::collections::HashSet<String>) -> Result<bool> {
    #[cfg(test)]
    materials_tests::count(|c| c.consolidation_reads += 1);
    if !has_linked_material_copy(doc) {
        return Ok(false);
    }
    if !linked_copy_remap(doc)?.1.is_empty() {
        return Ok(true);
    }
    // Nothing merged, so the prune sees the design as it is.
    if prune_candidates.is_empty() {
        return Ok(false);
    }
    let referenced = referenced_materials(doc);
    Ok(doc.user_materials.iter().any(|m| unreferenced_linked_copy(m, prune_candidates, &referenced)))
}

/// Whether this thread consolidates linked materials as an update did before #27260, for the tests
/// that compare the two. Never outside tests.
#[cfg(test)]
fn old_consolidation() -> bool {
    materials_tests::old_paths()
}

#[cfg(not(test))]
fn old_consolidation() -> bool {
    false
}

/// [`consolidate_and_prune_linked_materials`] on the session's design, which is written (and
/// copied, when an undo step holds it) only when it changes: a link that took nothing new leaves
/// the refresh it follows valid (`Session::doc_mut` forgets the session's caches).
fn consolidate_session_linked_materials(s: &mut Session, prune_candidates: &std::collections::HashSet<String>) -> Result<bool> {
    if !has_linked_material_copy(&s.doc) {
        return Ok(false);
    }
    if old_consolidation() {
        #[cfg(test)]
        materials_tests::count(|c| c.consolidation_writes += 1);
        return consolidate_and_prune_linked_materials(s.doc_mut(), prune_candidates);
    }
    if !linked_materials_need_consolidation(&s.doc, prune_candidates)? {
        return Ok(false);
    }
    #[cfg(test)]
    materials_tests::count(|c| c.consolidation_writes += 1);
    consolidate_and_prune_linked_materials(s.doc_mut(), prune_candidates)
}

/// Merge identical link-proven `(linked N)` material copies sharing the exact same stem onto a
/// single canonical `(linked N)` entry, remap body assignments / link snapshots / material
/// configuration cells, and prune unreferenced link-proven `(linked N)` copies (#21651).
///
/// Only materials with established link provenance (referenced by `doc.links[*].inherited`, or
/// unreferenced exact stem+property duplicates of such a link-proven copy) are touched; user-created
/// materials — including authored names containing `(linked N)` — and ambiguous truncated stems are
/// left intact.
fn consolidate_and_prune_linked_materials(doc: &mut Document, prune_candidates: &std::collections::HashSet<String>) -> Result<bool> {
    // Every step below only picks, remaps or removes materials named like a `(linked N)` copy: a
    // design without one has nothing to do, and the walk over every body's material that
    // `referenced_materials` makes would run once per link for nothing.
    if !has_linked_material_copy(doc) {
        return Ok(false);
    }
    let (removed, remap) = linked_copy_remap(doc)?;
    if !remap.is_empty() {
        for mat in doc.materials.values_mut() {
            if let Some((canon, ..)) = remap.get(&mat.to_ascii_lowercase()) {
                mat.clone_from(canon);
            }
        }
        for link in doc.links.values_mut() {
            for snap in &mut link.inherited {
                if let Some((canon, dup_fp, canon_fp)) = remap.get(&snap.material.to_ascii_lowercase()) {
                    snap.material.clone_from(canon);
                    if snap.material_fingerprint == *dup_fp {
                        snap.material_fingerprint.clone_from(canon_fp);
                    }
                }
            }
        }
        let material_cols: Vec<usize> = doc
            .configs
            .columns
            .iter()
            .enumerate()
            .filter_map(|(i, c)| matches!(c, solidcraft_doc::config::Column::Material(_)).then_some(i))
            .collect();
        // Rows another snapshot shares are copied only when one of their material cells is remapped.
        for row in &mut doc.configs.rows {
            if !material_cols.iter().any(|&ci| row.cells.get(ci).is_some_and(|cell| remap.contains_key(&cell.trim().to_ascii_lowercase()))) {
                continue;
            }
            let row = std::sync::Arc::make_mut(row);
            for &ci in &material_cols {
                if let Some(cell) = row.cells.get_mut(ci)
                    && let Some((canon, ..)) = remap.get(&cell.trim().to_ascii_lowercase())
                {
                    cell.clone_from(canon);
                }
            }
        }
        let mut idx = 0usize;
        let mut gone = Vec::new();
        doc.user_materials.retain(|m| {
            let keep = !removed[idx];
            idx += 1;
            if !keep {
                gone.push(m.name.clone());
            }
            keep
        });
        forget_contacts(doc, &gone);
    }
    let pruned = prune_unused_linked_materials(doc, prune_candidates);
    Ok(!remap.is_empty() || pruned)
}

/// What a `(linked N)` copy keeps of a long material name: its first 64 characters, in few enough
/// bytes that the suffix still fits a material name.
fn linked_base(name: &str) -> &str {
    let characters = name.char_indices().nth(64).map_or(name.len(), |(i, _)| i);
    name.get(..characters.min(name.floor_char_boundary(super::materials::NAME_BYTES - 16))).unwrap_or(name)
}

/// The material an inheriting link takes for `source` when the design already holds it, without
/// changing the design: the source's own name when it has no definition, else an existing material
/// with the same properties. `None` when a copy has to be made ([`inherit_material`]).
fn reusable_material(doc: &Document, source: &SourceProperties, previous: Option<&str>) -> Option<String> {
    let Some(definition) = &source.definition else { return Some(source.material.clone()) };
    let stem = linked_stem(&definition.name);
    let short = linked_base(stem);
    // Equal density/optics do not make differently named materials interchangeable. Reuse the exact
    // source name first, then a matching `(linked N)` copy of the same stem, and finally any
    // previously assigned copy so updates converge rather than preserving duplicates (#21651).
    let exact = |m: &UserMaterial| m.name.eq_ignore_ascii_case(&definition.name);
    let copy = |m: &UserMaterial| {
        let ms = linked_stem(&m.name);
        ms.eq_ignore_ascii_case(stem) || (is_linked_copy(&m.name) && ms.eq_ignore_ascii_case(short))
    };
    let prev = |m: &UserMaterial| previous.is_some_and(|p| m.name.eq_ignore_ascii_case(p));
    for same_name in [&exact as &dyn Fn(&UserMaterial) -> bool, &copy, &prev] {
        for existing in doc.user_materials.iter().filter(|m| same_name(m)) {
            if same_material_properties(doc, definition, source.contact, existing) {
                return Some(existing.name.clone());
            }
        }
    }
    None
}

/// Copy a design-owned definition without changing a same-named assembly material.
fn inherit_material(
    doc: &mut Document,
    source: &SourceProperties,
    previous: Option<&str>,
    prune_candidates: &std::collections::HashSet<String>,
) -> Result<String> {
    if let Some(material) = reusable_material(doc, source, previous) {
        return Ok(material);
    }
    let Some(definition) = &source.definition else { return Ok(source.material.clone()) };
    if doc.user_materials.len() >= solidcraft_doc::MAX_USER_MATERIALS {
        prune_unused_linked_materials(doc, prune_candidates);
    }
    if doc.user_materials.len() >= solidcraft_doc::MAX_USER_MATERIALS {
        return Err(EngineError::Other(format!(
            "cannot inherit linked material: this design already has {} custom materials",
            solidcraft_doc::MAX_USER_MATERIALS
        )));
    }
    let mut copy = definition.clone();
    if doc.material_name(&copy.name).is_some() {
        let base = linked_base(&copy.name).to_string();
        let name = (1..=solidcraft_doc::MAX_USER_MATERIALS + 1)
            .map(|i| format!("{base} (linked {i})"))
            .find(|name| doc.material_name(name).is_none())
            .ok_or_else(|| EngineError::Other("cannot name the linked material".into()))?;
        copy.name = name;
    }
    let name = copy.name.clone();
    doc.user_materials.push(copy);
    doc.set_material_contact(&name, source.contact);
    Ok(name)
}

/// Replace only unchanged inherited face assignments. A locally edited, added or removed
/// override remains local, independently for each face. Resolve names on the evaluated Import,
/// not source feature IDs or face order from the source's model.
fn inherit_faces(
    s: &mut Session,
    name: &str,
    source: &SourceProperties,
    previous: Option<&LinkedBodyProperties>,
) -> (Vec<solidcraft_doc::appearance::FaceLook>, bool) {
    use solidcraft_doc::appearance::FaceLook;
    let previous = previous.and_then(|p| p.faces.as_deref()).unwrap_or_default();
    if source.faces.is_empty() && previous.is_empty() {
        return (Vec::new(), false);
    }
    let state = s.model.state();
    let Some(body) = state.body(name) else { return (Vec::new(), false) };
    let names = solidcraft_doc::naming::face_names(body);
    // A stable named assignment needs no new geometric point. Keep its position in
    // the appearance list and avoid tessellating on unchanged cached reads.
    if previous.len() == source.faces.len()
        && previous.iter().all(|old| old.body == name && s.doc.appearances.faces.contains(old))
        && source.faces.iter().all(|(index, look)| {
            names.get(*index).is_some_and(|name| previous.iter().any(|old| old.name.as_ref() == Some(name) && old.look == *look))
        })
    {
        return (previous.to_vec(), false);
    }
    let before = s.doc.appearances.faces.clone();
    let mut local = before.clone();
    let mut inherited = Vec::new();
    let mut replaced = Vec::new();
    let mut blocked = std::collections::BTreeSet::new();
    // The faces each earlier inherited colour is on by its name, as they are drawn.
    let shown_on = solidcraft_doc::naming::faces_with_looks(body, previous.iter().map(|old| old.name.as_deref().unwrap_or_default()));
    for (old, named) in previous.iter().zip(&shown_on) {
        let mut old = old.clone();
        old.body = name.into();
        if let Some(index) = local.iter().position(|face| *face == old) {
            local.remove(index);
            replaced.push(old);
        } else {
            if let Some(face_name) = &old.name {
                if solidcraft_doc::naming::is_split_piece_match(body, face_name, named) {
                    blocked.extend(solidcraft_doc::appearance::seam_connected_split_pieces(body, face_name, named));
                } else {
                    blocked.extend(solidcraft_doc::naming::faces_with_stem(body, face_name));
                }
            }
            // Remember an explicit local removal too, including after save/reopen.
            inherited.push(old);
        }
    }
    s.doc_mut().appearances.faces = local;
    blocked.extend(s.doc.authored_face_colors(body).into_iter().map(|(index, _)| index));
    let spots = if source.faces.is_empty() { Vec::new() } else { solidcraft_doc::naming::face_spots(body) };
    let mut assignments = Vec::new();
    for (index, look) in &source.faces {
        if blocked.contains(index) {
            // An appended local override can coexist with the old inherited entry.
            // Keep that baseline as a tombstone if the local override is later removed.
            if let Some((old, _)) = previous.iter().zip(&shown_on).find(|(old, named)| {
                names.get(*index).is_some_and(|name| old.name.as_ref() == Some(name)) || (old.name.is_some() && named.contains(index))
            }) {
                let mut old = old.clone();
                old.body = name.into();
                if !inherited.contains(&old) {
                    inherited.push(old);
                }
            }
            continue;
        }
        let Some(face_name) = names.get(*index).filter(|name| !name.is_empty()) else { continue };
        let Some(spot) = spots.get(*index).and_then(|spot| *spot) else { continue };
        let face = FaceLook {
            body: name.into(),
            point: spot.point,
            look: look.clone(),
            name: Some(face_name.clone()),
            strict_name: false,
            certificate: None,
        };
        assignments.push(face.clone());
        inherited.push(face);
    }
    // Replace inherited entries in place; leave all local and other bodies' entries
    // in their original order, including multiple overrides on the same face.
    let mut after = Vec::new();
    for old in &before {
        if replaced.contains(old) {
            if let Some(index) = assignments.iter().position(|face| face.body == old.body && face.name == old.name) {
                after.push(assignments.remove(index));
            }
        } else {
            after.push(old.clone());
        }
    }
    after.extend(assignments);
    let changed = after != before;
    s.doc_mut().appearances.faces = after;
    (inherited, changed)
}

/// The bodies the link feature `feature` made that are still in the model, each with the slot of
/// the linked body it came from.
fn linked_body_slots(s: &Session, feature: u64) -> Vec<(String, usize)> {
    let state = s.model.state();
    let alive: std::collections::HashSet<&str> = state.bodies.iter().filter(|b| b.feature == feature).map(|b| b.name.as_str()).collect();
    made_body_slots(s, feature).into_iter().filter(|(name, _)| alive.contains(name.as_str())).collect()
}

/// Record that `body.mass` set `bodies` in this design, on the links that brought them in: Update
/// Links then keeps the choice, also one that is what the linked design says today.
pub(super) fn keep_mass_set_here(s: &mut Session, bodies: &[String]) {
    let chosen: std::collections::HashSet<&str> = bodies.iter().map(String::as_str).collect();
    let state = s.model.state();
    let makers: std::collections::HashSet<u64> = state.bodies.iter().filter(|b| chosen.contains(b.name.as_str())).map(|b| b.feature).collect();
    let mut set: Vec<(u64, usize)> = Vec::new();
    for (component, link) in s.doc.links.iter().filter(|(_, link)| makers.contains(&link.feature)) {
        let slots = linked_body_slots(s, link.feature).into_iter().filter(|(name, _)| chosen.contains(name.as_str()));
        set.extend(slots.map(|(_, slot)| (*component, slot)));
    }
    for (component, slot) in set {
        let Some(link) = s.doc_mut().links.get_mut(&component) else { continue };
        // A link saved before it kept what it inherits has no entries yet.
        if link.inherited.len() <= slot {
            link.inherited.resize(slot + 1, LinkedBodyProperties::default());
        }
        if let Some(body) = link.inherited.get_mut(slot) {
            body.mass_set_here = true;
        }
    }
}

/// Gives the linked body `name` what its source body says of its mass (left out, or a given mass),
/// unless `body.mass` set it in this design, and records in `next` what the source says. Whether the
/// body changed.
fn inherit_mass(s: &mut Session, name: &str, source: &SourceProperties, next: &mut LinkedBodyProperties) -> bool {
    let solidcraft_doc::MassChoice { left_out: left_out_here, given: given_here } = s.doc.mass_choice(name);
    // An earlier version kept no record of a choice made here: a body that differs from what the
    // link last took was set by hand, whatever the source says now.
    next.mass_set_here |= left_out_here != next.massless.unwrap_or(false) || given_here != next.given_mass.and_then(|mass| mass.kg);
    next.massless = Some(source.massless);
    next.given_mass = Some(solidcraft_doc::LinkedMass { kg: source.mass });
    if next.mass_set_here || (left_out_here == source.massless && given_here == source.mass) {
        return false;
    }
    s.doc_mut().set_mass_choice(name, solidcraft_doc::MassChoice { left_out: source.massless, given: source.mass });
    true
}

/// Every body the link feature `feature` made, a later feature's removals included, each with the
/// slot of the linked body it came from. (Those still in the model when the feature has no result.)
fn made_body_slots(s: &Session, feature: u64) -> Vec<(String, usize)> {
    let state = s.model.state();
    let result = s.model.result(feature).filter(|r| r.error.is_none() && !r.skipped && !r.stale);
    let bodies = result.map_or(&state.bodies, |r| &r.state.bodies);
    let made: Vec<String> = bodies.iter().filter(|b| b.feature == feature).map(|b| b.name.clone()).collect();
    let slots = s.doc.feature(feature).map(|f| f.body_name_slots(made.len())).unwrap_or_default();
    made.into_iter().zip(slots).collect()
}

/// Hides each body of a newly linked component whose source body the design saved hidden, as
/// opening the design shows it (#25107). Only a new link: Update Links keeps the eyes set here.
fn hide_hidden_sources(s: &mut Session, feature: u64, sources: &[SourceProperties]) {
    hide_hidden_source_slots(s, feature, sources, None);
}

/// Hides every placement of each linked body of `feature` whose source body was saved hidden
/// (`#25107`, `#28246`). When `only_slots` is `Some`, only slots flagged `true` (newly introduced
/// or unmatched bodies during relink) are hidden, leaving surviving bodies' assembly visibility
/// untouched.
fn hide_hidden_source_slots(s: &mut Session, feature: u64, sources: &[SourceProperties], only_slots: Option<&[bool]>) {
    let st = s.model.state();
    let world_names = solidcraft_doc::WorldNames::new(&s.doc, &st);
    let mut placements_by_component: std::collections::HashMap<u64, Vec<Vec<u64>>> = std::collections::HashMap::new();
    for (component, path, _) in s.doc.placements() {
        placements_by_component.entry(component).or_default().push(path);
    }
    let mut hid = false;
    for (name, slot) in linked_body_slots(s, feature) {
        if !only_slots.is_none_or(|flags| flags.get(slot).copied().unwrap_or(true)) {
            continue;
        }
        if !sources.get(slot).is_some_and(|source| source.hidden) {
            continue;
        }
        let component = st.body(&name).map_or(0, |b| s.doc.model_body_component(b));
        let paths = placements_by_component.get(&component).map(Vec::as_slice).unwrap_or(&[]);
        if paths.is_empty() {
            if !s.visibility.hidden_bodies.contains(&name) {
                s.visibility.hidden_bodies.push(name);
                hid = true;
            }
        } else {
            for path in paths {
                let world = world_names.name(&name, component, path);
                if !s.visibility.hidden_bodies.contains(&world) {
                    s.visibility.hidden_bodies.push(world);
                    hid = true;
                }
            }
        }
    }
    if hid {
        s.refresh_display();
    }
}

/// [`hide_hidden_source_slots`] for a link that keeps the design's components, placement by
/// placement (#29358): each placement of linked component `comp` hides the design's hidden
/// `placements` inside it, and each linked body is hidden at the placements here that stand for
/// the ones the design hides it at ([`SourceProperties::hidden_at`]), unless one of `placements`
/// already hides it. `only_slots` as there.
fn hide_hidden_source_placements(
    s: &mut Session,
    comp: u64,
    feature: u64,
    sources: &[SourceProperties],
    placements: &[Vec<u64>],
    only_slots: Option<&[bool]>,
) {
    let Some(here) = s.doc.links.get(&comp).and_then(|link| link.tree.as_ref()).map(|tree| tree.occurrences.clone()) else { return };
    // The design's occurrence each occurrence here stands for.
    let design: std::collections::HashMap<u64, u64> = here.iter().map(|(theirs, ours)| (*ours, *theirs)).collect();
    let mut placements_by_component: std::collections::HashMap<u64, Vec<Vec<u64>>> = std::collections::HashMap::new();
    for (component, path, _) in s.doc.placements() {
        placements_by_component.entry(component).or_default().push(path);
    }
    let mut hid = false;
    for hidden in placements {
        let Some(inside) = hidden.iter().map(|o| here.get(o).copied()).collect::<Option<Vec<u64>>>() else { continue };
        for at in placements_by_component.get(&comp).into_iter().flatten() {
            let path: Vec<u64> = at.iter().chain(&inside).copied().collect();
            if !s.visibility.hidden_occurrences.contains(&path) {
                s.visibility.hidden_occurrences.push(path);
                hid = true;
            }
        }
    }
    let st = s.model.state();
    let world_names = solidcraft_doc::WorldNames::new(&s.doc, &st);
    for (name, slot) in linked_body_slots(s, feature) {
        if !only_slots.is_none_or(|flags| flags.get(slot).copied().unwrap_or(true)) {
            continue;
        }
        let Some(hidden_at) = sources.get(slot).map(|source| &source.hidden_at).filter(|at| !at.is_empty()) else { continue };
        let component = st.body(&name).map_or(0, |b| s.doc.model_body_component(b));
        for path in placements_by_component.get(&component).into_iter().flatten() {
            let theirs: Vec<u64> = path.iter().filter_map(|o| design.get(o).copied()).collect();
            if !hidden_at.contains(&theirs) || placements.iter().any(|hidden| theirs.starts_with(hidden)) {
                continue;
            }
            let world = world_names.name(&name, component, path);
            if !s.visibility.hidden_bodies.contains(&world) {
                s.visibility.hidden_bodies.push(world);
                hid = true;
            }
        }
    }
    if hid {
        s.refresh_display();
    }
}

/// What [`remove_stale_body_properties`] is about to take that was set in this design, not by
/// the link: one sentence per `removed` body that had any. `old_names` and `inherited` are the
/// link's body names and what it last took from each, by slot.
fn lost_body_overrides(
    doc: &Document,
    feature: u64,
    removed: &[String],
    other_bodies: &std::collections::HashSet<String>,
    old_names: &[String],
    inherited: &[LinkedBodyProperties],
) -> Vec<String> {
    let stale = stale_body_names(doc, feature, removed, other_bodies);
    let mut lost = Vec::new();
    for name in removed.iter().filter(|name| stale.contains(name.as_str())) {
        let took = old_names.iter().position(|was| was == name).and_then(|slot| inherited.get(slot));
        let mut what = Vec::new();
        // A custom material edited here keeps its name: its definition tells, as for an update.
        let edited = |set: &str, took: &LinkedBodyProperties| {
            set != took.material || material_fingerprint(doc, set).is_ok_and(|now| now != took.material_fingerprint)
        };
        if doc.materials.get(name).is_some_and(|set| took.is_none_or(|took| edited(set, took))) {
            what.push("material");
        }
        if doc.appearances.bodies.get(name).is_some_and(|set| took.and_then(|took| took.appearance.as_ref()) != Some(set)) {
            what.push("appearance");
        }
        let took_faces = took.and_then(|took| took.faces.as_deref()).unwrap_or_default();
        let own_face = doc.appearances.faces.iter().filter(|face| face.body == *name).any(|face| {
            !took_faces.iter().any(|took| {
                let mut took = took.clone();
                took.body.clone_from(name);
                took == *face
            })
        });
        if own_face {
            what.push("face colours");
        }
        if !what.is_empty() {
            let verb = if what.len() > 1 || what == ["face colours"] { "were" } else { "was" };
            lost.push(format!("the linked design has no body called `{name}` now: the {} set on it here {verb} removed", what.join(" and ")));
        }
    }
    lost
}

/// Remove dead hidden, locked and see-through entries (across all placements) for linked bodies removed by a relink.
fn prune_removed_hidden_bodies(
    s: &mut Session,
    feature: u64,
    removed: &[String],
    other_bodies: &std::collections::HashSet<String>,
    previous_world_names: &std::collections::HashMap<String, Vec<String>>,
) {
    if removed.is_empty() {
        return;
    }
    let still_used: std::collections::HashSet<&str> = s
        .doc
        .features
        .iter()
        .filter(|f| f.id != feature)
        .flat_map(|f| f.stored_body_names().map(String::as_str))
        .chain(s.doc.feature(feature).into_iter().flat_map(|f| f.stored_body_names().map(String::as_str)))
        .chain(other_bodies.iter().map(String::as_str))
        .chain(s.doc.body_components.keys().map(String::as_str))
        .collect();
    let mut dead: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for name in removed {
        if still_used.contains(name.as_str()) {
            continue;
        }
        dead.insert(name.as_str());
        if let Some(worlds) = previous_world_names.get(name) {
            for world in worlds {
                dead.insert(world.as_str());
            }
        }
    }
    // Hidden, locked and see-through settings go together, as after a delete.
    if !dead.is_empty() {
        s.forget_deleted_bodies(dead.into_iter().map(str::to_string).collect());
    }
}

/// Apply properties after evaluation has resolved body-name collisions. Last inherited
/// values are kept independently for material and appearance, so overriding one does not
/// stop updates of the other. Session::execute makes this part of the command's undo step.
fn inherit_properties(s: &mut Session, component: u64, sources: &[SourceProperties]) -> Result<bool> {
    inherit_properties_after(s, component, sources, true, &mut false)
}

/// [`inherit_properties`] for the links of one update, one after the other. `settled` tells
/// whether the design is as the link before left it: that link ended by consolidating the linked
/// materials, so the consolidation this one starts with has nothing left to do (it finds no copy
/// to merge, and prunes only the copies the links hold, which are referenced by being held).
/// It is set once this link has ended the same way.
///
/// Without `take_mass` the bodies keep the mass they have, and a link with no record of it stays
/// so, for Update Links to read: opening a design ([`settle_old_links`]) has no undo step, so it
/// must not change what the design weighs.
fn inherit_properties_after(s: &mut Session, component: u64, sources: &[SourceProperties], take_mass: bool, settled: &mut bool) -> Result<bool> {
    if !s.doc.links.contains_key(&component) {
        return Ok(false);
    }
    let mut prune_candidates = link_inherited_linked_copies(&s.doc);
    // A write forgets the session's caches (`Session::doc_mut`), so the design is written only
    // where its content changes: a link that took nothing new leaves the refresh it follows valid.
    let mut changed = if *settled && !old_consolidation() {
        false
    } else {
        let start = consolidate_session_linked_materials(s, &prune_candidates)?;
        #[cfg(test)]
        if *settled && start {
            materials_tests::count(|c| c.settled_start_changes += 1);
        }
        start
    };
    prune_candidates.extend(link_inherited_linked_copies(&s.doc));
    let Some(link) = s.doc.links.get(&component).cloned() else { return Ok(false) };
    let body_slots = linked_body_slots(s, link.feature);
    let mut inherited = link.inherited.clone();
    inherited.resize(sources.len(), LinkedBodyProperties::default());
    let threads = if sources.iter().any(|source| !source.threads.is_empty()) {
        sources.iter().map(|source| source.threads.clone()).collect()
    } else {
        Vec::new()
    };
    if s.doc.feature(link.feature).is_some_and(|f| f.link_threads != threads)
        && let Some(feature) = s.doc_mut().feature_mut(link.feature)
    {
        feature.link_threads = threads;
        changed = true;
    }
    let mut appearance_changes: Vec<(String, Option<solidcraft_doc::appearance::Look>)> = Vec::new();
    let mut mass_changes: Vec<(&str, solidcraft_doc::MassChoice)> = Vec::new();
    for (name, slot) in &body_slots {
        let slot = *slot;
        let Some(source) = sources.get(slot) else { continue };
        let old = link.inherited.get(slot);
        let old_material = old.filter(|old| !old.material.is_empty());
        let current_definition = material_fingerprint(&s.doc, &s.doc.body_material(name))?;
        let may_change_material = match old_material {
            Some(old) => {
                s.doc.materials.get(name).map_or(solidcraft_doc::DEFAULT_MATERIAL, String::as_str) == old.material
                    && current_definition == old.material_fingerprint
            }
            None => !s.doc.materials.contains_key(name),
        };
        let mut next = old.cloned().unwrap_or_default();
        if may_change_material {
            let previous = old_material.map(|old| old.material.as_str());
            let material = match reusable_material(&s.doc, source, previous) {
                Some(material) => material,
                None => inherit_material(s.doc_mut(), source, previous, &prune_candidates)?,
            };
            // A built-in material has no copy to hold the linked design's contact properties: they
            // go to the material itself, unless this design gives it its own.
            if source.definition.is_none() && source.contact.is_some() && s.doc.material_contact(&material).is_none() {
                changed |= s.doc_mut().fill_built_in_contact(&material, source.contact);
            }
            changed |= s.doc.materials.get(name).map_or(solidcraft_doc::DEFAULT_MATERIAL, String::as_str) != material;
            if s.doc.materials.get(name) != Some(&material) {
                s.doc_mut().materials.insert(name.clone(), material.clone());
            }
            next.material_fingerprint = material_fingerprint(&s.doc, &material)?;
            next.material = material;
        }
        if s.doc.appearances.bodies.get(name) == old.and_then(|old| old.appearance.as_ref()) {
            let previous_look = s.doc.appearances.bodies.get(name).cloned();
            let look_changed = previous_look.as_ref() != source.appearance.as_ref();
            changed |= look_changed;
            match &source.appearance {
                Some(look) if s.doc.appearances.bodies.get(name) != Some(look) => {
                    s.doc_mut().appearances.bodies.insert(name.clone(), look.clone());
                }
                None if s.doc.appearances.bodies.contains_key(name) => {
                    s.doc_mut().appearances.bodies.remove(name);
                }
                _ => {}
            }
            if look_changed {
                appearance_changes.push((name.clone(), previous_look));
            }
            next.appearance.clone_from(&source.appearance);
        }
        let (faces, face_changed) = inherit_faces(s, name, source, old);
        next.faces = Some(faces);
        changed |= face_changed;
        if take_mass {
            let previous = s.doc.mass_choice(name);
            if inherit_mass(s, name, source, &mut next) {
                mass_changes.push((name.as_str(), previous));
            }
        }
        if let Some(snapshot) = inherited.get_mut(slot) {
            *snapshot = next;
        }
    }
    // A body a later feature removed is not visited above: without this record, a link of an
    // earlier version would have its design evaluated at every update.
    for left in inherited.iter_mut().filter(|p| take_mass && p.faces.is_some()) {
        left.massless.get_or_insert(false);
        left.given_mass.get_or_insert_default();
    }
    if !appearance_changes.is_empty() {
        let refs: Vec<(&str, Option<solidcraft_doc::appearance::Look>)> =
            appearance_changes.iter().map(|(n, old)| (n.as_str(), old.clone())).collect();
        s.doc_mut().propagate_copy_appearances(&refs);
    }
    if !mass_changes.is_empty() {
        changed = true;
        s.doc_mut().propagate_copy_masses(&mass_changes);
    }
    changed |= inherit_body_groups(s, component, &body_slots, sources, &link.inherited, &mut inherited)?;
    if s.doc.links.get(&component).is_some_and(|l| l.inherited != inherited)
        && let Some(link) = s.doc_mut().links.get_mut(&component)
    {
        link.inherited = inherited;
    }
    changed |= consolidate_session_linked_materials(s, &prune_candidates)?;
    *settled = true;
    Ok(changed)
}

fn normalized_group_path(folder: &[String]) -> Vec<String> {
    folder.iter().map(|p| p.trim()).filter(|p| !p.is_empty()).take(solidcraft_doc::MAX_GROUP_NESTING).map(|p| p.chars().take(128).collect()).collect()
}

/// Place each newly linked or newly grouped source body into the browser body-group hierarchy its
/// source design had, inside the host component that owns that body (`component` for a flat link,
/// or the body's subcomponent when `structure: true`) (#26207). Existing bodies keep their local
/// grouping (including bodies the user removed from an inherited group) across Update Links and
/// relink, unless `link_mode` moved a still-grouped body between components of this linked subtree.
fn inherit_body_groups(
    s: &mut Session,
    component: u64,
    body_slots: &[(String, usize)],
    sources: &[SourceProperties],
    previous_inherited: &[LinkedBodyProperties],
    next_inherited: &mut [LinkedBodyProperties],
) -> Result<bool> {
    let state = s.model.state();
    let mut placed: Vec<(&str, usize, u64, Vec<String>)> = Vec::new();
    for (name, slot) in body_slots {
        let slot = *slot;
        let Some(source) = sources.get(slot) else { continue };
        let folder = normalized_group_path(&source.folder);
        let body_comp = state.body(name).map_or(component, |body| s.doc.model_body_component(body));
        let local_grouped = s.doc.group_of_item(body_comp, "bodies", name).is_some();
        if folder.is_empty() {
            // Source body is ungrouped; clear the recorded source group once the host body is
            // ungrouped too, so later regrouping in the source will inherit cleanly.
            if !local_grouped && let Some(snapshot) = next_inherited.get_mut(slot) {
                snapshot.group_path.clear();
            }
            continue;
        }
        if local_grouped {
            continue;
        }
        let was_grouped = previous_inherited.get(slot).is_some_and(|old| !old.group_path.is_empty());
        let moved_in_subtree = was_grouped
            && s.doc
                .browser_groups
                .iter()
                .any(|g| g.folder == "bodies" && g.component != body_comp && s.doc.component_within(g.component, component) && g.has_item(name));
        if was_grouped && !moved_in_subtree {
            continue;
        }
        placed.push((name.as_str(), slot, body_comp, folder));
    }
    if placed.is_empty() {
        return Ok(false);
    }
    let mut changed = false;
    for (name, slot, body_comp, folder) in placed {
        let mut parent = None;
        for part in &folder {
            let found = s
                .doc
                .browser_groups
                .iter()
                .find(|g| g.component == body_comp && g.folder == "bodies" && g.parent == parent && g.name == *part)
                .map(|g| g.id);
            let id = match found {
                Some(id) => id,
                None => {
                    let d = s.doc_mut();
                    let id = d.new_object_id()?;
                    d.browser_groups.push(solidcraft_doc::BrowserGroup {
                        id,
                        name: part.clone(),
                        component: body_comp,
                        folder: "bodies".into(),
                        parent,
                        items: Vec::new(),
                    });
                    changed = true;
                    id
                }
            };
            parent = Some(id);
        }
        if let Some(target_id) = parent {
            // If `link_mode` moved a body from another component in this linked subtree into
            // `body_comp`, drop the stale item reference from the previous component's group.
            let stale_in_subtree = s
                .doc
                .browser_groups
                .iter()
                .any(|g| g.folder == "bodies" && g.component != body_comp && s.doc.component_within(g.component, component) && g.has_item(name));
            if stale_in_subtree {
                let d = s.doc_mut();
                let owned: std::collections::BTreeSet<u64> =
                    d.browser_groups.iter().map(|g| g.component).filter(|c| *c != body_comp && d.component_within(*c, component)).collect();
                for g in &mut d.browser_groups {
                    if g.folder == "bodies" && owned.contains(&g.component) {
                        g.items.retain(|e| e.as_item() != Some(name));
                    }
                }
                changed = true;
            }
            if let Some(g) = s.doc_mut().browser_groups.iter_mut().find(|g| g.id == target_id)
                && !g.has_item(name)
            {
                g.items.push(solidcraft_doc::BrowserEntry::item(name));
                changed = true;
            }
            if let Some(snapshot) = next_inherited.get_mut(slot) {
                snapshot.group_path = folder;
            }
        }
    }
    Ok(changed)
}

/// A link made before part numbers and quantities were worked out in the linked design holds the
/// expressions themselves: on the component the link made, or on a component of the design it
/// keeps. This design's parameters then work them out. Such a link is read again by Update Links,
/// also when the file is as it was, which settles them.
fn holds_unsettled_expressions(d: &Document, top: u64, link: &DesignLink) -> bool {
    use solidcraft_doc::metadata::PART_NUMBER_EXPRESSION;
    let top_built = link.inherited_metadata.get(PART_NUMBER_EXPRESSION).is_some()
        && d.components.iter().find(|c| c.id == top).is_some_and(|c| c.metadata.get(PART_NUMBER_EXPRESSION).is_some());
    let kept = link.tree.iter().flat_map(|tree| tree.components.values());
    top_built
        || d.components.iter().filter(|c| kept.clone().any(|k| *k == c.id)).any(|c| {
            c.metadata.get(PART_NUMBER_EXPRESSION).is_some()
                || c.metadata.bom_quantity().is_some_and(|e| !solidcraft_doc::expr::references(e).is_empty())
        })
}

/// Why a link is left for Update Links while [`settle_old_links`] reads it: a design it links to changed.
const SETTLE_NESTED_CHANGED: &str = "nested linked design changed while settling";

#[cfg(test)]
thread_local! {
    static SETTLE_BEFORE_REREAD: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn with_before_settle_reread<T>(hook: impl FnOnce() + 'static, run: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            SETTLE_BEFORE_REREAD.with(|slot| *slot.borrow_mut() = None);
        }
    }
    SETTLE_BEFORE_REREAD.with(|slot| assert!(slot.replace(Some(Box::new(hook))).is_none()));
    let _reset = Reset;
    run()
}

/// A design saved with such links shows the values the linked designs give them when it opens,
/// not only after Update Links: the links that hold expressions and whose source file is still the
/// one the link last read are read again here, as Update Links reads them. A link whose file
/// changed, cannot be read, or has no recorded digest stays as it was, so Update Links handles it
/// with its warnings and undo step. Neither an unsaved change nor a step to undo: the design looks
/// as the linked designs say. A change the open itself left unsaved (a body kept as it was saved)
/// stays unsaved.
///
/// Returns a warning for the open's reply when a link could not be read. As in Update Links, the
/// others are still settled then; but when the update as a whole fails, or is cancelled, the design
/// is put back as it was opened. The next open tries again.
pub(super) fn settle_old_links(s: &mut Session) -> Option<String> {
    let own = s.path.as_deref();
    let comps: Vec<u64> = s
        .doc
        .links
        .iter()
        .filter(|&(c, l)| {
            holds_unsettled_expressions(&s.doc, *c, l)
                && !l.path.is_empty()
                && !left_out(&s.doc, *c, l)
                && link_refusal(own, &l.path).is_none()
                && l.file_sha256.as_deref().is_some_and(|kept| {
                    let file = resolve(own, &l.path);
                    !(l.importer.is_some() && importer_file_refusal(s, &file).is_some())
                        && file_sha256_against(&file, own, l.importer.is_some(), kept).as_deref() == Some(kept)
                })
        })
        .map(|(c, _)| *c)
        .collect();
    if comps.is_empty() || comps.len() > 10_000 {
        return None;
    }
    let unsaved = s.is_dirty();
    let before = s.before_change();
    let mut failed = Vec::new();
    let done = update_links_inner(s, &json!({"components": comps}), true, &mut failed);
    if solidcraft_doc::progress::cancelled() {
        s.put_back(before);
        return None;
    }
    let unread: Vec<String> = match done {
        Ok(reply) => {
            if !unsaved {
                s.mark_saved();
            }
            let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
            reply["failed"].as_array().into_iter().flatten().map(|f| format!("{}: {}", text(&f["name"]), text(&f["error"]))).collect()
        }
        Err(e) => {
            let unread = unsettled_links(s, &comps, &failed, e);
            s.put_back(before);
            unread
        }
    };
    if unread.is_empty() {
        return None;
    }
    // The status line shows the message whole: a design with hundreds of such links names a few.
    const NAMED: usize = 5;
    let mut links = unread.iter().take(NAMED).map(String::as_str).collect::<Vec<_>>().join("; ");
    if unread.len() > NAMED {
        links.push_str(&format!("; … (+{})", unread.len() - NAMED));
    }
    Some(solidcraft_ui_text::format_with_shared_english("document.old_links_not_read", &[("links", &links)]))
}

/// Which links the failed update `e` of the links `comps` is about, each once and with the reason:
/// those it could not read (`failed`), then the others. Read from `s` as the update left it.
fn unsettled_links(s: &Session, comps: &[u64], failed: &[LinkFailure], e: EngineError) -> Vec<String> {
    let why = match e {
        // The update fails for any link of the design whose bodies can't be built, read again or not.
        EngineError::Other(_) if s.doc.links.values().any(|l| s.model.result(l.feature).is_some_and(|r| r.error.is_some())) => {
            return unread_or_broken_links(s, failed);
        }
        EngineError::BadParams { msg, .. } => msg,
        e => e.to_string(),
    };
    let rest = comps.iter().filter(|c| failed.iter().all(|f| f.component != **c));
    failed.iter().map(|f| format!("{}: {}", f.name, f.error)).chain(rest.map(|c| format!("{}: {why}", component_name(s, *c)))).collect()
}

/// The links an update could not read (`failed`), then the others whose bodies can't be built,
/// each with the reason.
fn unread_or_broken_links(s: &Session, failed: &[LinkFailure]) -> Vec<String> {
    let broken = s.doc.links.iter().filter(|(c, _)| failed.iter().all(|f| f.component != **c));
    let broken = broken.filter_map(|(c, link)| Some(format!("{}: {}", component_name(s, *c), s.model.result(link.feature)?.error.as_ref()?)));
    failed.iter().map(|f| format!("{}: {}", f.name, f.error)).chain(broken).collect()
}

fn component_name(s: &Session, id: u64) -> String {
    s.doc.components.iter().find(|c| c.id == id).map_or_else(|| id.to_string(), |c| c.name.clone())
}

/// Take the linked design's properties (`source`, its `metadata`, which Insert Design seeds a new
/// component with) into `component`. A property that still has the value the link last took
/// follows the design; one changed in this design stays, and the returned warnings name it when
/// the design's value has moved. A link that took none (made before it kept them) adds only the
/// properties the component lacks. Free properties are only added: a value set in this design
/// stays, and one the design no longer has is kept. Session::execute makes this part of the
/// command's undo step.
fn inherit_metadata(s: &mut Session, component: u64, source: &solidcraft_doc::Metadata) -> (bool, Vec<String>) {
    let Some(taken) = s.doc.links.get(&component).map(|l| l.inherited_metadata.clone()) else { return (false, Vec::new()) };
    let Some(c) = s.doc.components.iter().find(|c| c.id == component) else { return (false, Vec::new()) };
    let (name, before, before_props) = (c.name.clone(), c.metadata.clone(), c.properties.clone());
    let mut after = before.clone();
    let mut after_props = before_props.clone();
    let mut warnings = Vec::new();
    let keys: std::collections::BTreeSet<&String> = source.0.keys().chain(taken.0.keys()).filter(|k| k.as_str() != "step.properties").collect();
    // A link used to take the expression a part number is built from, and this design's parameters
    // then rebuilt the number. Nobody set that one (setting a number drops the expression), so it
    // follows the linked design.
    let expression = solidcraft_doc::metadata::PART_NUMBER_EXPRESSION;
    let built = taken.get(expression).is_some() && before.get(expression) == taken.get(expression);
    for key in keys {
        let (theirs, was) = (source.0.get(key), taken.0.get(key));
        let here = after.0.get(key);
        if here == was || (built && key == solidcraft_doc::metadata::PART_NUMBER) {
            match theirs {
                Some(value) => after.0.insert(key.clone(), value.clone()),
                None => after.0.remove(key),
            };
        } else if here != theirs && was != theirs {
            let shown = |v: Option<&Value>| v.map_or_else(|| "none".to_string(), Value::to_string);
            warnings.push(format!(
                "{name} keeps its part property `{key}` ({}), set in this design; the linked design now has {}",
                shown(here),
                shown(theirs)
            ));
        }
    }
    // Free properties are mirrored under `step.properties`. Update Links only adds the ones the
    // component lacks: a value set here stays, and a property the design no longer has is kept.
    let source_props = free_properties(source);
    if !source_props.is_empty() {
        let mut mirror: serde_json::Map<String, Value> = after.get("step.properties").and_then(Value::as_object).cloned().unwrap_or_default();
        for (key, value) in &source_props {
            mirror.entry(key.clone()).or_insert_with(|| Value::String(value.clone()));
            after_props.entry(key.clone()).or_insert_with(|| value.clone());
        }
        after.0.insert("step.properties".to_string(), Value::Object(mirror));
    }
    let changed = after != before || after_props != before_props;
    if changed || taken != *source {
        let d = s.doc_mut();
        if changed && let Some(c) = d.components.iter_mut().find(|c| c.id == component) {
            c.metadata = after;
            c.properties = after_props;
        }
        if let Some(link) = d.links.get_mut(&component) {
            link.inherited_metadata = source.clone();
        }
    }
    (changed, warnings)
}

/// The free properties a linked design's root metadata mirrors under `step.properties`.
fn free_properties(metadata: &solidcraft_doc::Metadata) -> std::collections::BTreeMap<String, String> {
    metadata
        .get("step.properties")
        .and_then(Value::as_object)
        .map(|object| object.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect())
        .unwrap_or_default()
}

pub(super) fn component_key(s: &Session, p: &Value, key: &str, cmd: &str) -> Result<u64> {
    let k = match p.get(key) {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(x)) => x.clone(),
        _ => return Err(bad(cmd, format!("`{key}` must be a component id or name"))),
    };
    s.doc.resolve_component(&k).map_err(|error| bad(cmd, error.to_string()))?.ok_or_else(|| bad(cmd, format!("no component `{k}`")))
}

/// A command's reply as JSON: they build their replies from the types their output schemas
/// describe, so the two can't drift apart.
fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// Parse a numeric `translate` placement (`[x, y, z]` or `{x, y, z}` in mm, finite and under 1e9
/// in length), shared by `component.insert_design` and `file.insert_step`.
pub(super) fn translation(v: &Value, cmd: &str) -> Result<cad_values::Vec3> {
    move3(v).filter(|t| t.is_finite() && t.len() < 1e9).ok_or_else(|| bad(cmd, "`translate` must be [x, y, z] in mm"))
}

/// Placement transform for `component.insert_design`: accepts `to_matrix` or `matrix` (row-major
/// 3x4 or 4x4, with length expressions in the translation column), or `translate`, `axis`, `angle`,
/// and `origin`.
fn placement_transform(s: &Session, p: &Value, cmd: &str) -> Result<(solidcraft_doc::Mat, Option<solidcraft_doc::ExpressedMove>)> {
    let matrix = p.get("matrix");
    let to_matrix = p.get("to_matrix");
    if matrix.is_some() && to_matrix.is_some() {
        return Err(bad(cmd, "give either to_matrix or matrix, not both"));
    }
    if let Some(key) = ["to_matrix", "matrix"].into_iter().find(|k| p.get(*k).is_some()) {
        if let Some(k) = ["translate", "axis", "angle", "origin"].into_iter().find(|k| p.get(*k).is_some()) {
            return Err(bad(cmd, format!("give either {key} or {k}, not both")));
        }
        let m = matrix.or(to_matrix).ok_or_else(|| bad(cmd, "matrix"))?;
        let (numbers, kept) = super::component::matrix::with_exprs(
            m,
            |e| crate::cmd::features::typed_value(&s.doc, e, solidcraft_doc::expr::Kind::Length).map_err(|err| err.to_string()),
            cmd,
        )?;
        let tolerance = super::component::matrix::tolerance(p, cmd)?;
        let transform = super::component::matrix::rigid(&numbers, tolerance, cmd)?;
        if !solidcraft_doc::is_placement(&transform) {
            return Err(bad(cmd, "placement transform exceeds supported numeric range"));
        }
        let expressed = if kept.iter().any(Option::is_some) {
            Some(solidcraft_doc::ExpressedMove {
                translate: kept,
                at: [transform[3][0], transform[3][1], transform[3][2]],
                frame: solidcraft_doc::IDENTITY,
                world: false,
                origin: Default::default(),
                origin_at: [0.0; 3],
                rotation: solidcraft_doc::IDENTITY,
                grounded_ok: false,
            })
        } else {
            None
        };
        return Ok((transform, expressed));
    }

    let translate = match p.get("translate") {
        None => cad_values::Vec3::ZERO,
        Some(v) => translation(v, cmd)?,
    };
    let axis = super::component::move_vector(p, "axis", cad_values::Vec3::Z, false, cmd)?;
    let angle = match p.get("angle") {
        Some(Value::String(e)) => {
            crate::cmd::features::typed_value(&s.doc, e, solidcraft_doc::expr::Kind::Angle).map_err(|e| bad(cmd, e.to_string()))?
        }
        None => 0.0,
        Some(value) => value.as_f64().ok_or_else(|| bad(cmd, "angle must be a number or angle expression"))?,
    };
    let origin = super::component::move_vector(p, "origin", cad_values::Vec3::ZERO, true, cmd)?;
    if !(translate.is_finite() && axis.is_finite() && angle.is_finite() && origin.is_finite()) {
        return Err(bad(cmd, "non-finite placement"));
    }
    if angle != 0.0 && axis.normalized().is_none() {
        return Err(bad(cmd, "rotation axis must have a finite nonzero length"));
    }
    let transform = solidcraft_doc::rigid(translate, origin, axis, angle);
    if !solidcraft_doc::is_placement(&transform) {
        return Err(bad(cmd, "placement transform exceeds supported numeric range"));
    }
    Ok((transform, None))
}

fn expected_configuration_identity(p: &Value, cmd: &str) -> Result<Option<Option<u64>>> {
    let expected_identity = match p.get("configuration_identity") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(value) => Some(Some(value.as_u64().ok_or_else(|| bad(cmd, "`configuration_identity` must be an unsigned integer or null"))?)),
    };
    if expected_identity.is_some() && p.get("configuration").is_none_or(Value::is_null) {
        return Err(bad(cmd, "`configuration_identity` requires an explicit, non-null `configuration`"));
    }
    Ok(expected_identity)
}

/// `component.insert_design`: links a design file in as a new component, or with `reuse` as one
/// more occurrence of a component already linked to that file, when there is one.
pub(super) fn insert_design(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.insert_design";
    let selection = configuration_key(p, None, cmd)?;
    // Refuse unsupported inputs even when optional session contract checking is off. Use the
    // published keys so a future supported parameter needs no separate allowlist.
    if let Some(params) = p.as_object() {
        let allowed = INSERT_DESIGN_CONTRACT.allowed_keys();
        if let Some(key) = params.keys().find(|key| !allowed.contains(*key)) {
            let key: String = key.chars().take(64).collect();
            return Err(bad(cmd, format!("unknown parameter `{key}`")));
        }
    }
    let expected_identity = expected_configuration_identity(p, cmd)?;
    let given_parameters = link_parameters(p, &std::collections::BTreeMap::new(), cmd)?;
    // The design to link: a file, or the design the caller holds in memory (one open in this
    // session that has no file yet, #16829).
    let (given, held) = match (p.get("path"), p.get("document")) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give `path` or `document`, not both")),
        (Some(path), None) => {
            let given = path.as_str().filter(|x| !x.trim().is_empty() && x.len() < 4096).ok_or_else(|| bad(cmd, "`path` is required"))?;
            (Some(given), None)
        }
        (None, Some(document)) => {
            let text = document.as_str().filter(|x| !x.trim().is_empty()).ok_or_else(|| bad(cmd, "`document` must be the design's JSON"))?;
            (None, Some(text.to_string()))
        }
        (None, None) => return Err(bad(cmd, "`path` or `document` is required")),
    };
    let importer = match given {
        Some(given) => insert_importer(s, p, given)?,
        None => None,
    };
    // A STEP, IGES, FreeCAD or Rhino file no importer plugin claims is not a design: it is
    // refused before anything reads it, naming the command that inserts it. Read as a design,
    // only the design reader's first complaint came back. `reuse` still places one more
    // occurrence of a link file.insert_step keeps to the file; without one it is refused below.
    let reuse = p.get("reuse").and_then(Value::as_bool).unwrap_or(false);
    let cad_file = given.filter(|given| importer.is_none() && solidcraft_io::is_step_path(given));
    if let Some(given) = cad_file
        && (!reuse || selection.is_some())
    {
        return Err(cad_file_refusal(given));
    }
    if held.is_some() && p.get("format").is_some_and(|f| !f.is_null()) {
        return Err(bad(cmd, "`format` applies to a file an importer plugin reads, not to `document`"));
    }
    if importer.is_some() && (selection.is_some() || !given_parameters.is_empty()) {
        return Err(bad(cmd, "`configuration` and `parameters` apply to a design; a file an importer reads has neither"));
    }
    let options = match p.get("options") {
        None | Some(Value::Null) => json!({}),
        Some(o) if o.is_object() && importer.is_some() => o.clone(),
        Some(_) if importer.is_none() => return Err(bad(cmd, "`options` applies to a file an importer plugin reads")),
        Some(_) => return Err(bad(cmd, "`options` must be an object")),
    };
    let (transform, expressed) = placement_transform(s, p, cmd)?;
    let source = match (given, held) {
        (Some(given), None) => {
            // A network or device path is judged from its text, as given, before anything reads it.
            link_refused(s.path.as_deref(), given).map_err(|e| bad(cmd, e.to_string()))?;
            let file = absolute(Path::new(given));
            if s.path.as_deref().is_some_and(|own| same_file(Path::new(own), &file)) {
                return Err(bad(cmd, "a design can't be linked into itself"));
            }
            Source::File(file)
        }
        (None, Some(text)) => {
            let name = str_(p, "name").filter(|n| !n.trim().is_empty()).unwrap_or("the design").to_string();
            Source::Session { name, text }
        }
        // One of the two is always there: the pair comes from the match above.
        (_, _) => return Err(bad(cmd, "`path` or `document` is required")),
    };
    // A design file's links must not lead back to this design, whether the definition is
    // reused or new. A source that can't be read is told of when it is imported (or reused as is).
    let mut check_incomplete = false;
    let mut preread = match (&source, &importer) {
        (Source::File(file), None) if cad_file.is_none() => match read_link(file, s.path.as_deref(), false) {
            Ok(bytes) => {
                check_incomplete = !check_link_candidate(file, s.path.as_deref(), &bytes)?;
                Some(bytes)
            }
            Err(e @ EngineError::LinkCycle { .. }) => return Err(e),
            Err(_) => None,
        },
        _ => None,
    };
    // Named selections must be resolved against the source before deciding which definition
    // to reuse. Keep the same bytes for evaluation, so the selection and bodies agree.
    let selected_bytes = match selection {
        Some(_) => Some(match preread.clone() {
            Some(bytes) => bytes,
            None => source.bytes(s.path.as_deref())?,
        }),
        None => None,
    };
    let configuration = match &selected_bytes {
        Some(bytes) => configuration_id(bytes, selection, expected_identity).map_err(|e| bad(cmd, e.to_string()))?,
        None => None,
    };
    let configuration = with_parameters(configuration, &given_parameters);
    // A design comes in as one component, as it did before links kept components, unless the
    // call asks for its components (`structure`) or for a flexible occurrence, which needs them.
    let asked_flexible = matches!(p.get("flexible"), Some(Value::Bool(true)));
    let keep = keep_param(p, if asked_flexible { tree::Keep::STRUCTURE } else { tree::Keep::ONE_COMPONENT }, cmd)?;
    let structure = keep.structure();
    if structure && importer.is_some() {
        return Err(bad(cmd, "`structure` and `flexible` keep a design's components; a file an importer plugin reads comes in as one component"));
    }
    if p.get("parent").is_some()
        && let Some(why) = kept_component_refusal(s, component_key(s, p, "parent", cmd)?)
    {
        return Err(bad(cmd, why));
    }
    if reuse {
        // A design in memory has no file to be found by: every link to a file is another design.
        let existing = match &source {
            Source::File(file) => {
                let target = link_target(file);
                s.doc.links.iter().find_map(|(&id, link)| {
                    if selected_configuration(link) != configuration {
                        return None;
                    }
                    let stored = link_target(&resolve(s.path.as_deref(), &link.path));
                    (same_link_target(s.path.as_deref(), &stored, &target)
                        && link.importer.as_ref().map(|i| (&i.format, linked_options(&i.options)))
                            == importer.as_ref().map(|i| (&i.id, linked_options(&options))))
                    .then_some((id, stored))
                })
            }
            Source::Session { .. } => None,
        };
        if let Some((component, stored)) = existing {
            let parent = if p.get("parent").is_some() { component_key(s, p, "parent", cmd)? } else { s.active_component };
            // Reuse the definition, not another placement's captured or pending move.
            // Insert Design places from the parent origin whether the link is new or reused.
            let occurrence = s.doc_mut().add_occurrence(component, parent, transform)?;
            if let Some(expressed) = expressed
                && let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.id == occurrence)
            {
                o.expressed_moves.push(expressed);
            }
            // The link keeps its design as it does: how this call asks for it changes nothing
            // of that, and says so.
            let keeps = s.doc.links.get(&component).is_some_and(|link| link.tree.is_some());
            let mut warnings: Vec<String> = Vec::new();
            if let Some(asked) = p.get("structure").and_then(Value::as_bool).filter(|asked| *asked != keeps) {
                let (how, other) =
                    if keeps { ("with its components kept", "in one component") } else { ("in one component", "with its components kept") };
                warnings.push(format!(
                    "the design is linked {how} already, and this occurrence is one more of that link: `structure: {asked}` ({other}) is not applied (component.link_mode changes a link)"
                ));
            }
            // The new occurrence is rigid unless asked for flexible: then it gets the design's
            // joints for itself, which the link reads its design again for.
            let mut joints = None;
            if keep.flexible == Some(true) {
                let link = s.doc.links.get(&component).cloned().filter(|link| link.tree.is_some());
                let link = link.ok_or_else(|| bad(cmd, "`flexible` needs the design's components, and the link to that design keeps it in one component (component.link_mode with `structure: true` changes that)"))?;
                // Its joints are read from the design again, which takes the whole link to that
                // reading: a design changed since the link last read it would change every other
                // occurrence of it too, which only Update Links does.
                let file = resolve(s.path.as_deref(), &link.path);
                let bytes = read_link(&file, s.path.as_deref(), false)?;
                let now = FileDigests::of(&bytes, false);
                if link.file_sha256.as_deref().is_some_and(|kept| !now.matches_with_bytes(kept, &bytes)) {
                    return Err(bad(
                        cmd,
                        "the linked design has changed since this design last read it: Update Links (component.update_links) first, then insert the flexible occurrence",
                    ));
                }
                let mine = tree::Keep { structure: true, flexible: Some(true), occurrence: Some(occurrence) };
                let (_, _, told, kept) = take_design(s, component, &link, &resolve(s.path.as_deref(), &link.path), configuration, mine, false, cmd)?;
                warnings.extend(told);
                joints = (kept.joints > 0 && flexible_occurrences(s, component).contains(&occurrence)).then_some(kept.joints);
                super::joints::resolve(s);
            }
            let result = reply(
                cmd,
                InsertDesignResult {
                    inserted: DesignInserted::Reused { occurrence, component, joints, warnings },
                    angle_note: radians_note(p),
                    param_warnings: Vec::new(),
                },
            )?;
            if importer.is_some() {
                // Update Links checks the stored spelling, which may differ from
                // the one the caller selected on a case-insensitive file system.
                s.plugin_state.linked_files.insert(stored);
            }
            return Ok(result);
        }
    }
    if let Some(given) = cad_file {
        return Err(cad_file_refusal(given));
    }
    let bytes = match selected_bytes.or_else(|| preread.take()) {
        Some(bytes) => bytes,
        None => match (&importer, source.file()) {
            (Some(_), Some(file)) => read_link(file, s.path.as_deref(), true)?,
            _ => source.bytes(s.path.as_deref())?,
        },
    };
    // An importer's file is read by the plugin, which writes the design the bodies come from; the
    // link keeps what the file's own bytes were, so a changed file is told from an unchanged one.
    let (record, produced) = match &importer {
        Some(importer) => {
            let file = source.file().ok_or_else(|| bad(cmd, "an importer reads a file, not a `document`"))?;
            // The caller named this file: Update Links may read it again in this session.
            s.plugin_state.linked_files.insert(link_target(file));
            let made = crate::plugin::import_design_bytes(s, importer, &file.to_string_lossy(), &options)?;
            // The plugin read the file itself: what it read is what the link's digest says.
            let again = read_link(file, s.path.as_deref(), true)?;
            if DesignLink::file_digest(&again) != DesignLink::file_digest(&bytes) {
                return Err(bad(cmd, format!("{}: the file changed while it was being read; insert it again", file.display())));
            }
            let record = solidcraft_doc::LinkImporter {
                format: importer.id.clone(),
                plugin: Some(importer.plugin_id.clone()),
                version: Some(made.version),
                options: linked_options(&options).clone(),
            };
            (Some(record), Some((made.design, made.notes)))
        }
        None => (None, None),
    };
    let design_bytes = produced.as_ref().map_or(bytes.as_slice(), |(design, _)| design.as_slice());
    let mut taken = design_bodies(&source, design_bytes, configuration, s.validation(), structure, keep.flexible == Some(true))?;
    // A design with more components than a link keeps comes in as one component, as every
    // design did before links kept components, unless the call asks for them by name.
    let mut too_large = false;
    if structure && p.get("structure").is_none() && tree::too_large(&taken.1) {
        taken = design_bodies(&source, design_bytes, configuration, s.validation(), false, false)?;
        too_large = true;
    }
    let (keep, structure) = if too_large { (tree::Keep { structure: false, flexible: None, occurrence: None }, false) } else { (keep, structure) };
    let (
        (design_name, mut sf, faces, metadata, properties, meshes, repair_notes),
        source_tree,
        LinkedImages { images, warnings: image_warnings, .. },
    ) = taken;
    if let Some((_, notes)) = produced {
        sf.warnings.extend(notes);
    }
    sf.warnings.extend(repair_notes);
    sf.warnings.extend(image_warnings);
    if check_incomplete {
        let shown = source.file().and_then(|f| f.file_name()).and_then(|n| n.to_str()).unwrap_or("the design");
        sf.warnings.push(solidcraft_ui_text::format_with_shared_english("document.link_check_incomplete", &[("name", shown)]));
    }
    let read = FileDigests::of(&bytes, importer.is_some()).current().to_string();
    // Named as asked, else after the file it comes from (a copy of `A.sc` saved as `B.sc` is
    // "B"), as Extract names its new file's design; the name stored in the design only when
    // there is no file (one held in memory).
    let name = str_(p, "name")
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .or_else(|| source.file().and_then(crate::cmd::file::import::file_stem_name))
        .unwrap_or(design_name);
    let mut create = json!({"name": name, "activate": false});
    // Clipboard insertion uses reuse even for the first paste, which must stay movable.
    if p.get("reuse").and_then(Value::as_bool).unwrap_or(false) {
        create["grounded"] = json!(false);
    }
    if let Some(parent) = p.get("parent") {
        create["parent"] = parent.clone();
    }
    let made = super::component::new_component(s, &create)?;
    let comp = made["component"].as_u64().ok_or_else(|| bad(cmd, "the component was not created"))?;
    let occ = made["occurrence"].as_u64();
    // Seed only a new definition: reused links keep any locally edited part properties.
    if let Some(c) = s.doc_mut().components.iter_mut().find(|c| c.id == comp) {
        c.metadata = metadata.clone();
        c.properties = free_properties(&metadata);
    }
    let source_names = sf.body_names.clone();
    // A suppressed or rolled-back feature's body is not in the model, but the design still keeps
    // the component and frame of its name: number the new bodies past such a name (#30982). The
    // link keeps the file's own names (`source_names`), which Update Links matches bodies by.
    // A link that keeps the design's components also writes such a record for each of its
    // bodies, which would move an older body of the same name that has none.
    let held = if structure { stored_body_names(&s.doc) } else { Default::default() };
    super::file::import::avoid_stale_body_names(s, &sf.kind, Some(&sf.import), &[], &held, &mut sf.body_names);
    // The names the solid bodies will have, which the mesh bodies' names must be numbered past.
    let solid_names: Vec<String> = match &sf.kind {
        FeatureKind::Import { skip, .. } if !meshes.is_empty() => {
            solidcraft_doc::import_body_names(&s.model.state(), &sf.body_names, &sf.import, skip).into_iter().flatten().collect()
        }
        _ => Vec::new(),
    };
    let id = s.doc_mut().add_feature(sf.kind, Some(&name))?;
    if let Some(f) = s.doc_mut().feature_mut(id) {
        f.component = comp;
        f.body_names = sf.body_names;
        f.link_faces = faces.into();
    }
    let mesh_feature = add_link_meshes(s, comp, &name, &source.mesh_file(), meshes)?;
    if let Some(mesh) = mesh_feature {
        number_new_link_meshes(s, mesh, &solid_names, &held);
    }
    if let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| Some(o.id) == occ) {
        o.transform = transform;
        if let Some(expressed) = expressed {
            o.expressed_moves.push(expressed);
        }
    }
    // A design in memory has no file: the link names none, and keeps the bodies it brought in.
    let (path, link_path) = match &source {
        Source::File(file) => (stored(s.path.as_deref(), file), file.to_string_lossy().into_owned()),
        Source::Session { .. } => (String::new(), String::new()),
    };
    // A link that keeps the design's structure says so from the start, also while the design
    // has no components yet: it takes them up when the design gets some.
    let link = DesignLink {
        path: link_path,
        feature: id,
        configuration: configuration.and_then(|c| c.row),
        configuration_identity: configuration.and_then(|c| c.identity),
        parameters: parameters_map(configuration),
        inherited: Vec::new(),
        source_names,
        inherited_metadata: metadata,
        file_sha256: Some(read),
        step_names: None,
        importer: record,
        canvases: None,
        tree: structure.then(solidcraft_doc::LinkTree::default),
    };
    s.doc_mut().links.insert(comp, link);
    s.refresh();
    if let Some(e) = s.model.result(id).and_then(|r| r.error.clone()) {
        return Err(EngineError::Other(e));
    }
    let mut warnings = sf.warnings;
    if too_large {
        warnings.push(format!(
            "{name}: the linked design has more components than a link keeps, so all its bodies are in this one component (`structure: false`)"
        ));
    }
    // The design's own components, as components inside the new one.
    let kept = if structure { tree::sync(s, comp, id, &source_tree, keep, None, &mut warnings)? } else { tree::Synced::default() };
    if keep.flexible == Some(true) && flexible_occurrences(s, comp).is_empty() {
        warnings.push("the linked design has no joints to carry: the occurrence is rigid".to_string());
    }
    inherit_properties(s, comp, &properties)?;
    if source_tree.is_empty() {
        hide_hidden_sources(s, id, &properties);
    } else {
        hide_hidden_source_placements(s, comp, id, &properties, &source_tree.hidden, None);
    }
    let on_faces = images_on_faces(&images);
    let brought = add_design_images(s, comp, &name, images)?;
    if let Some(kept) = s.doc_mut().links.get_mut(&comp) {
        kept.canvases = Some(brought);
    }
    let mut attached = (*s.doc).clone();
    if attach_design_images(s, &mut attached, comp, &on_faces) {
        s.set_doc(attached);
    }
    s.refresh();
    let st = s.model.state();
    let bodies: Vec<String> = st.bodies.iter().filter(|b| b.feature == id || Some(b.feature) == mesh_feature).map(|b| b.name.clone()).collect();
    let inserted = DesignInserted::New {
        component: comp,
        occurrence: occ,
        name,
        feature: id,
        path,
        created_bodies: bodies.clone(),
        bodies,
        warnings,
        subcomponents: (kept.components > 0).then_some(kept.components),
        joints: (kept.joints > 0).then_some(kept.joints),
    };
    reply(cmd, InsertDesignResult { inserted, angle_note: radians_note(p), param_warnings: Vec::new() })
}

/// `component.insert_design`'s note when `angle` is a plain nonzero number: other commands
/// (joints, patterns, `joint.drive`) read a plain angle as degrees, this one as radians.
fn radians_note(p: &Value) -> Option<String> {
    let value = match p.get("angle") {
        Some(Value::Number(n)) => n.as_f64()?,
        _ => return None,
    };
    if value == 0.0 || !value.is_finite() {
        return None;
    }
    let degrees = (value.to_degrees() * 1e4).round() / 1e4;
    Some(format!("angle {value} was read as radians ({degrees} deg): write \"{value} deg\" for degrees"))
}

/// The importer plugin that reads the file `component.insert_design` is given: the one `format`
/// names, or else the one that claims the file's extension when it is not a design's. `None`: it
/// is read as a design.
pub(super) fn insert_importer(s: &Session, p: &Value, given: &str) -> Result<Option<crate::plugin::Importer>> {
    let format = str_(p, "format");
    if format.is_none() && solidcraft_io::is_design_path(given) {
        return Ok(None);
    }
    crate::plugin::importer_for(s, given, format)
}

/// Why `component.insert_design` does not take `given`, a STEP, IGES, FreeCAD or Rhino file that
/// no importer plugin claims: SolidCraft reads it itself, through `file.insert_step`.
fn cad_file_refusal(given: &str) -> EngineError {
    let name = Path::new(given).file_name().map_or_else(|| given.to_string(), |n| n.to_string_lossy().into_owned());
    let kind = if solidcraft_io::is_iges_path(given) {
        "an IGES file".to_string()
    } else if solidcraft_io::is_step_file_path(given) {
        "a STEP file".to_string()
    } else {
        let extension = Path::new(given).extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
        format!("a .{extension} CAD file")
    };
    bad(
        "component.insert_design",
        format!(
            "{name} is {kind}: component.insert_design links a design (.sc, .json) or a file an installed importer plugin reads; insert it with file.insert_step, which takes `name` and `matrix` too"
        ),
    )
}

/// The options a link keeps: none (null) when an importer was given none.
pub(super) fn linked_options(options: &Value) -> &Value {
    if options.as_object().is_some_and(|o| o.is_empty()) { &Value::Null } else { options }
}

/// Why component `component` can't be changed here, or anything put into it: it is one a link
/// keeps for a component of its linked design, which that design decides. `None` for any other.
pub(crate) fn kept_component_refusal(s: &Session, component: u64) -> Option<String> {
    let top = s.doc.link_keeping_component(component)?;
    let name = |id: u64| s.doc.components.iter().find(|c| c.id == id).map(|c| c.name.clone()).unwrap_or_default();
    Some(format!(
        "{} is a component of the linked subassembly {}: change it in that design (Open Linked Design), or use Break Link (component.break_link) first",
        name(component),
        name(top)
    ))
}

/// Why the feature called `feature` can't be made in component `component`, in the words
/// [`kept_changed`] refuses it with once made: the component is one a link keeps. Lets a command
/// refuse before it makes and evaluates the feature. `None` for any other component.
pub(crate) fn kept_feature_refusal(s: &Session, feature: &str, component: u64) -> Option<String> {
    let top = s.doc.link_keeping_component(component)?;
    let name = |id: u64| s.doc.components.iter().find(|c| c.id == id).map(|c| c.name.clone()).unwrap_or_default();
    Some(format!(
        "{feature} would be in {}, a component of the linked subassembly {}: change it in that design (Open Linked Design), or use Break Link (component.break_link) first",
        name(component),
        name(top)
    ))
}

/// What a command put inside what a link keeps for its linked design, as the words to refuse it
/// with: a feature in a component the link keeps (a sketch moved there, a body copied there, a
/// part activated by a sketch on its face), a body taken from or given to one, or a component
/// made inside one. `before` is the design as the command found it: what was there already is
/// not the command's doing. `None` when there is nothing, which is every command in a design
/// without linked subassemblies at the cost of one look at its links.
///
/// Asked once, after a command has run, so that no way into a kept component needs a check of
/// its own: Update Links removes a component the linked design no longer has, and with it what
/// is in it.
pub(crate) fn kept_changed(before: &solidcraft_doc::Document, after: &solidcraft_doc::Document) -> Option<String> {
    use std::collections::HashMap;
    let kept: HashMap<u64, u64> = after
        .links
        .iter()
        .filter_map(|(top, link)| Some((*top, link.tree.as_ref()?)))
        .flat_map(|(top, tree)| tree.components.values().map(move |c| (*c, top)))
        .collect();
    if kept.is_empty() {
        return None;
    }
    let name = |id: u64| after.components.iter().find(|c| c.id == id).map(|c| c.name.clone()).unwrap_or_default();
    let refusal = |what: String, component: u64| {
        let top = kept.get(&component).copied().unwrap_or_default();
        format!(
            "{what} {}, a component of the linked subassembly {}: change it in that design (Open Linked Design), or use Break Link (component.break_link) first",
            name(component),
            name(top)
        )
    };
    let was: HashMap<u64, &solidcraft_doc::Feature> = before.features.iter().map(|f| (f.id, f)).collect();
    for f in &after.features {
        let old = was.get(&f.id).copied();
        let new = old.map(|old| old.component) != Some(f.component);
        if new && kept.contains_key(&f.component) {
            return Some(refusal(format!("{} would be in", f.name), f.component));
        }
        if let FeatureKind::BodyTransfer { bodies, from, to, .. } = &f.kind {
            // A transfer that was there, moving the same bodies between the same components, is
            // not the command's doing. One the command made is, and so is one it gave other
            // bodies or another component (`timeline.edit`).
            let same = match old.map(|old| &old.kind) {
                Some(FeatureKind::BodyTransfer { bodies: b, from: f0, to: t0, .. }) => b == bodies && f0 == from && t0 == to,
                _ => false,
            };
            if !same && let Some(component) = [*from, *to].into_iter().find(|c| kept.contains_key(c)) {
                return Some(refusal("a body would be moved out of or into".to_string(), component));
            }
        }
    }
    let parents: HashMap<u64, u64> = before.components.iter().map(|c| (c.id, c.parent)).collect();
    for c in after.components.iter().filter(|c| kept.contains_key(&c.parent) && !kept.contains_key(&c.id)) {
        if parents.get(&c.id) != Some(&c.parent) {
            return Some(refusal(format!("{} would be inside", c.name), c.parent));
        }
    }
    None
}

/// Why occurrence `occurrence` can't be copied, grounded or moved on its own: it is one a link
/// keeps for an occurrence of its linked design. `None` for any other.
pub(crate) fn kept_occurrence_refusal(s: &Session, occurrence: u64) -> Option<String> {
    let top = s.doc.link_keeping_occurrence(occurrence)?;
    let top = s.doc.components.iter().find(|c| c.id == top).map(|c| c.name.clone()).unwrap_or_default();
    let name = s.doc.occurrences.iter().find(|o| o.id == occurrence).map(|o| o.name.clone()).unwrap_or_default();
    Some(format!(
        "{name} is inside the linked subassembly {top}, which places it: change it in that design (Open Linked Design), or use Break Link (component.break_link) first"
    ))
}

/// What a refused command wanted of a linked subassembly's own joint ([`linked_joint_refusal`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkedJointAsk {
    /// Its limits or its definition changed.
    Change,
    /// The joint gone.
    Delete,
}

/// Why joint `joint` can't be deleted or changed here: a flexible occurrence of a linked
/// subassembly has it from its linked design. `None` for any other joint.
///
/// The way out it names is the one that does what was asked (#31970): a change is made in the
/// linked design and brought back with Update Links. Making the occurrence rigid takes that
/// occurrence's joints out of this assembly, so it is offered only to a delete, and says so.
pub(crate) fn linked_joint_refusal(s: &Session, joint: u64, ask: LinkedJointAsk) -> Option<String> {
    let (top, _) = s
        .doc
        .links
        .iter()
        .find(|(_, link)| link.tree.as_ref().is_some_and(|tree| tree.flexible.values().any(|joints| joints.values().any(|j| *j == joint))))?;
    let top = s.doc.components.iter().find(|c| c.id == *top).map(|c| c.name.clone()).unwrap_or_default();
    let name = s.doc.assembly.joints.iter().find(|j| j.id == joint).map(|j| j.name.clone()).unwrap_or_default();
    Some(match ask {
        LinkedJointAsk::Change => {
            format!(
                "joint {name} is the linked subassembly {top}'s own: change it in that design (Open Linked Design), then use Update Links (component.update_links)"
            )
        }
        LinkedJointAsk::Delete => format!(
            "joint {name} is the linked subassembly {top}'s own: delete it in that design (Open Linked Design), then use Update Links (component.update_links); \
             or make the occurrence rigid (component.link_mode), which takes that occurrence's joints from the linked design out of this assembly"
        ),
    })
}

/// Why a motion link between joints `a` and `b` can't be made, changed or deleted here: both
/// are joints one flexible occurrence of a linked subassembly has from its linked design, which
/// couples them or leaves them free. `None` for any other pair.
pub(crate) fn linked_coupling_refusal(s: &Session, a: u64, b: u64) -> Option<String> {
    let own = |joints: &std::collections::BTreeMap<u64, u64>| joints.values().any(|j| *j == a) && joints.values().any(|j| *j == b);
    let (top, _) = s.doc.links.iter().find(|(_, link)| link.tree.as_ref().is_some_and(|tree| tree.flexible.values().any(own)))?;
    let top = s.doc.components.iter().find(|c| c.id == *top).map(|c| c.name.clone()).unwrap_or_default();
    Some(format!(
        "both joints are the linked subassembly {top}'s own, in one occurrence of it: that design says how they move together. Change it there, then use Update Links"
    ))
}

/// Why the components in `subtree` can't go to a design file of their own: a flexible occurrence
/// of a linked subassembly is inside them, whose joints and pose would not go along. `None`
/// otherwise.
pub(super) fn flexible_inside_refusal(s: &Session, subtree: &std::collections::BTreeSet<u64>) -> Option<String> {
    let flexible: std::collections::BTreeSet<u64> =
        s.doc.links.values().filter_map(|link| link.tree.as_ref()).flat_map(|tree| tree.flexible.keys().copied()).collect();
    let inside = s.doc.occurrences.iter().find(|o| flexible.contains(&o.id) && subtree.contains(&o.parent))?;
    Some(format!(
        "{} is a flexible occurrence of a linked subassembly: make it rigid (component.link_mode) first, since its joints and its pose stay in this design",
        inside.name
    ))
}

/// The linked design's canvases and decals ([`design_images`]) added to its component `comp`, so
/// its images come into the assembly on its bodies. Each gets an id of this design and keeps its
/// name, or takes `<name> (<component>)` when this design already has an image so named. Returns
/// what was added, as (the image's id in the linked design, its id here), which the link keeps
/// ([`DesignLink::canvases`]).
fn add_design_images(s: &mut Session, comp: u64, component: &str, images: Vec<LinkedImage>) -> Result<Vec<(ObjectId, ObjectId)>> {
    let mut brought = Vec::with_capacity(images.len());
    for LinkedImage { canvas: mut image, .. } in images {
        let doc = s.doc_mut();
        let from = image.id;
        image.id = doc.new_object_id()?;
        image.component = comp;
        brought.push((from, image.id));
        image.name = free_image_name(doc, image.id, image.name, component);
        doc.canvases.push(image);
    }
    Ok(brought)
}

/// `name` for image `id`, or `<name> (<component>)` when another image of the design has it.
fn free_image_name(doc: &Document, id: ObjectId, name: String, component: &str) -> String {
    let taken = |n: &str| doc.canvases.iter().any(|c| c.id != id && c.name == n);
    if !taken(&name) {
        return name;
    }
    let base = format!("{name} ({component})");
    (1..=doc.canvases.len().saturating_add(1)).map(|n| if n == 1 { base.clone() } else { format!("{base} {n}") }).find(|n| !taken(n)).unwrap_or(base)
}

/// The images among `images` that are attached to a face of the linked design, by id there.
fn images_on_faces(images: &[LinkedImage]) -> ImagesOnFaces {
    images.iter().filter_map(|image| Some((image.canvas.id, image.face.clone()?))).collect()
}

/// The images a linked design has on faces, by their ids in that design.
type ImagesOnFaces = Vec<(ObjectId, solidcraft_doc::canvas::LinkedCanvasFace)>;

/// The bodies linked Import `feature` makes, for the images on their faces, also while the
/// feature is suppressed, as a configuration that leaves the part out has it: the model has no
/// bodies of it then, so the feature is evaluated alone.
fn bodies_under_images(s: &Session, doc: &Document, feature: u64) -> Option<std::sync::Arc<solidcraft_doc::ModelState>> {
    if !doc.feature(feature)?.suppressed {
        return s.model.result(feature).map(|r| r.state.clone());
    }
    let mut alone = doc.clone();
    alone.marker = None;
    alone.features.retain(|f| f.id == feature);
    alone.feature_mut(feature)?.suppressed = false;
    let mut model = solidcraft_doc::Model::default();
    model.evaluate(&alone);
    Some(model.state())
}

/// [`bodies_under_images`] when an image is on one of them, else the model as it is.
fn bodies_to_rebind(s: &Session, feature: u64) -> Option<std::sync::Arc<solidcraft_doc::ModelState>> {
    if s.doc.has_canvas_on_linked_face(feature) { bodies_under_images(s, &s.doc, feature) } else { s.model.result(feature).map(|r| r.state.clone()) }
}

/// Attaches to their faces, in `doc`, the images link `comp` brought that the linked design has
/// on faces (`on_faces`), once the model has the link's bodies: such an image is part of its
/// body's look, so it goes when the body does and follows its face. An image already attached
/// stays so, unless its face is gone. Returns whether it attached any.
fn attach_design_images(s: &Session, doc: &mut Document, comp: u64, on_faces: &ImagesOnFaces) -> bool {
    if on_faces.is_empty() {
        return false;
    }
    let Some(link) = doc.links.get(&comp) else { return false };
    let feature = link.feature;
    let brought = link.canvases.clone().unwrap_or_default();
    let Some(state) = bodies_under_images(s, doc, feature) else { return false };
    let (vals, _) = doc.param_values();
    let mut attached = false;
    for (source, face) in on_faces {
        let Some((_, here)) = brought.iter().find(|(from, _)| from == source) else { continue };
        let Some(canvas) = doc.canvases.iter().find(|c| c.id == *here && c.component == comp) else { continue };
        if !matches!(canvas.plane, solidcraft_doc::PlaneRef::Custom { .. }) && doc.canvas_plane_local(&vals, canvas, &state).is_ok() {
            continue;
        }
        attached |= doc.attach_linked_canvas(*here, face, feature, &state);
    }
    attached
}

/// Whether image `here` of link `comp` stays while its design has no place for it
/// ([`LinkedImages::unplaced`]): attached to a face, it is not shown until its body is back, then
/// as it was here. On a fixed plane it would show without its body. One deleted here stays deleted.
fn waits_for_its_face(doc: &Document, comp: u64, here: ObjectId) -> bool {
    doc.canvases.iter().find(|c| c.id == here && c.component == comp).is_none_or(|c| !matches!(c.plane, solidcraft_doc::PlaneRef::Custom { .. }))
}

/// The linked design's canvases and decals ([`design_images`]) made the component's own again, as
/// Update Links reads the design: the ones the design gained are added ([`add_design_images`]) and
/// the ones it no longer has are taken away. One that shows another picture now is the design's
/// image again, name and place included, and stays hidden or locked as it is here: a design made
/// again by a script can give a new image the id an old one had. Only the images this link brought
/// go with it ([`DesignLink::canvases`]), and only while they are still the component's, so a
/// canvas added to the component by hand stays; a link that records none leaves every canvas as it
/// is. Returns whether the component's images changed, with what could not be carried as it is.
fn reconcile_design_images(s: &mut Session, comp: u64, component: &str, images: LinkedImages) -> Result<(bool, Vec<String>)> {
    let LinkedImages { images, unplaced, warnings } = images;
    let Some(brought) = s.doc.links.get(&comp).and_then(|link| link.canvases.clone()) else {
        return Ok((false, warnings));
    };
    let now: std::collections::BTreeSet<ObjectId> = images.iter().map(|image| image.canvas.id).collect();
    // What the link brought and the design still has keeps its place; the rest leaves with the
    // design.
    let (mut next, gone): (Vec<(ObjectId, ObjectId)>, Vec<(ObjectId, ObjectId)>) = brought
        .iter()
        .copied()
        .partition(|(source, here)| now.contains(source) || (unplaced.contains(source) && waits_for_its_face(&s.doc, comp, *here)));
    let mut changed = false;
    if !gone.is_empty() {
        let doc = s.doc_mut();
        let before = doc.canvases.len();
        doc.canvases.retain(|c| !(gone.iter().any(|(_, here)| *here == c.id) && c.component == comp));
        changed = doc.canvases.len() != before;
    }
    let (kept, fresh): (Vec<LinkedImage>, Vec<LinkedImage>) =
        images.into_iter().partition(|image| brought.iter().any(|(source, _)| *source == image.canvas.id));
    for LinkedImage { canvas: mut image, .. } in kept {
        let Some((_, here)) = brought.iter().find(|(source, _)| *source == image.id) else { continue };
        let Some(at) = s.doc.canvases.iter().position(|c| c.id == *here && c.component == comp) else { continue };
        let old = &s.doc.canvases[at];
        if (&old.format, &old.data, old.pixels, laid_flat(old)) == (&image.format, &image.data, image.pixels, laid_flat(&image)) {
            continue;
        }
        (image.id, image.component, image.visible, image.locked) = (old.id, comp, old.visible, old.locked);
        image.name = free_image_name(&s.doc, image.id, image.name, component);
        s.doc_mut().canvases[at] = image;
        changed = true;
    }
    if !fresh.is_empty() {
        let added = add_design_images(s, comp, component, fresh)?;
        changed = changed || !added.is_empty();
        next.extend(added);
    }
    if let Some(link) = s.doc_mut().links.get_mut(&comp) {
        link.canvases = Some(next);
    }
    Ok((changed, warnings))
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct UpdateSourceKey {
    canonical: PathBuf,
    configuration: Option<SelectedConfiguration>,
    step_names: Option<String>,
    step_mode: StepImportMode,
    /// Whether the link keeps the design's components, and whether any of its occurrences is
    /// flexible: the bodies read depend on both.
    structure: bool,
    joints: bool,
}

#[derive(Clone)]
struct EvaluatedLink {
    kind: FeatureKind,
    body_names: Vec<String>,
    warnings: Vec<String>,
    repair_notes: Vec<String>,
    /// Held alive until `s.refresh()` so timeline evaluation reuses the parsed STEP import.
    import: std::sync::Arc<solidcraft_kernel::StepImport>,
    faces: Vec<Vec<String>>,
    metadata: solidcraft_doc::Metadata,
    properties: Vec<SourceProperties>,
    meshes: Vec<MeshData>,
    /// The design's components and occurrences as the feature keeps them, for a link that keeps
    /// them; empty for a link that keeps the design in one component.
    source: tree::SourceTree,
    /// The design's canvases and decals as this read found them ([`design_images`]), with what
    /// could not be carried as it is.
    images: LinkedImages,
    /// The design, or one it links, has a failing feature (`allow_failing_features`): the link
    /// keeps no digest of the file, which would stand for these bodies in a later update or a
    /// save without linked bodies.
    failing: bool,
}

impl EvaluatedLink {
    fn from_linked(linked: Linked, failing: bool) -> Self {
        let (_, sf, faces, metadata, properties, meshes, repair_notes) = linked;
        Self {
            kind: sf.kind,
            body_names: sf.body_names,
            warnings: sf.warnings,
            repair_notes,
            import: sf.import,
            faces,
            metadata,
            properties,
            meshes,
            source: tree::SourceTree::default(),
            images: LinkedImages::default(),
            failing,
        }
    }

    fn with_source(mut self, source: tree::SourceTree) -> Self {
        self.source = source;
        self
    }

    fn with_images(mut self, images: LinkedImages) -> Self {
        self.images = images;
        self
    }
}

enum TargetLink {
    SessionOnly {
        cname: String,
    },
    Failed {
        comp: u64,
        cname: String,
        error: String,
    },
    Kicad {
        comp: u64,
        cname: String,
        link: DesignLink,
        importer: solidcraft_doc::LinkImporter,
    },
    Importer {
        comp: u64,
        cname: String,
        link: DesignLink,
        old: ImportSource,
        file: PathBuf,
        before: Option<std::sync::Arc<solidcraft_doc::ModelState>>,
    },
    Native {
        comp: u64,
        cname: String,
        link: DesignLink,
        old: ImportSource,
        file: PathBuf,
        canonical: PathBuf,
        step_mode: StepImportMode,
        before: Option<std::sync::Arc<solidcraft_doc::ModelState>>,
    },
}

enum PostRefreshEntry {
    Done { cname: String, updated: bool },
    Inherit { comp: u64, cname: String, properties: Vec<SourceProperties>, changed: bool },
}

struct EvalJob {
    key: UpdateSourceKey,
    display_name: String,
    slot: usize,
    file: PathBuf,
    bytes: std::sync::Arc<Vec<u8>>,
    configuration: Option<SelectedConfiguration>,
    step_names: Option<String>,
    step_mode: StepImportMode,
    structure: bool,
    joints: bool,
}

/// A linked STEP import read anew whose components and placements are to follow its file.
struct StepSync {
    slot: usize,
    comp: u64,
    feature: u64,
    old: super::file::import::OldStep,
    import: std::sync::Arc<solidcraft_kernel::StepImport>,
    selected: bool,
}

struct ApplyContext<'a> {
    s: &'a mut Session,
    link_warnings: &'a mut [Vec<String>],
    kept_imports: &'a mut Vec<std::sync::Arc<solidcraft_kernel::StepImport>>,
    rebind_queue: &'a mut Vec<(usize, u64, Option<std::sync::Arc<solidcraft_doc::ModelState>>)>,
    /// The links whose design has images on faces, to attach once the model has their bodies.
    image_queue: &'a mut Vec<(u64, ImagesOnFaces)>,
    /// The bodies the linked designs renamed ([`RealignedBodies::renamed`]), as (link's slot,
    /// Import feature, renames): renamed here once the refresh has them.
    rename_queue: &'a mut Vec<(usize, u64, Vec<(usize, String)>)>,
    tie_queue: &'a mut Vec<(usize, String, Vec<TieNumberedJointSide>)>,
    /// The features on a face the update changed, as (link's slot, feature, its name, what to say):
    /// said once the model is built, unless the feature fails and says why itself (#39268).
    face_queue: &'a mut Vec<(usize, u64, String, String)>,
    realigned_features: &'a mut std::collections::HashSet<u64>,
    post_entries: &'a mut Vec<PostRefreshEntry>,
    read_components: &'a mut Vec<u64>,
    needs_first_refresh: &'a mut bool,
    step_queue: &'a mut Vec<StepSync>,
    /// STEP parts keep the reading of units they were saved with: what the user did not ask for
    /// (a design opening, the refresh of changed links) resizes nothing.
    keep_units: bool,
    /// Links whose bodies changed and whose design's components are kept: their placements are
    /// synced once the refresh has the new bodies.
    tree_queue: &'a mut Vec<(usize, u64, u64, tree::SourceTree, tree::Keep, Option<std::sync::Arc<solidcraft_doc::ModelState>>)>,
}

fn link_threads_for(sources: &[SourceProperties]) -> Vec<Vec<solidcraft_doc::ThreadInfo>> {
    if sources.iter().any(|source| !source.threads.is_empty()) { sources.iter().map(|source| source.threads.clone()).collect() } else { Vec::new() }
}

fn apply_link_threads(s: &mut Session, feature: u64, sources: &[SourceProperties]) -> bool {
    let threads = link_threads_for(sources);
    if s.doc.feature(feature).is_some_and(|f| f.link_threads != threads) {
        if let Some(f) = s.doc_mut().feature_mut(feature) {
            f.link_threads = threads;
        }
        true
    } else {
        false
    }
}

fn eval_job_sequential(job: &EvalJob, validation: solidcraft_kernel::Validation) -> std::result::Result<EvaluatedLink, String> {
    let probe = DesignLink {
        configuration: job.configuration.and_then(|c| c.row),
        configuration_identity: job.configuration.and_then(|c| c.identity),
        parameters: parameters_map(job.configuration),
        step_names: job.step_names.clone(),
        ..Default::default()
    };
    source_bodies(&job.file, &job.bytes, &probe, job.step_mode, validation, job.structure, job.joints)
        .map(|((_, sf, faces, metadata, properties, meshes, repair_notes), source, images, failing)| EvaluatedLink {
            kind: sf.kind,
            body_names: sf.body_names,
            warnings: sf.warnings,
            repair_notes,
            import: sf.import,
            faces,
            metadata,
            properties,
            meshes,
            source,
            images,
            failing,
        })
        .map_err(|e| e.to_string())
}

fn apply_evaluated_link(
    ctx: &mut ApplyContext<'_>,
    slot: usize,
    comp: u64,
    cname: String,
    link: &DesignLink,
    old: &ImportSource,
    file: &Path,
    before: Option<std::sync::Arc<solidcraft_doc::ModelState>>,
    eval: EvaluatedLink,
    keep: tree::Keep,
) -> Result<()> {
    // The model before the link's bodies are replaced: a joint that stays where it is when the
    // link starts to keep components was found on these bodies ([`tree::sync`]).
    let as_it_was = keep.structure().then(|| ctx.s.model.state());
    let import = eval.import.clone();
    ctx.kept_imports.push(eval.import);
    ctx.link_warnings[slot].extend(eval.warnings);
    ctx.link_warnings[slot].extend(eval.repair_notes);
    // The design's canvases and decals follow it, as its bodies do.
    let on_faces = images_on_faces(&eval.images.images);
    if !on_faces.is_empty() {
        ctx.image_queue.push((comp, on_faces));
    }
    let (images_changed, image_warnings) = reconcile_design_images(ctx.s, comp, &cname, eval.images)?;
    ctx.link_warnings[slot].extend(image_warnings);
    if images_changed {
        *ctx.needs_first_refresh = true;
    }
    let (took, kept_metadata) = inherit_metadata(ctx.s, comp, &eval.metadata);
    ctx.link_warnings[slot].extend(kept_metadata);
    let mesh_changed = set_link_meshes(ctx.s, comp, link, &cname, &mesh_file_name(file), eval.meshes)?;
    if mesh_changed {
        *ctx.needs_first_refresh = true;
    }
    let threads_changed = apply_link_threads(ctx.s, link.feature, &eval.properties);
    if threads_changed {
        *ctx.needs_first_refresh = true;
    }
    let took = mesh_changed || threads_changed || took;
    let same_file = matches!(&eval.kind, FeatureKind::Import { step, records, .. } if *step == old.0 && *records == old.1);
    // The file did not change, and a new read would take other shapes of its parts than the design
    // holds: the bodies its later steps work on would go. The part stays as it was saved.
    let older_units = !ctx.keep_units && reads_units_anew(&ctx.s.doc, link, &old.0);
    let keeps_shapes = older_units && same_file && reads_other_shapes(&ctx.s.doc, link, &import);
    let units_anew = older_units && !keeps_shapes;
    if keeps_shapes {
        ctx.link_warnings[slot].push(format!(
            "{cname}: left at the size it was saved with, since it holds several shapes of a part its file is now read as one shape of. An older version could read an inch as 1 mm: check its size, and insert the file again if it is too small"
        ));
    }
    if units_anew {
        ctx.link_warnings[slot].push(format!(
            "{cname}: its file's units are read as the file states them now, where an older version could read an inch as 1 mm: check its size, and take out a scale made to correct it"
        ));
    }
    let same = !units_anew && same_file;
    let flat_names = step_import_mode(&ctx.s.doc, comp, link).flat_names;
    let new_source_names =
        if link.step_names.is_some() { step_source_names(link, &import, &eval.body_names, flat_names) } else { eval.body_names.clone() };
    let kept = ctx.s.doc.feature(link.feature).map(|f| &*f.link_faces);
    if same && kept == Some(&eval.faces) {
        if ctx.s.doc.links.get(&comp).is_some_and(|kept| kept.source_names != new_source_names)
            && let Some(kept) = ctx.s.doc_mut().links.get_mut(&comp)
        {
            kept.source_names = new_source_names;
        }
        // The same bodies: the design may still place, name or count its parts differently.
        // Always defer `tree::sync_doc` to Phase 4 so Phase 3 never triggers a mid-batch refresh
        // and all structured sub-assemblies share one Document mutation and refresh (#27256, #25326).
        if keep.structure() {
            ctx.tree_queue.push((slot, comp, link.feature, eval.source, keep, None));
        }
        ctx.post_entries.push(PostRefreshEntry::Inherit { comp, cname, properties: eval.properties, changed: took || images_changed });
        ctx.read_components.push(comp);
        return Ok(());
    }
    // The same bodies, their faces named for the first time (a link made before names were
    // kept): nothing a reference finds changes. Names the design gave other faces since do.
    let renamed_faces = kept.is_some_and(|k| !k.is_empty());
    let changed = !same || renamed_faces || took || images_changed;
    // The design's occurrences, read once for the three lookups below: nothing changes them
    // between the first and the last.
    let occurrences = (!same && !old_link_reads()).then(|| OccurrenceComponents::of(&ctx.s.doc));
    // Joints on linked faces (tie-numbered or hashed), and where they were, so an update that
    // shifts a tie-numbered face, or turns a linked face or makes it of another radius or kind (the
    // linked design may have given its name to another face), is said instead of passing unnoticed.
    let tie_before = if same { Vec::new() } else { snapshot_linked_joints_in(ctx.s, occurrences.as_ref(), comp, link.feature, true) };
    // A STEP file names no faces: the ones that are still there keep their numbers below.
    let unnamed = eval.faces.iter().all(Vec::is_empty) && kept.is_none_or(|k| k.iter().all(Vec::is_empty));
    if !same && !unnamed {
        for name in numbered_references(ctx.s, occurrences.as_ref(), comp, link.feature, None) {
            ctx.link_warnings[slot].push(format!(
                "{name} refers to faces of {cname} by their place in the linked file, which this update can change: check it, and pick its faces again so it follows them by name"
            ));
        }
    }
    if !same {
        for name in tie_numbered_origin_references(ctx.s, occurrences.as_ref(), comp, link.feature) {
            ctx.link_warnings[slot].push(format!(
                "{name} refers to a positional tie-numbered face of {cname}, which can shift when sibling faces are added or removed: check it, and pick its face again"
            ));
        }
    }
    let mut realigned = None;
    // The old names are read as the new ones were: a STEP link's own naming (source_bodies).
    let naming = link.step_names.as_deref().and_then(solidcraft_io::StepNames::parse).unwrap_or_default();
    let (old_names, other_bodies) = feature_body_context_excluding(ctx.s, link.feature, ctx.realigned_features);
    let mut unpinned_inherited = if old_names.is_empty() && link.step_names.is_none() {
        realign_unpinned_inherited(&ctx.s.doc, &link.inherited, &eval.body_names)
    } else {
        None
    };
    // What the file last read made, before the feature takes the new one (#37184).
    if !same
        && link.step_names.is_some()
        && let Some(FeatureKind::Import { components, skip, .. }) = ctx.s.doc.feature(link.feature).map(|f| &f.kind)
        && let FeatureKind::Import { body_index, .. } = &eval.kind
    {
        let old = super::file::import::OldStep { tree: components.clone(), names: old_names.clone(), skip: skip.clone() };
        ctx.step_queue.push(StepSync { slot, comp, feature: link.feature, old, import, selected: body_index.is_some() });
    }
    let built = built_link_bodies(ctx.s, link.feature);
    let import = ctx.kept_imports.last().cloned();
    // Taken now: below, the feature gets the new file's settings.
    let old_read = ctx.s.doc.feature(link.feature).and_then(OldLinkRead::of);
    let same_place = |old: usize, new: usize| {
        let was = built.as_ref().and_then(|(state, slots)| state.bodies.get(*slots.get(&old)?));
        let now = import.as_ref().and_then(|import| import.bodies.get(new));
        was.zip(now).is_some_and(|(was, now)| same_place(&was.body, &now.body))
    };
    if let Some(f) = ctx.s.doc_mut().feature_mut(link.feature) {
        if !same {
            if old_names.is_empty() {
                f.body_names = eval.body_names;
                if let Some(next_inherited) = unpinned_inherited.take() {
                    realigned = Some((next_inherited, Vec::new()));
                }
            } else {
                // A link saved without source names had them from what it imported then.
                let parsed;
                let stored: &[String] = if link.source_names.is_empty() && link.step_names.is_none() {
                    parsed = old_source_body_names(&old.0, old.1.as_deref(), &file.display().to_string(), naming, flat_names).unwrap_or_default();
                    &parsed
                } else {
                    &link.source_names
                };
                let renamed_source = if link.step_names.is_none() { source_names_as_now(stored, &eval.kind, &eval.body_names) } else { None };
                let out = realign_linked_bodies_with_records(
                    renamed_source.as_deref().unwrap_or(&link.source_names),
                    &old.0,
                    old.1.as_deref(),
                    match &eval.kind {
                        FeatureKind::Import { records, .. } => records.as_deref(),
                        _ => None,
                    },
                    &file.display().to_string(),
                    naming,
                    flat_names,
                    &old_names,
                    &link.inherited,
                    &new_source_names,
                    &eval.body_names,
                    &other_bodies,
                    &f.link_faces,
                    &eval.faces,
                    link.step_names.is_none().then_some(&same_place),
                );
                // A name the body was given here stays, also one that only adds to the design's
                // (`Pin (left)` for `Pin`).
                let sources = renamed_source.as_deref().unwrap_or(&link.source_names);
                let mut renamed = out.renamed;
                renamed.retain(|(at, _)| {
                    let here = out.body_names.get(*at);
                    let source = out.old_slots.get(*at).copied().flatten().and_then(|k| sources.get(k));
                    here == source || !here.is_some_and(|here| f.requested_body_names.contains(here))
                });
                f.body_names = out.body_names;
                if !renamed.is_empty() {
                    ctx.rename_queue.push((slot, link.feature, renamed));
                }
                realigned = Some((out.inherited, out.removed));
            }
            f.kind = eval.kind;
            if !ctx.keep_units {
                f.complex_unit_factors = matches!(f.kind, FeatureKind::Import { records: None, .. });
            }
        }
        // A link made before the design's face names were kept gets them here.
        f.link_faces = eval.faces.into();
    }
    if !same && unnamed {
        let moved = import.as_ref().and_then(|import| {
            let was = OldLinkBodies::of(built.as_ref(), old, old_read.as_ref())?;
            carry_face_numbers(ctx.s, link.feature, &was, old, &old_names, import)
        });
        if moved.is_none()
            && let Some(f) = ctx.s.doc_mut().feature_mut(link.feature)
        {
            f.link_face_numbers = Default::default();
        }
        let by_place = format!("refers to faces of {cname} by their place in the linked file, which this update can change: check it");
        let is_changed = format!("uses a face of {cname} that is changed or gone in the new file: check that it is still where it belongs");
        let said = match &moved {
            Some(moved) => vec![(Some(&moved.changed), is_changed), (Some(&moved.unmatched), by_place)],
            None => vec![(None, by_place)],
        };
        let mut named = std::collections::HashSet::new();
        for (faces, why) in said {
            let numbers = faces.map(|faces| faces.iter().flat_map(|(_, numbers)| numbers.iter().copied()).collect());
            for name in numbered_references(ctx.s, occurrences.as_ref(), comp, link.feature, numbers.as_ref()) {
                ctx.link_warnings[slot].push(format!("{name} {why}"));
            }
            for (id, name) in features_on_numbered_faces(&ctx.s.doc, link.feature, faces.map(Vec::as_slice)) {
                named.insert(id);
                ctx.face_queue.push((slot, id, name, why.clone()));
            }
        }
        // The edge is gone although both its faces are there: a round can find another edge of one.
        for (id, name) in features_on_parted_faces(&ctx.s.doc, link.feature, moved.as_ref().map_or(&[], |moved| &moved.parted)) {
            if named.insert(id) {
                let why = format!("uses an edge of {cname} that is gone in the new file: check that it is still where it belongs");
                ctx.face_queue.push((slot, id, name, why));
            }
        }
    }
    if realigned.is_some() || (!same && old_names.is_empty()) {
        ctx.realigned_features.insert(link.feature);
    }
    // What the link last took from each body moves with it, so a body's own override stays one.
    if let Some((next_inherited, removed)) = realigned {
        if link.step_names.is_none()
            && let Some(kept) = ctx.s.doc_mut().links.get_mut(&comp)
        {
            kept.inherited = next_inherited;
        }
        let lost = lost_body_overrides(&ctx.s.doc, link.feature, &removed, &other_bodies, &old_names, &link.inherited);
        ctx.link_warnings[slot].extend(lost.into_iter().map(|lost| format!("{cname}: {lost}")));
        remove_stale_body_properties(ctx.s.doc_mut(), link.feature, &removed, &other_bodies);
    }
    if ctx.s.doc.links.get(&comp).is_some_and(|kept| kept.source_names != new_source_names)
        && let Some(kept) = ctx.s.doc_mut().links.get_mut(&comp)
    {
        kept.source_names = new_source_names;
    }
    *ctx.needs_first_refresh = true;
    // Also when only the names changed (a feature made again as it was): what is on a face finds
    // it where it was, under its new name.
    if !same || renamed_faces {
        ctx.rebind_queue.push((slot, link.feature, before));
    }
    if keep.structure() {
        ctx.tree_queue.push((slot, comp, link.feature, eval.source, keep, as_it_was));
    }
    if !tie_before.is_empty() {
        ctx.tie_queue.push((slot, cname.clone(), tie_before));
    }
    ctx.post_entries.push(PostRefreshEntry::Inherit { comp, cname, properties: eval.properties, changed });
    ctx.read_components.push(comp);
    Ok(())
}

/// `component.update_links`: reads the linked designs again and takes in what changed: the
/// bodies, the names of their faces, the properties they inherit and, for a link that keeps its
/// design's components, where the design has them and what it calls them.
fn update_links(s: &mut Session, p: &Value) -> Result<Value> {
    update_links_inner(s, p, false, &mut Vec::new())
}

/// `failed` takes the links that could not be read, for a caller that gets an error: the reply has
/// them otherwise.
fn update_links_inner(s: &mut Session, p: &Value, only_if_unchanged: bool, failed: &mut Vec<LinkFailure>) -> Result<Value> {
    let cmd = "component.update_links";
    let only = match (p.get("component"), p.get("components")) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give `component` or `components`, not both")),
        (Some(_), None) => Some(vec![component_key(s, p, "component", cmd)?]),
        (None, Some(Value::Array(list))) if !list.is_empty() && list.len() <= 10_000 => {
            Some(list.iter().map(|c| component_key(s, &json!({"component": c}), "component", cmd)).collect::<Result<Vec<_>>>()?)
        }
        (None, Some(_)) => return Err(bad(cmd, "`components` must be a list of component ids or names")),
        (None, None) => None,
    };
    if let Some(c) = only.iter().flatten().find(|c| !s.doc.links.contains_key(c)) {
        let name = |id: u64| s.doc.components.iter().find(|x| x.id == id).map_or_else(|| id.to_string(), |x| x.name.clone());
        // A part a linked subassembly keeps comes in through that subassembly's link only.
        if let Some(top) = s.doc.link_keeping_component(*c) {
            let (part, top) = (name(*c), name(top));
            return Err(bad(
                cmd,
                format!(
                    "{part} is a component of the linked subassembly {top}: update {top} instead. Update Links reads {top}'s saved design, so a change to {part} comes in once that design has it (through its own Update Links if {part} is linked there) and is saved"
                ),
            ));
        }
        return Err(bad(cmd, format!("{}: that component is not linked to a design", name(*c))));
    }
    // A batch goes on past a source it cannot read: that link keeps its bodies and is named in
    // `failed`, so the others still come in as one step (#9743).
    let go_on = p.get("component").is_none();
    let allow_failing_features = match p.get("allow_failing_features") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(bad(cmd, "`allow_failing_features` must be true or false")),
    };
    let keep_units = only_if_unchanged
        || match p.get("keep_units") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(on)) => *on,
            Some(_) => return Err(bad(cmd, "`keep_units` must be true or false")),
        };
    let failing_before: std::collections::BTreeMap<u64, String> = s.model.results.iter().filter_map(|r| Some((r.id, r.error.clone()?))).collect();
    // Linked designs saved without bodies of their own follow the caller's rule as they open.
    let _reading = Opening::enter_inner(s.path.as_deref(), LinkedRead::read(p, cmd)?, allow_failing_features, only_if_unchanged);
    let links: Vec<(u64, DesignLink)> =
        s.doc.links.iter().filter(|(c, _)| only.as_ref().is_none_or(|o| o.contains(c))).map(|(c, l)| (*c, l.clone())).collect();
    let own = s.path.clone();
    let validation = s.validation();
    let doc_before_update = s.doc.clone();
    let bodies_before: std::collections::BTreeSet<String> = s.made_bodies().into_iter().map(|(_, name)| name).collect();

    // Phase 1: classify target links and snapshot `before` states upfront before any mutation.
    let mut targets: Vec<TargetLink> = Vec::with_capacity(links.len());
    for (comp, link) in links {
        if solidcraft_doc::progress::cancelled() {
            break;
        }
        let cname = s.doc.components.iter().find(|c| c.id == comp).map(|c| c.name.clone());
        let Some(cname) = cname else {
            // The component was deleted: the link goes with it.
            s.doc_mut().links.remove(&comp);
            continue;
        };
        if link.path.is_empty() {
            targets.push(TargetLink::SessionOnly { cname });
            continue;
        }
        // A KiCad board is read by SolidCraft itself, with the options it was opened with.
        if let Some(importer) = link.importer.as_ref().filter(|i| i.is_kicad()).cloned() {
            targets.push(TargetLink::Kicad { comp, cname, link, importer });
            continue;
        }
        let Some(FeatureKind::Import { step: old_step, records: old_records, .. }) =
            s.doc.feature(link.feature).filter(|f| f.component == comp).map(|f| &f.kind)
        else {
            let error = format!("its linked bodies (feature {}) are gone; break the link or insert the design again", link.feature);
            if !go_on {
                return Err(bad(cmd, format!("{cname}: {error}")));
            }
            targets.push(TargetLink::Failed { comp, cname, error });
            continue;
        };
        if let Err(e) = link_refused(own.as_deref(), &link.path) {
            let error = e.to_string();
            if !go_on {
                return Err(bad(cmd, format!("{cname}: {error}")));
            }
            targets.push(TargetLink::Failed { comp, cname, error });
            continue;
        }
        let old = (old_step.clone(), old_records.clone());
        let file = resolve(own.as_deref(), &link.path);
        let before = bodies_to_rebind(s, link.feature);
        // Before any read: a design found unchanged keeps the meshes it holds and rewrites nothing.
        name_link_meshes(s, comp, &link, &file);
        if link.importer.is_some() {
            if let Some(error) = importer_file_refusal(s, &file) {
                if !go_on {
                    return Err(bad(cmd, format!("{cname}: {error}")));
                }
                targets.push(TargetLink::Failed { comp, cname, error });
                continue;
            }
            targets.push(TargetLink::Importer { comp, cname, link, old, file, before });
        } else {
            // Safe: `link_refused` already authorized this path before touching disk.
            let canonical = real_file(&file).unwrap_or_else(|| absolute(&file));
            // Opening a design keeps the size of its parts; the command reads their units anew.
            let mut step_mode = step_import_mode(&s.doc, comp, &link);
            step_mode.first_record_units &= keep_units;
            targets.push(TargetLink::Native { comp, cname, link, old, file, canonical, step_mode, before });
        }
    }

    // Phase 2A: deduplicate and read/hash/cycle-check unique non-importer files in parallel.
    struct FileReadJob {
        key: FileReadKey,
        file: PathBuf,
        need_whole: bool,
    }
    let mut file_jobs: Vec<FileReadJob> = Vec::new();
    let mut seen_files: std::collections::HashMap<FileReadKey, usize> = std::collections::HashMap::new();
    for target in &targets {
        if let TargetLink::Native { file, canonical, link, .. } = target {
            let key = (canonical.clone(), file.extension().map(std::ffi::OsStr::to_os_string));
            let need_whole = link.file_sha256.as_deref().is_some_and(|k| !k.starts_with(CONTENT_DIGEST_PREFIX));
            if let Some(&idx) = seen_files.get(&key) {
                if let Some(job) = file_jobs.get_mut(idx) {
                    job.need_whole |= need_whole;
                }
            } else {
                seen_files.insert(key.clone(), file_jobs.len());
                file_jobs.push(FileReadJob { key, file: file.clone(), need_whole });
            }
        }
    }
    #[cfg(test)]
    if only_if_unchanged && let Some(hook) = SETTLE_BEFORE_REREAD.with(|slot| slot.borrow_mut().take()) {
        hook();
    }
    let cycle_cache = CycleWalkCache::default();
    let read_results = map_link_work(&file_jobs, |job| read_and_inspect_native_link(&job.file, own.as_deref(), job.need_whole, &cycle_cache));
    // A linked design with links of its own may hold bodies older than its links' files now. That
    // is looked at on every update and never remembered with a read: the design's bytes stay the
    // same when only a file below it changes.
    let nested: Vec<(FileReadKey, &Path, std::sync::Arc<Vec<u8>>)> = file_jobs
        .iter()
        .zip(&read_results)
        .filter_map(|(job, result)| match result {
            Some(Ok((bytes, _, _, true))) => Some((job.key.clone(), job.file.as_path(), bytes.clone())),
            _ => None,
        })
        .collect();
    let link_folders = &s.plugin_state.link_folders;
    let linked_files = &s.plugin_state.linked_files;
    let nested_found = map_link_work(&nested, |(_, file, bytes)| stale_nested_links(file, bytes, own.as_deref(), link_folders, linked_files));
    let stale_nested: std::collections::HashMap<FileReadKey, (PathBuf, Vec<PathBuf>)> = nested
        .into_iter()
        .zip(nested_found)
        .filter_map(|((key, file, _), found)| Some((key, (file.to_path_buf(), found.filter(|stale| !stale.is_empty())?))))
        .collect();
    let mut file_reads: std::collections::HashMap<FileReadKey, FileReadResult> = std::collections::HashMap::with_capacity(file_jobs.len());
    for (job, result) in file_jobs.into_iter().zip(read_results) {
        let entry = result.unwrap_or_else(|| Err(("linked file read failed".to_string(), None)));
        file_reads.insert(job.key, entry);
    }
    // What each link says of the older bodies its design holds, after what its update says.
    let mut nested_warnings: Vec<Vec<String>> = vec![Vec::new(); targets.len()];
    for (slot, target) in targets.iter().enumerate() {
        let TargetLink::Native { cname, file, canonical, .. } = target else { continue };
        let read_key = (canonical.clone(), file.extension().map(std::ffi::OsStr::to_os_string));
        let Some((read, stale)) = stale_nested.get(&read_key) else { continue };
        let design = read.display();
        for older in stale {
            let older = older.display();
            nested_warnings[slot].push(format!(
                "{cname}: {design} holds older bodies of {older}, which changed since {design} read it; open {design}, update its links and save it, then update this link again"
            ));
        }
    }

    // Phase 2B: check per-link `unchanged_read` cache and deduplicate unique sources that need evaluation.
    let mut settled_skip: Vec<bool> = vec![false; targets.len()];
    let mut native_cached: Vec<Option<(Vec<String>, Vec<SourceProperties>, solidcraft_doc::Metadata, Vec<String>)>> = vec![None; targets.len()];
    let mut cached_images: Vec<Option<std::sync::Arc<SourceImages>>> = vec![None; targets.len()];
    let mut eval_keys: Vec<Option<UpdateSourceKey>> = vec![None; targets.len()];
    let mut eval_jobs: Vec<EvalJob> = Vec::new();
    let mut seen_sources = std::collections::HashSet::new();
    for (slot, target) in targets.iter().enumerate() {
        let TargetLink::Native { comp, cname, link, old, file, canonical, step_mode, .. } = target else { continue };
        let read_key = (canonical.clone(), file.extension().map(std::ffi::OsStr::to_os_string));
        let Some(Ok((bytes, sha256, bytes_hash, _))) = file_reads.get(&read_key) else { continue };
        // A link that keeps the design's components follows where the design places them and
        // what it calls them: the bodies say nothing about that, only the file does. A link that
        // has not recorded the properties it inherited (made before they were) is read again too.
        let keep = tree::Keep::of(link.tree.as_ref());
        let structured = keep.structure();
        let same_bytes = link.file_sha256.as_deref().is_some_and(|kept| sha256.matches_with_bytes(kept, bytes));
        if only_if_unchanged && !same_bytes {
            settled_skip[slot] = true;
            continue;
        }
        let units_anew = !keep_units && reads_units_anew(&s.doc, link, &old.0);
        let cacheable = !units_anew
            && (link.step_names.is_some() || (!link.inherited.is_empty() && link.inherited.iter().all(LinkedBodyProperties::is_recorded)));
        // An older link may have the same bodies without a record of the source's suppressions.
        let reuse_tree = link.tree.as_ref().is_none_or(|tree| same_bytes && !tree.missing_suppressions());
        let kept_faces = s
            .doc
            .feature(link.feature)
            .filter(|_| cacheable && reuse_tree && !holds_unsettled_expressions(&s.doc, *comp, link))
            .map(|f| digest(f.link_faces.as_slice()));
        if let Some(known) = kept_faces.and_then(|faces| {
            let meshes = link_meshes(s, *comp, link);
            unchanged_read(
                file,
                selected_configuration(link),
                link.step_names.as_deref(),
                *step_mode,
                *bytes_hash,
                import_source_digest(&old.0, old.1.as_deref()),
                faces,
                meshes,
            )
        }) {
            // The same bodies may carry other pictures: then the design is read again for them.
            // A design's read kept without its images (its last write to disk failed) says nothing
            // of them, so the design is read again; another file has none.
            let images = remembered_images(file, selected_configuration(link), link.step_names.as_deref(), *step_mode, *bytes_hash);
            let no_images = !solidcraft_io::is_design_path(&file.to_string_lossy());
            if images.as_ref().map_or(no_images, |images| images.same_pictures(&s.doc, *comp, link)) {
                native_cached[slot] = Some(known);
                cached_images[slot] = images;
                continue;
            }
        }
        let configuration = selected_configuration(link);
        // The linked design's joints are read only for a link one of whose occurrences is flexible.
        let joints = structured && link.tree.as_ref().is_some_and(|tree| !tree.flexible.is_empty());
        let source_key = UpdateSourceKey {
            canonical: canonical.clone(),
            configuration,
            step_names: link.step_names.clone(),
            step_mode: *step_mode,
            structure: structured,
            joints,
        };
        eval_keys[slot] = Some(source_key.clone());
        if seen_sources.insert(source_key.clone()) {
            eval_jobs.push(EvalJob {
                key: source_key,
                display_name: cname.clone(),
                slot,
                file: file.clone(),
                bytes: bytes.clone(),
                configuration,
                step_names: link.step_names.clone(),
                step_mode: *step_mode,
                structure: structured,
                joints,
            });
        }
    }

    // Phase 2C: evaluate unique changed/uncached sources in parallel (including nested left-out
    // sub-assemblies via `BranchReading` and `SharedReads`).
    let count = targets.len();
    let mut evaluated: std::collections::HashMap<UpdateSourceKey, std::result::Result<(PathBuf, EvaluatedLink), String>> =
        std::collections::HashMap::with_capacity(eval_jobs.len());
    let cores = link_cores();
    if eval_jobs.len() > 1 && cores > 1 && !solidcraft_doc::progress::cancelled() {
        struct EvalJobOut {
            result: Option<std::result::Result<EvaluatedLink, String>>,
            #[cfg(test)]
            evals: usize,
            #[cfg(test)]
            reuses: usize,
            #[cfg(test)]
            step_reads: usize,
        }
        let (parent_opening, parent_which, shared_read, parent_allow_failing, parent_only_if_unchanged) = READING.with(|r| {
            let r = r.borrow();
            (r.opening.clone(), r.which, r.read.clone(), r.allow_failing_features, r.only_if_unchanged)
        });
        let workers = cores.min(eval_jobs.len());
        let child_budget = (cores / workers.max(1)).max(1);
        let progress = solidcraft_doc::progress::current();
        let parent_tid = std::thread::current().id();
        let allowed_hosts = solidcraft_io::vfs::current_allowed_hosts();
        // Workers start unconfined: carry the caller's file scope so linked reads stay inside it.
        let scope = solidcraft_io::vfs::current_scope();
        let (pool_depth, _pool_guard) = shared_read.as_ref().map_or((0, None), |c| {
            let (d, g) = c.enter_pool(parent_tid);
            (d, Some(g))
        });
        let par_results = solidcraft_kernel::map_on_threads(&eval_jobs, workers, |job| -> EvalJobOut {
            solidcraft_io::vfs::scoped(scope.clone(), || {
                solidcraft_io::vfs::allowing_hosts(&allowed_hosts, || {
                    solidcraft_doc::progress::watch_nested(progress.clone(), || {
                        if solidcraft_doc::progress::cancelled() || solidcraft_kernel::watch::cancelled() {
                            return EvalJobOut {
                                result: None,
                                #[cfg(test)]
                                evals: 0,
                                #[cfg(test)]
                                reuses: 0,
                                #[cfg(test)]
                                step_reads: 0,
                            };
                        }
                        // A window running this off its thread names the design being read again (#5329).
                        solidcraft_doc::progress::item(Some((&job.display_name, job.slot, count)));
                        let branch = BranchReading::enter(
                            parent_opening.clone(),
                            parent_which,
                            child_budget,
                            shared_read.clone(),
                            parent_allow_failing,
                            parent_only_if_unchanged,
                            parent_tid,
                            pool_depth,
                        );
                        let run = || eval_job_sequential(job, validation);
                        #[cfg(test)]
                        let (result, evals, reuses, step_reads) = measure_eval_counts(run);
                        #[cfg(not(test))]
                        let result = run();
                        let _ = branch.finish();
                        EvalJobOut {
                            result: Some(result),
                            #[cfg(test)]
                            evals,
                            #[cfg(test)]
                            reuses,
                            #[cfg(test)]
                            step_reads,
                        }
                    })
                })
            })
        });
        for (job, outcome) in eval_jobs.into_iter().zip(par_results) {
            let Some(out) = outcome else {
                if !solidcraft_doc::progress::cancelled() {
                    solidcraft_doc::progress::item(Some((&job.display_name, job.slot, count)));
                    let res = eval_job_sequential(&job, validation);
                    evaluated.insert(job.key, res.map(|eval| (job.file, eval)));
                }
                continue;
            };
            #[cfg(test)]
            add_eval_counts(out.evals, out.reuses, out.step_reads);
            if let Some(res) = out.result {
                evaluated.insert(job.key, res.map(|eval| (job.file, eval)));
            }
        }
    } else {
        for job in eval_jobs {
            if solidcraft_doc::progress::cancelled() {
                break;
            }
            // A window running this off its thread names the design being read again (#5329).
            solidcraft_doc::progress::item(Some((&job.display_name, job.slot, count)));
            let res = eval_job_sequential(&job, validation).map(|eval| (job.file, eval));
            evaluated.insert(job.key, res);
        }
    }

    // Phase 2D: what a link could not keep (too much of it, or components that contain each
    // other) is found before anything of this design changes, as a file that can't be read is.
    let mut unfitted: Vec<Option<String>> = vec![None; targets.len()];
    for (slot, target) in targets.iter().enumerate() {
        let TargetLink::Native { comp, link, .. } = target else { continue };
        let Some(key) = eval_keys[slot].as_ref() else { continue };
        let Some(Ok((_, eval))) = evaluated.get(key) else { continue };
        if let Err(e) = tree::fits(s, *comp, &eval.source, tree::Keep::of(link.tree.as_ref())) {
            unfitted[slot] = Some(e.to_string());
        }
    }

    // Phase 3: apply all mutations in exact deterministic order without refreshing inside the loop.
    let mut link_warnings: Vec<Vec<String>> = vec![Vec::new(); count];
    let mut read_components: Vec<u64> = Vec::new();
    let mut kept_imports: Vec<std::sync::Arc<solidcraft_kernel::StepImport>> = Vec::new();
    let mut rebind_queue: Vec<(usize, u64, Option<std::sync::Arc<solidcraft_doc::ModelState>>)> = Vec::new();
    let mut image_queue: Vec<(u64, ImagesOnFaces)> = Vec::new();
    let mut rename_queue: Vec<(usize, u64, Vec<(usize, String)>)> = Vec::new();
    let mut tie_queue: Vec<(usize, String, Vec<TieNumberedJointSide>)> = Vec::new();
    let mut face_queue: Vec<(usize, u64, String, String)> = Vec::new();
    let mut realigned_features: std::collections::HashSet<u64> = std::collections::HashSet::new();
    let mut post_entries: Vec<PostRefreshEntry> = Vec::new();
    let mut needs_first_refresh = false;
    let mut tree_queue: Vec<(usize, u64, u64, tree::SourceTree, tree::Keep, Option<std::sync::Arc<solidcraft_doc::ModelState>>)> = Vec::new();
    let mut step_queue: Vec<StepSync> = Vec::new();
    // How many links still to come read each evaluation: the last of them takes it, the others
    // copy it.
    let mut readers: std::collections::HashMap<UpdateSourceKey, usize> = std::collections::HashMap::new();
    for key in eval_keys.iter().flatten() {
        *readers.entry(key.clone()).or_insert(0) += 1;
    }
    // The imports of the evaluations taken, held to the end of the update as their map held them.
    let mut held_imports: Vec<std::sync::Arc<solidcraft_kernel::StepImport>> = Vec::new();

    for (slot, target) in targets.into_iter().enumerate() {
        if solidcraft_doc::progress::cancelled() {
            break;
        }
        match target {
            TargetLink::SessionOnly { cname } => {
                solidcraft_doc::progress::item(Some((&cname, slot, count)));
                // A design that came from this session has no file to read: it keeps its bodies,
                // and says so.
                link_warnings[slot].push(format!("{cname} keeps its bodies: its design came from this session and has no file yet"));
            }
            TargetLink::Failed { comp, cname, error } => {
                solidcraft_doc::progress::item(Some((&cname, slot, count)));
                failed.push(LinkFailure { component: comp, name: cname.clone(), error: error.clone(), cycle: None });
                link_warnings[slot].push(format!("{cname} keeps its bodies: {error}"));
            }
            TargetLink::Kicad { comp, cname, link, importer } => {
                solidcraft_doc::progress::item(Some((&cname, slot, count)));
                match update_kicad_link(s, comp, &link, &importer, only_if_unchanged) {
                    Ok((true, notes)) => {
                        link_warnings[slot].extend(notes);
                        post_entries.push(PostRefreshEntry::Done { cname, updated: true });
                        read_components.push(comp);
                    }
                    Ok((false, _)) => {
                        post_entries.push(PostRefreshEntry::Done { cname, updated: false });
                        read_components.push(comp);
                    }
                    Err(e) if go_on => {
                        failed.push(LinkFailure { component: comp, name: cname.clone(), error: e.clone(), cycle: None });
                        link_warnings[slot].push(format!("{cname} keeps its bodies: {e}"));
                    }
                    Err(e) => return Err(bad(cmd, format!("{cname}: {e}"))),
                }
            }
            TargetLink::Importer { comp, cname, link, old, file, before } => {
                solidcraft_doc::progress::item(Some((&cname, slot, count)));
                let bytes = match read_link(&file, s.path.as_deref(), true) {
                    Ok(bytes) => bytes,
                    Err(e) if go_on => {
                        let error = e.to_string();
                        failed.push(LinkFailure { component: comp, name: cname.clone(), error: error.clone(), cycle: None });
                        link_warnings[slot].push(format!("{cname} keeps its bodies: {error}"));
                        continue;
                    }
                    Err(e) => return Err(bad(cmd, format!("{cname}: {e}"))),
                };
                let read = DesignLink::file_digest(&bytes);
                let same_bytes = link.file_sha256.as_deref() == Some(read.as_str());
                // A file an importer read that is the file it read is not read again: no plugin runs, so a
                // plugin that is gone or turned off has nothing to fail at.
                if same_bytes {
                    post_entries.push(PostRefreshEntry::Done { cname, updated: false });
                    read_components.push(comp);
                    continue;
                }
                if only_if_unchanged {
                    continue;
                }
                // The plugin reads every changed file. What an earlier read of these bytes gave is not
                // taken for it: it depends on the plugin and on the link's options, and may depend
                // on the plugin's settings and on files beside this one.
                let (linked, source, images, failing) = match linked_bodies(s, comp, &file, &bytes, &link, false, false) {
                    Ok(read_linked) => read_linked,
                    Err(e) if go_on => {
                        let error = e.to_string();
                        failed.push(LinkFailure { component: comp, name: cname.clone(), error: error.clone(), cycle: None });
                        link_warnings[slot].push(format!("{cname} keeps its bodies: {error}"));
                        continue;
                    }
                    Err(e) => return Err(bad(cmd, format!("{cname}: {e}"))),
                };
                // A design with a failing feature leaves no digest: the next update reads the file
                // again (and refuses it unless it allows failing features), whatever its bytes.
                if let Some(kept) = s.doc_mut().links.get_mut(&comp) {
                    kept.file_sha256 = (!failing).then_some(read);
                }
                let mut ctx = ApplyContext {
                    s,
                    link_warnings: &mut link_warnings,
                    kept_imports: &mut kept_imports,
                    rebind_queue: &mut rebind_queue,
                    image_queue: &mut image_queue,
                    rename_queue: &mut rename_queue,
                    tie_queue: &mut tie_queue,
                    face_queue: &mut face_queue,
                    realigned_features: &mut realigned_features,
                    post_entries: &mut post_entries,
                    read_components: &mut read_components,
                    needs_first_refresh: &mut needs_first_refresh,
                    step_queue: &mut step_queue,
                    tree_queue: &mut tree_queue,
                    keep_units,
                };
                let keep = tree::Keep::of(link.tree.as_ref());
                apply_evaluated_link(
                    &mut ctx,
                    slot,
                    comp,
                    cname,
                    &link,
                    &old,
                    &file,
                    before,
                    EvaluatedLink::from_linked(linked, failing).with_source(source).with_images(images),
                    keep,
                )?;
            }
            TargetLink::Native { comp, cname, link, old, file, canonical, step_mode, before } => {
                solidcraft_doc::progress::item(Some((&cname, slot, count)));
                if settled_skip[slot] {
                    continue;
                }
                // Counted before any way out, so the last link to read its evaluation is known.
                let mut last_reader = false;
                if let Some(left) = eval_keys[slot].as_ref().and_then(|key| readers.get_mut(key)) {
                    *left = left.saturating_sub(1);
                    last_reader = *left == 0 && !old_link_reads();
                }
                if let Some(error) = unfitted[slot].take() {
                    // It keeps its bodies and the digest of the file it last read, so a later
                    // update reads the design again.
                    if !go_on {
                        return Err(bad(cmd, format!("{cname}: {error}")));
                    }
                    failed.push(LinkFailure { component: comp, name: cname.clone(), error: error.clone(), cycle: None });
                    link_warnings[slot].push(format!("{cname} keeps its bodies: {error}"));
                    continue;
                }
                let read_key = (canonical.clone(), file.extension().map(std::ffi::OsStr::to_os_string));
                let (sha256, bytes_hash) = match file_reads.get(&read_key) {
                    Some(Ok((_, sha256, bytes_hash, _))) => (sha256.current().to_string(), *bytes_hash),
                    Some(Err(_)) if only_if_unchanged => continue,
                    Some(Err((e, cycle))) if go_on => {
                        failed.push(LinkFailure { component: comp, name: cname.clone(), error: e.clone(), cycle: cycle.clone() });
                        link_warnings[slot].push(format!("{cname} keeps its bodies: {e}"));
                        continue;
                    }
                    Some(Err((_, Some(paths)))) => return Err(EngineError::LinkCycle { paths: paths.clone() }),
                    Some(Err((e, None))) => return Err(bad(cmd, format!("{cname}: {e}"))),
                    None => {
                        let error = "linked file read failed".to_string();
                        if go_on {
                            failed.push(LinkFailure { component: comp, name: cname.clone(), error: error.clone(), cycle: None });
                            link_warnings[slot].push(format!("{cname} keeps its bodies: {error}"));
                            continue;
                        }
                        return Err(bad(cmd, format!("{cname}: {error}")));
                    }
                };
                // A legacy whole-file digest is rewritten as the content fingerprint, even unchanged.
                let same_bytes = link.file_sha256.as_deref() == Some(sha256.as_str()) && sha256.starts_with(CONTENT_DIGEST_PREFIX);
                if let Some((known, properties, metadata, body_names)) = native_cached[slot].take() {
                    let update_source_names = s.doc.links.get(&comp).is_some_and(|kept| kept.source_names != body_names);
                    if (!same_bytes || update_source_names)
                        && let Some(kept) = s.doc_mut().links.get_mut(&comp)
                    {
                        if !same_bytes {
                            kept.file_sha256 = Some(sha256);
                        }
                        if update_source_names {
                            kept.source_names = body_names;
                        }
                    }
                    if let Some(images) = cached_images[slot].take().filter(|images| images.any_unattached(&s.doc, comp, &link)) {
                        image_queue.push((comp, images.on_faces.clone()));
                    }
                    link_warnings[slot].extend(known);
                    // Another component or session may have evaluated this source first. Its
                    // cached geometry says nothing about this link's inherited properties.
                    let (took, kept) = inherit_metadata(s, comp, &metadata);
                    link_warnings[slot].extend(kept);
                    let threads_changed = apply_link_threads(s, link.feature, &properties);
                    if threads_changed {
                        needs_first_refresh = true;
                    }
                    post_entries.push(PostRefreshEntry::Inherit { comp, cname, properties, changed: took || threads_changed });
                    read_components.push(comp);
                    continue;
                }
                let configuration = selected_configuration(&link);
                // The key the evaluation was queued under: how the link keeps its design is part
                // of the source read.
                let source_key = eval_keys[slot].clone().unwrap_or_else(|| UpdateSourceKey {
                    canonical,
                    configuration,
                    step_names: link.step_names.clone(),
                    step_mode,
                    structure: false,
                    joints: false,
                });
                // No link after this one reads the evaluation: it takes it instead of a copy.
                let found = if last_reader {
                    let found = evaluated.remove(&source_key);
                    if let Some(Ok((_, eval))) = &found {
                        held_imports.push(eval.import.clone());
                    }
                    found
                } else {
                    evaluated.get(&source_key).map(|found| match found {
                        Ok((eval_file, eval)) => {
                            #[cfg(test)]
                            reads_tests::count(|c| c.eval_clones += 1);
                            Ok((eval_file.clone(), eval.clone()))
                        }
                        Err(e) => Err(e.clone()),
                    })
                };
                let (eval_file, eval) = match found {
                    Some(Ok((eval_file, eval))) => (eval_file, eval),
                    Some(Err(e)) if only_if_unchanged && e == SETTLE_NESTED_CHANGED => continue,
                    Some(Err(e)) if go_on => {
                        failed.push(LinkFailure { component: comp, name: cname.clone(), error: e.clone(), cycle: None });
                        link_warnings[slot].push(format!("{cname} keeps its bodies: {e}"));
                        continue;
                    }
                    Some(Err(e)) => return Err(bad(cmd, format!("{cname}: {e}"))),
                    None => {
                        let error = "linked source evaluation failed".to_string();
                        if go_on {
                            failed.push(LinkFailure { component: comp, name: cname.clone(), error: error.clone(), cycle: None });
                            link_warnings[slot].push(format!("{cname} keeps its bodies: {error}"));
                            continue;
                        }
                        return Err(bad(cmd, format!("{cname}: {error}")));
                    }
                };
                if absolute(&file) != absolute(&eval_file)
                    && !eval.failing
                    && read_was_remembered(&eval_file, configuration, link.step_names.as_deref(), step_mode, bytes_hash)
                {
                    remember_read_parts(
                        &file,
                        configuration,
                        link.step_names.as_deref(),
                        step_mode,
                        bytes_hash,
                        &eval.kind,
                        &eval.body_names,
                        &eval.warnings,
                        &eval.repair_notes,
                        &eval.faces,
                        &eval.properties,
                        &eval.metadata,
                        &eval.meshes,
                    );
                    remember_images(&file, configuration, link.step_names.as_deref(), step_mode, bytes_hash, &eval.images);
                }
                // A design with a failing feature leaves no digest, as for an importer's: a save
                // without linked bodies keeps the bodies in the file (the file would not give
                // them back), and the next update reads the file again.
                let rewrite = if eval.failing { link.file_sha256.is_some() } else { !same_bytes };
                if rewrite && let Some(kept) = s.doc_mut().links.get_mut(&comp) {
                    kept.file_sha256 = (!eval.failing).then_some(sha256);
                }
                let mut ctx = ApplyContext {
                    s,
                    link_warnings: &mut link_warnings,
                    kept_imports: &mut kept_imports,
                    rebind_queue: &mut rebind_queue,
                    image_queue: &mut image_queue,
                    rename_queue: &mut rename_queue,
                    tie_queue: &mut tie_queue,
                    face_queue: &mut face_queue,
                    realigned_features: &mut realigned_features,
                    post_entries: &mut post_entries,
                    read_components: &mut read_components,
                    needs_first_refresh: &mut needs_first_refresh,
                    step_queue: &mut step_queue,
                    tree_queue: &mut tree_queue,
                    keep_units,
                };
                apply_evaluated_link(&mut ctx, slot, comp, cname, &link, &old, &file, before, eval, tree::Keep::of(link.tree.as_ref()))?;
            }
        }
    }
    solidcraft_doc::progress::item(None);
    // None could be read: nothing to take back either. Opening a design has each from the reply.
    if post_entries.is_empty() && !failed.is_empty() && !only_if_unchanged {
        if let Some(paths) = failed[0].cycle.clone() {
            return Err(EngineError::LinkCycle { paths });
        }
        // Every one is named: the window has only this error to show them from (#37785).
        let each: Vec<String> = failed.iter().map(|f| format!("{}: {}", f.name, f.error)).collect();
        return Err(bad(cmd, each.join("; ")));
    }

    // Phase 4: ONE refresh for all mutated links, then rebind faces and sync structured trees
    // onto a single shared `Document` without intermediate refreshes (#27256).
    if needs_first_refresh {
        #[cfg(test)]
        UPDATE_LINKS_REFRESHES.with(|n| n.set(n.get() + 1));
        s.refresh();
    }
    drop(kept_imports);

    let doc_after_first_refresh = s.doc.clone();
    let mut rebind_modified_doc = false;
    let mut tree_changed: std::collections::HashMap<u64, bool> = std::collections::HashMap::new();
    let mut any_tree_doc_changed = false;
    let mut any_tree_needs_refresh = false;
    let mut tree_refreshed_slots: Vec<(usize, u64)> = Vec::new();
    let mut tree_gone_joints: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();
    let needs_doc_edit = !rebind_queue.is_empty()
        || !image_queue.is_empty()
        || !step_queue.is_empty()
        || tree_queue.iter().any(|(_, comp, _, source, keep, _)| !tree::is_noop_empty(&s.doc, *comp, source, *keep));
    if needs_doc_edit {
        let mut doc = (*s.doc).clone();
        if !rebind_queue.is_empty() {
            let queued: Vec<(usize, u64, std::sync::Arc<solidcraft_doc::ModelState>, std::sync::Arc<solidcraft_doc::ModelState>)> = rebind_queue
                .into_iter()
                .filter_map(|(slot, feature, before)| Some((slot, feature, before?, bodies_to_rebind(s, feature)?)))
                .collect();
            let links: Vec<(u64, &solidcraft_doc::ModelState, &solidcraft_doc::ModelState)> =
                queued.iter().map(|(_, feature, before, after)| (*feature, &**before, &**after)).collect();
            for ((slot, ..), notes) in queued.iter().zip(doc.rebind_linked_faces_batch(&links)) {
                link_warnings[*slot].extend(notes);
            }
            // What else names a face the part names otherwise now, though it is the same face in
            // the same place (a feature of the part made again as it was), takes its new name.
            for &(feature, before, after) in &links {
                doc.follow_renamed_linked_faces(feature, before, after);
            }
            rebind_modified_doc = doc != *s.doc;
        }
        // A link that keeps its design's components follows where the design has them and what it
        // calls them, once the refresh has its new bodies.
        if !tree_queue.is_empty() {
            let state = s.model.state();
            for (slot, comp, feature, source, keep, as_it_was) in tree_queue {
                let out = tree::sync_doc(&mut doc, state.as_ref(), comp, feature, &source, keep, as_it_was.as_deref(), &mut link_warnings[slot])?;
                if out.synced.changed {
                    tree_changed.insert(comp, true);
                    any_tree_doc_changed = true;
                }
                if out.needs_refresh {
                    any_tree_needs_refresh = true;
                    tree_refreshed_slots.push((slot, comp));
                    tree_gone_joints.extend(out.gone_joints);
                }
            }
        }
        // A linked STEP assembly's components and placements follow its file the same way.
        if !step_queue.is_empty() {
            for StepSync { slot, comp, feature, old, import, selected } in step_queue {
                let built: std::collections::BTreeMap<usize, String> =
                    made_body_slots(s, feature).into_iter().map(|(name, slot)| (slot, name)).collect();
                let was = doc.clone();
                let notes = super::file::import::sync_step_structure(&mut doc, comp, &old, &import, selected, &built)?;
                let top_name = doc.components.iter().find(|c| c.id == comp).map(|c| c.name.clone()).unwrap_or_default();
                link_warnings[slot].extend(notes.into_iter().map(|note| format!("{top_name}: {note}")));
                if doc != was {
                    tree_changed.insert(comp, true);
                    any_tree_doc_changed = true;
                    any_tree_needs_refresh = true;
                    tree_refreshed_slots.push((slot, comp));
                    let left: std::collections::BTreeSet<u64> = doc.assembly.joints.iter().map(|j| j.id).collect();
                    tree_gone_joints.extend(was.assembly.joints.iter().map(|j| j.id).filter(|j| !left.contains(j)));
                }
            }
        }
        for (comp, on_faces) in &image_queue {
            if attach_design_images(s, &mut doc, *comp, on_faces) {
                tree_changed.insert(*comp, true);
                any_tree_doc_changed = true;
            }
        }
        if rebind_modified_doc || any_tree_doc_changed {
            s.set_doc(doc);
            if !tree_gone_joints.is_empty() {
                s.visibility.hidden_joints.retain(|h| !tree_gone_joints.contains(h));
            }
        }
    }

    // Phase 5: at most ONE final refresh, merged across face rebinds and batched tree syncs,
    // before `inherit_properties` reads `s.model` for added or removed bodies (#27256).
    let mut batch_tree_warnings: Vec<String> = Vec::new();
    if rebind_modified_doc || any_tree_needs_refresh {
        let failing_before_tree: Option<std::collections::BTreeSet<u64>> =
            any_tree_needs_refresh.then(|| s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.id).collect());
        #[cfg(test)]
        UPDATE_LINKS_REFRESHES.with(|n| n.set(n.get() + 1));
        s.refresh();
        if let Some(failing) = failing_before_tree {
            let new_errors: Vec<_> =
                s.model.results.iter().filter(|r| !failing.contains(&r.id)).filter_map(|r| r.error.as_ref().map(|e| (&r.name, e))).collect();
            if !new_errors.is_empty() {
                if let [(slot, comp)] = tree_refreshed_slots.as_slice() {
                    let top_name = s.doc.components.iter().find(|c| c.id == *comp).map(|c| c.name.clone()).unwrap_or_default();
                    // A feature of this design that read the linked bodies and now fails says so here.
                    for (r_name, e) in new_errors {
                        link_warnings[*slot].push(format!("{top_name}: feature {r_name} now fails: {e}"));
                    }
                } else if !tree_refreshed_slots.is_empty() {
                    for (r_name, e) in new_errors {
                        batch_tree_warnings.push(format!("feature {r_name} now fails: {e}"));
                    }
                }
            }
        }
    }
    // A body the linked design renamed takes the new name here too, and so does all that refers to
    // it: the features, properties and drawings of this design (#36544).
    let renames_bodies = !rename_queue.is_empty();
    for (slot, feature, renamed) in rename_queue {
        let target = |at: usize| renamed.iter().find(|(k, _)| *k == at).map(|(_, name)| name.as_str());
        rename_linked_slots(s, cmd, feature, target, &mut link_warnings[slot]);
    }
    let doc_after_refresh = if rebind_modified_doc || any_tree_needs_refresh || renames_bodies { s.doc.clone() } else { doc_after_first_refresh };

    let (mut updated, mut unchanged): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    let mut settled = false;
    for entry in post_entries {
        match entry {
            PostRefreshEntry::Done { cname, updated: is_updated } => {
                if is_updated {
                    updated.push(cname);
                } else {
                    unchanged.push(cname);
                }
            }
            PostRefreshEntry::Inherit { comp, cname, properties, changed } => {
                let changed = inherit_properties_after(s, comp, &properties, !only_if_unchanged, &mut settled)?
                    || changed
                    || tree_changed.get(&comp).copied().unwrap_or(false);
                if changed {
                    updated.push(cname);
                } else {
                    unchanged.push(cname);
                }
            }
        }
    }

    if !rebind_modified_doc
        && !any_tree_needs_refresh
        && !needs_first_refresh
        && !std::sync::Arc::ptr_eq(&doc_before_update, &s.doc)
        && *s.doc == *doc_before_update
    {
        // Restore the original Arc when helper probes (`s.doc_mut()`) made no actual changes so
        // `Session::execute` does not record a spurious undo step or extra evaluation.
        s.doc = doc_before_update;
    } else if !std::sync::Arc::ptr_eq(&doc_after_refresh, &s.doc)
        || (!rebind_modified_doc && !any_tree_needs_refresh && !needs_first_refresh && !std::sync::Arc::ptr_eq(&doc_before_update, &s.doc))
    {
        s.revision += 1;
    }

    if let Some(e) = s.doc.links.values().find_map(|l| s.model.result(l.feature).and_then(|r| r.error.clone())) {
        // Those it could not read are named with it, as when none could be read.
        if !failed.is_empty() && !only_if_unchanged {
            return Err(bad(cmd, unread_or_broken_links(s, failed).join("; ")));
        }
        return Err(EngineError::Other(e));
    }
    for (slot, feature, name, why) in face_queue {
        // A sketch attached to such a face is named already, as its attachment was renewed.
        let attached = format!("feature {name} refers to a linked face");
        let warnings = &mut link_warnings[slot];
        if s.model.result(feature).is_some_and(|r| r.error.is_none()) && !warnings.iter().any(|w| w.starts_with(&attached)) {
            warnings.push(format!("{name} {why}"));
        }
    }
    for (slot, cname, tie_before) in tie_queue {
        link_warnings[slot].extend(tie_numbered_joint_warnings(s, &cname, &tie_before));
    }
    for (slot, notes) in nested_warnings.into_iter().enumerate() {
        if let Some(said) = link_warnings.get_mut(slot) {
            said.extend(notes);
        }
    }
    let mut warnings: Vec<String> = link_warnings.into_iter().flatten().collect();
    warnings.extend(batch_tree_warnings);
    // A reference whose face or edge the design no longer has says so here, both for timeline
    // features that newly fail and for joints.
    if !updated.is_empty() {
        for r in &s.model.results {
            if let Some(why) = r.error.as_ref()
                && failing_before.get(&r.id) != Some(why)
            {
                warnings.push(if why.starts_with(&format!("{}: ", r.name)) { why.clone() } else { format!("{}: {why}", r.name) });
            }
        }
        if !s.doc.assembly.joints.is_empty() || !s.doc.assembly.rigid_groups.is_empty() {
            let sol = solidcraft_doc::joints::solve_holding_with_analysis(
                &s.doc,
                &s.model.state(),
                &std::collections::BTreeMap::new(),
                solidcraft_doc::joints::Analysis::Placement,
            );
            warnings.extend(sol.errors.iter().chain(&sol.conflicts).map(|(_, name, why)| format!("joint {name}: {why}")));
        }
    }
    // A link that took a new source but whose bodies a later feature removes shows none of it.
    let taken: Vec<(u64, u64)> = s
        .doc
        .links
        .iter()
        .filter(|(comp, _)| s.doc.components.iter().any(|c| c.id == **comp && updated.contains(&c.name)))
        .map(|(comp, link)| (*comp, link.feature))
        .collect();
    warnings.extend(taken.into_iter().filter_map(|(comp, feature)| masked_link_warning(s, comp, feature)));
    // A body the update took away keeps no eye, lock or see-through setting: a body that later
    // comes in under its name starts shown, as after a delete.
    if !updated.is_empty() {
        let now: std::collections::BTreeSet<String> = s.made_bodies().into_iter().map(|(_, name)| name).collect();
        s.forget_deleted_bodies(bodies_before.difference(&now).cloned().collect());
    }
    crate::plugin::record_link_reads(s, &read_components);
    reply(cmd, UpdateLinksResult { updated, unchanged, warnings, failed: std::mem::take(failed), param_warnings: Vec::new() })
}

/// What an Import feature's bodies are made from: its STEP text and its records.
type ImportSource = (std::sync::Arc<str>, Option<solidcraft_doc::SharedRecords>);

/// Whether two Import features make their bodies from the same source.
fn same_import_source(a: &FeatureKind, b: &FeatureKind) -> bool {
    match (a, b) {
        (FeatureKind::Import { step, records, .. }, FeatureKind::Import { step: other, records: other_records, .. }) => {
            step == other && records == other_records
        }
        _ => false,
    }
}

/// The Mesh Import feature in `doc` inside linked component `comp` that holds `link`'s mesh
/// bodies, beside its Import feature, with those meshes.
fn link_mesh_feature_in<'a>(doc: &'a Document, comp: u64, link: &DesignLink) -> Option<(u64, &'a [MeshData])> {
    let exact = doc.features.iter().find_map(|f| match &f.kind {
        FeatureKind::MeshImport { file, meshes } if f.component == comp && f.id != link.feature && is_link_mesh_file(doc, file, link) => {
            Some((f.id, meshes.as_slice()))
        }
        _ => None,
    });
    if exact.is_some() || link.importer.is_some() || link.path.is_empty() {
        return exact;
    }
    // Compatibility for designs saved before relinking kept `MeshImport.file` in sync: a link
    // from a native design stores a design path, whereas a user-moved mesh names its own mesh file.
    doc.features.iter().find_map(|f| match &f.kind {
        FeatureKind::MeshImport { file, meshes } if f.component == comp && f.id != link.feature && solidcraft_io::is_design_path(file) => {
            Some((f.id, meshes.as_slice()))
        }
        _ => None,
    })
}

/// The Mesh Import feature in the linked component `comp` that holds `link`'s mesh bodies,
/// beside its Import feature, with those meshes.
fn link_mesh_feature<'a>(s: &'a Session, comp: u64, link: &DesignLink) -> Option<(u64, &'a [MeshData])> {
    link_mesh_feature_in(&s.doc, comp, link)
}

/// The mesh bodies the linked component `comp` holds from `link` (none for a link made before
/// they were linked, or a design that has none).
fn link_meshes<'a>(s: &'a Session, comp: u64, link: &DesignLink) -> &'a [MeshData] {
    link_mesh_feature(s, comp, link).map_or(&[], |(_, meshes)| meshes)
}

/// Add a Mesh Import feature for `meshes` inside newly linked component `comp`, returning its id
/// when `meshes` is non-empty.
fn add_link_meshes(s: &mut Session, comp: u64, name: &str, file: &str, meshes: Vec<MeshData>) -> Result<Option<u64>> {
    if meshes.is_empty() {
        return Ok(None);
    }
    let id = s.doc_mut().add_feature(FeatureKind::MeshImport { file: file.to_string(), meshes }, Some(&format!("{name} meshes")))?;
    if let Some(f) = s.doc_mut().feature_mut(id) {
        f.component = comp;
    }
    Ok(Some(id))
}

/// Every body name the design's features keep, of bodies the model has now or not: consumed,
/// removed, suppressed and rolled-back ones too.
fn stored_body_names(doc: &Document) -> std::collections::HashSet<String> {
    let mut names = std::collections::HashSet::new();
    for f in &doc.features {
        names.extend(f.body_names.iter().chain(&f.kept_names).chain(&f.split_names).filter(|n| !n.is_empty()).cloned());
        if let FeatureKind::FrameMember { names: members, .. } = &f.kind {
            names.extend(members.values().cloned());
        }
    }
    names
}

/// Number the bodies of a link's new Mesh Import feature `mesh` past the names held by others
/// ([`super::file::import::avoid_stale_body_names`], #30982).
fn number_new_link_meshes(s: &mut Session, mesh: u64, also_taken: &[String], also_held: &std::collections::HashSet<String>) {
    let mut names = Vec::new();
    if let Some(f) = s.doc.feature(mesh) {
        super::file::import::avoid_stale_body_names(s, &f.kind, None, also_taken, also_held, &mut names);
    }
    if !names.is_empty()
        && let Some(f) = s.doc_mut().feature_mut(mesh)
    {
        f.body_names = names;
    }
}

/// Give `link`'s Mesh Import feature in the linked component `comp` the name of the design
/// `file` alone ([`mesh_file_name`]) when it keeps another, such as the whole path a design saved
/// before kept. The document is touched only when the name changes (#35923).
fn name_link_meshes(s: &mut Session, comp: u64, link: &DesignLink, file: &Path) {
    let name = mesh_file_name(file);
    let Some((id, _)) = link_mesh_feature(s, comp, link) else {
        return;
    };
    let kept_other = s.doc.feature(id).is_some_and(|f| matches!(&f.kind, FeatureKind::MeshImport { file, .. } if *file != name));
    if kept_other && let Some(FeatureKind::MeshImport { file: kept, .. }) = s.doc_mut().feature_mut(id).map(|f| &mut f.kind) {
        *kept = name;
    }
}

/// The names a link's Mesh Import feature stores for `new`, its design's mesh bodies now, given the
/// names `stored` for `old`. A name goes with its mesh, which the design's own name tells (the first
/// `Cube` stays the first `Cube`). A number given to a mesh that is gone goes with it, so a feature
/// that uses that body does not take another mesh for it; a name the user gave stays in its place.
fn names_of_updated_meshes(stored: &[String], old: &[MeshData], new: &[MeshData]) -> Vec<String> {
    if stored.iter().all(String::is_empty) {
        return stored.to_vec();
    }
    let mut places: std::collections::HashMap<&str, std::collections::VecDeque<usize>> = std::collections::HashMap::new();
    for (k, mesh) in old.iter().enumerate() {
        places.entry(mesh.name.as_str()).or_default().push_back(k);
    }
    let was: Vec<Option<usize>> = new.iter().map(|m| places.get_mut(m.name.as_str())?.pop_front()).collect();
    let stays: std::collections::HashSet<usize> = was.iter().flatten().copied().collect();
    let numbered = |name: &str, k: usize| {
        let base = old.get(k).map_or("", |m| m.name.trim());
        let number = name.strip_prefix(if base.is_empty() { "Body" } else { base }).and_then(|n| n.strip_prefix(" (")?.strip_suffix(')'));
        number.is_some_and(|n| n.parse::<u64>().is_ok())
    };
    let name = |k: usize| stored.get(k).cloned().unwrap_or_default();
    was.iter()
        .enumerate()
        .map(|(k, was)| match was {
            Some(was) => name(*was),
            None if stays.contains(&k) || numbered(&name(k), k) => String::new(),
            None => name(k),
        })
        .collect()
}

/// Give the linked component `comp` its design's mesh bodies `meshes`: its Mesh Import feature
/// takes them, made when the design first has some and deleted when it has none left. `name`
/// names a new feature and `file` is the design it shows. Whether the meshes changed.
fn set_link_meshes(s: &mut Session, comp: u64, link: &DesignLink, name: &str, file: &str, meshes: Vec<MeshData>) -> Result<bool> {
    let held = link_mesh_feature(s, comp, link).map(|(id, held)| (id, held == meshes.as_slice()));
    match held {
        Some((id, true)) => {
            // Keep the stored source file name in sync when relinking to another file with the same meshes.
            if let Some(FeatureKind::MeshImport { file: kept, .. }) = s.doc_mut().feature_mut(id).map(|f| &mut f.kind)
                && *kept != file
            {
                *kept = file.to_string();
            }
            Ok(false)
        }
        None if meshes.is_empty() => Ok(false),
        Some((id, false)) if meshes.is_empty() => {
            s.doc_mut().delete_feature(id)?;
            Ok(true)
        }
        Some((id, false)) => {
            if let Some(f) = s.doc_mut().feature_mut(id) {
                if let FeatureKind::MeshImport { meshes: old, .. } = &f.kind {
                    f.body_names = names_of_updated_meshes(&f.body_names, old, &meshes);
                }
                f.kind = FeatureKind::MeshImport { file: file.to_string(), meshes };
            }
            Ok(true)
        }
        None => {
            // The link's first mesh bodies: no body there now is renamed.
            let held = if link.tree.is_some() { stored_body_names(&s.doc) } else { Default::default() };
            let made = add_link_meshes(s, comp, name, file, meshes)?;
            if let Some(mesh) = made {
                number_new_link_meshes(s, mesh, &[], &held);
            }
            Ok(made.is_some())
        }
    }
}

/// The components the design's occurrences are of, by occurrence id, so the joints on a linked
/// component are found without reading every occurrence for each joint (an update makes one for
/// each link it changes; the design's occurrences do not change while one link is applied).
struct OccurrenceComponents(std::collections::HashMap<u64, Vec<u64>>);

impl OccurrenceComponents {
    fn of(doc: &Document) -> Self {
        #[cfg(test)]
        reads_tests::count(|c| c.occurrence_scans += 1);
        let mut by_id: std::collections::HashMap<u64, Vec<u64>> = std::collections::HashMap::new();
        for occurrence in &doc.occurrences {
            by_id.entry(occurrence.id).or_default().push(occurrence.component);
        }
        Self(by_id)
    }
}

/// Whether the occurrence `part` is one of a component within `comp`: `index` answers, or one
/// read of the design's occurrences when there is none.
fn part_within(s: &Session, index: Option<&OccurrenceComponents>, part: u64, comp: u64) -> bool {
    match index {
        Some(index) => index.0.get(&part).is_some_and(|components| components.iter().any(|c| s.doc.component_within(*c, comp))),
        None => {
            #[cfg(test)]
            reads_tests::count(|c| c.occurrence_scans += 1);
            s.doc.occurrences.iter().any(|x| x.id == part && s.doc.component_within(x.component, comp))
        }
    }
}

/// How a design read the version of a linked file it holds.
struct OldLinkRead {
    body_index: Option<usize>,
    mode: solidcraft_kernel::StepReadMode,
    tree: Vec<solidcraft_kernel::StepNode>,
}

impl OldLinkRead {
    fn of(f: &solidcraft_doc::Feature) -> Option<Self> {
        match &f.kind {
            FeatureKind::Import { body_index, components, .. } => {
                Some(Self { body_index: *body_index, mode: f.step_read_mode(), tree: components.clone() })
            }
            _ => None,
        }
    }
}

/// The bodies the last version of a linked file made, to match the faces of the new version to.
enum OldLinkBodies<'a> {
    /// The model has them.
    Built(&'a solidcraft_doc::ModelState, &'a std::collections::HashMap<usize, usize>),
    /// The model has none now (the Import is suppressed, say): read from what the design holds.
    Read(std::sync::Arc<solidcraft_kernel::StepImport>),
}

impl<'a> OldLinkBodies<'a> {
    fn of(
        built: Option<&'a (std::sync::Arc<solidcraft_doc::ModelState>, std::collections::HashMap<usize, usize>)>,
        old: &ImportSource,
        read: Option<&OldLinkRead>,
    ) -> Option<Self> {
        if let Some((state, slots)) = built {
            return Some(Self::Built(state, slots));
        }
        match &old.1 {
            Some(records) => solidcraft_kernel::records_import_shared(records).ok(),
            None if old.0.is_empty() => None,
            None => {
                let read = read?;
                solidcraft_kernel::step_import_of_design(&old.0, None, read.body_index, read.mode, &read.tree).ok()
            }
        }
        .map(Self::Read)
    }

    /// The places in the file of the bodies it made, in order.
    fn slots(&self) -> Vec<usize> {
        match self {
            Self::Built(_, slots) => {
                let mut slots: Vec<usize> = slots.keys().copied().collect();
                slots.sort_unstable();
                slots
            }
            Self::Read(import) => (0..import.bodies.len()).collect(),
        }
    }

    /// The body at `slot` in the file, and the number each of its faces goes by.
    fn body(&self, slot: usize, was: &FaceNumbers, feature: u64) -> Option<Numbered<'_>> {
        match self {
            Self::Built(state, slots) => {
                let body = state.bodies.get(*slots.get(&slot)?)?;
                let names = solidcraft_doc::naming::face_names(body);
                let (face, within) = (format!("F{feature}:face:"), format!("F{feature}:within:"));
                let numbers = names.iter().map(|n| n.strip_prefix(&face).or_else(|| n.strip_prefix(&within))?.parse().ok()).collect();
                Some(Numbered { body: &body.body, numbers, within: names.iter().any(|n| n.starts_with(&within)) })
            }
            Self::Read(import) => {
                let read = import.bodies.get(slot)?;
                let listed = read.face_numbers.as_deref();
                let numbers = (0..read.body.face_count()).map(|k| Some(was.number(listed, k))).collect();
                Some(Numbered { body: &read.body, numbers, within: listed.is_some() })
            }
        }
    }
}

/// Faces of a linked file by body name and number.
type NumberedFaces = Vec<(String, Vec<usize>)>;

/// What [`carry_face_numbers`] could not leave as it was.
#[derive(Default)]
struct MovedFaces {
    /// The faces that are not the ones they were, or are gone.
    changed: NumberedFaces,
    /// The faces of the bodies whose faces could not be matched: they go by their place again.
    unmatched: NumberedFaces,
    /// The faces that shared an edge and are both still there without one, in pairs by body name.
    parted: Vec<(String, Vec<(usize, usize)>)>,
}

/// Give the faces of `import`, the new version of Import `feature`'s linked file, the numbers the
/// same faces had in the version before, `source` ([`solidcraft_doc::linked_face_numbers`]). A
/// body is the one that keeps its name of `old_names`; one the file renamed is the one its faces
/// lie on, or the only one left. `None` when no faces could be matched.
fn carry_face_numbers(
    s: &mut Session,
    feature: u64,
    was: &OldLinkBodies<'_>,
    source: &ImportSource,
    old_names: &[String],
    import: &solidcraft_kernel::StepImport,
) -> Option<MovedFaces> {
    use solidcraft_doc::linked_face_numbers::{Carried, LinkedFaceNumbers, carry, file_digest};
    let f = s.doc.feature(feature)?;
    // Numbers saved beside another version of the file say nothing about this one.
    let held = if f.link_face_numbers.is_empty() { &[][..] } else { f.link_face_numbers.for_file(&file_digest(&source.0, source.1.as_deref())?) };
    let unmoved = FaceNumbers::default();
    let slots: std::collections::HashMap<&str, usize> =
        old_names.iter().enumerate().rev().filter(|(_, n)| !n.is_empty()).map(|(k, n)| (n.as_str(), k)).collect();
    let mut partner: Vec<Option<usize>> = (0..import.bodies.len())
        .map(|k| if old_names.is_empty() { Some(k) } else { f.body_names.get(k).and_then(|n| slots.get(n.as_str()).copied()) })
        .collect();
    let old_body = |slot: usize| was.body(slot, held.get(slot).unwrap_or(&unmoved), feature);
    // `None`: stopped part way. `Some(None)`: the faces can't be matched.
    let carried_on = |pairs: &[(usize, usize)]| -> Option<Vec<Option<Carried>>> {
        solidcraft_kernel::map_on_threads(pairs, 16, |(k, old)| {
            let new = import.bodies.get(*k)?;
            carry(&old_body(*old)?, held.get(*old).unwrap_or(&unmoved), &new.body, new.face_numbers.as_deref())
        })
        .into_iter()
        .collect()
    };
    // The bodies a name does not settle: each goes with the one that shares the most faces with it.
    let taken: std::collections::HashSet<usize> = partner.iter().flatten().copied().collect();
    let mut gone: Vec<usize> = was.slots().into_iter().filter(|slot| !taken.contains(slot)).collect();
    let is_left = |partner: &[Option<usize>]| -> Vec<usize> { (0..partner.len()).filter(|k| partner[*k].is_none()).collect() };
    let left = is_left(&partner);
    let mut near = Vec::new();
    for old in &gone {
        let Some(Numbered { body, .. }) = old_body(*old) else { continue };
        near.extend(left.iter().filter(|k| import.bodies.get(**k).is_some_and(|new| same_place(body, &new.body))).map(|k| (*k, *old)));
    }
    let kept: Vec<((usize, usize), usize)> = near
        .iter()
        .copied()
        .zip(carried_on(&near)?)
        .filter_map(|(pair, carried)| {
            let numbered = old_body(pair.1)?.numbers.iter().flatten().count();
            Some((pair, numbered.saturating_sub(carried?.changed.len()))).filter(|(_, kept)| *kept > 0)
        })
        .collect();
    for ((k, old), score) in &kept {
        let best = kept.iter().all(|((other_k, other_old), other)| (other_k == k) == (other_old == old) || other < score);
        if best {
            partner[*k] = Some(*old);
            gone.retain(|slot| slot != old);
        }
    }
    if let ([k], [old]) = (is_left(&partner).as_slice(), gone.as_slice()) {
        partner[*k] = Some(*old);
        gone.clear();
    }

    let mut moved = MovedFaces::default();
    let old_name = |slot: usize| old_names.get(slot).cloned().unwrap_or_default();
    let mut first_free = 0;
    for slot in was.slots() {
        let Some(Numbered { numbers: by_face, .. }) = old_body(slot) else { continue };
        let numbers: Vec<usize> = by_face.into_iter().flatten().collect();
        let next = held.get(slot).map_or(0, |numbers| numbers.next);
        first_free = numbers.iter().map(|n| n.saturating_add(1)).fold(next.max(first_free), usize::max);
        if gone.contains(&slot) {
            moved.changed.push((old_name(slot), numbers));
        }
    }
    let pairs: Vec<(usize, usize)> = partner.iter().enumerate().filter_map(|(k, old)| Some((k, (*old)?))).collect();
    let mut carried: std::collections::HashMap<usize, Option<Carried>> = pairs.iter().map(|(k, _)| *k).zip(carried_on(&pairs)?).collect();
    let mut numbers = Vec::with_capacity(partner.len());
    for (k, old) in partner.iter().enumerate() {
        let Some((old, Numbered { numbers: by_face, .. })) = old.and_then(|old| Some((old, old_body(old)?))) else {
            // A body no version had. What named a face of one that is gone must not find it here.
            let count = import.bodies.get(k).map_or(0, |b| b.body.face_count());
            numbers.push(if gone.is_empty() { FaceNumbers::default() } else { FaceNumbers::fresh(count, first_free) });
            continue;
        };
        let (faces, list) = match carried.remove(&k).flatten() {
            Some(carried) => {
                numbers.push(carried.numbers);
                if !carried.parted.is_empty() {
                    let (name, before) = (f.body_names.get(k).cloned().unwrap_or_default(), old_name(old));
                    if before != name {
                        moved.parted.push((before, carried.parted.clone()));
                    }
                    moved.parted.push((name, carried.parted));
                }
                (carried.changed, &mut moved.changed)
            }
            None => {
                numbers.push(held.get(old).cloned().unwrap_or_default());
                (by_face.into_iter().flatten().collect(), &mut moved.unmatched)
            }
        };
        if !faces.is_empty() {
            let (name, before) = (f.body_names.get(k).cloned().unwrap_or_default(), old_name(old));
            if before != name {
                list.push((before, faces.clone()));
            }
            list.push((name, faces));
        }
    }
    let numbers = if numbers.iter().all(|n| *n == unmoved) {
        LinkedFaceNumbers::default()
    } else {
        let FeatureKind::Import { step, records, .. } = &f.kind else { return None };
        LinkedFaceNumbers { file: file_digest(step, records.as_deref())?, bodies: numbers }
    };
    if f.link_face_numbers != numbers
        && let Some(f) = s.doc_mut().feature_mut(feature)
    {
        f.link_face_numbers = numbers;
    }
    Some(moved)
}

/// The numbers of the faces of Import `feature` that `text` names (`F<feature>:face:<k>`, or
/// `F<feature>:within:<k>` for one of a hollow, alone or within the name of an edge or a piece).
fn face_numbers_in(text: &str, feature: u64) -> impl Iterator<Item = usize> + '_ {
    let stems = [format!("F{feature}:face:"), format!("F{feature}:within:")];
    let at: Vec<(usize, usize)> = stems.iter().flat_map(|stem| text.match_indices(stem).map(|(at, stem)| (at, stem.len()))).collect();
    at.into_iter().filter_map(move |(at, stem)| {
        // `BF2:face:1` is a face of the body `BF2`.
        let whole = !text.get(..at)?.ends_with(|c: char| c.is_alphanumeric());
        let rest = text.get(at + stem..)?;
        let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        rest.get(..digits)?.parse().ok().filter(|_| whole)
    })
}

/// The features of `doc` that name a face of Import `feature` by its number: one of the numbers
/// `changed` gives by body, or any when it is `None`. A feature limited to other bodies is left out.
fn features_on_numbered_faces(doc: &Document, feature: u64, changed: Option<&[(String, Vec<usize>)]>) -> Vec<(u64, String)> {
    if changed.is_some_and(<[_]>::is_empty) {
        return Vec::new();
    }
    doc.features
        .iter()
        .filter(|f| f.id != feature && !matches!(f.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. }))
        .filter(|f| {
            let Ok(text) = serde_json::to_string(f) else { return false };
            face_numbers_in(&text, feature).any(|number| {
                changed.is_none_or(|changed| {
                    changed
                        .iter()
                        .any(|(body, numbers)| numbers.contains(&number) && (f.participants.is_empty() || f.participants.iter().any(|p| p == body)))
                })
            })
        })
        .map(|f| (f.id, f.name.clone()))
        .collect()
}

/// The features of `doc` that name an edge of Import `feature` by the numbers of its two faces,
/// one of the pairs `parted` gives by body. A feature limited to other bodies is left out.
fn features_on_parted_faces(doc: &Document, feature: u64, parted: &[(String, Vec<(usize, usize)>)]) -> Vec<(u64, String)> {
    if parted.is_empty() {
        return Vec::new();
    }
    let names_one = |f: &solidcraft_doc::Feature| {
        let Ok(text) = serde_json::to_string(f) else { return false };
        text.split('"').filter(|name| name.contains('|')).any(|edge| {
            let faces: Vec<usize> = face_numbers_in(edge, feature).collect();
            parted.iter().any(|(body, pairs)| {
                (f.participants.is_empty() || f.participants.iter().any(|p| p == body))
                    && pairs.iter().any(|(a, b)| faces.contains(a) && faces.contains(b))
            })
        })
    };
    doc.features.iter().filter(|f| f.id != feature && names_one(f)).map(|f| (f.id, f.name.clone())).collect()
}

/// The joints and joint origins on occurrences of `comp` that name its linked faces by their
/// number ([`face_numbers_in`]): one of `numbers`, or any when it is `None`. An update can give
/// the number to another face.
fn numbered_references(
    s: &Session,
    index: Option<&OccurrenceComponents>,
    comp: u64,
    feature: u64,
    numbers: Option<&std::collections::BTreeSet<usize>>,
) -> Vec<String> {
    let on = |o: &solidcraft_doc::joints::JointOrigin| {
        part_within(s, index, o.part(), comp)
            && o.snap.face_names().iter().any(|n| face_numbers_in(n, feature).any(|k| numbers.is_none_or(|numbers| numbers.contains(&k))))
    };
    let joints = s.doc.assembly.joints.iter().filter(|j| on(&j.a) || on(&j.b)).map(|j| format!("joint {}", j.name));
    let origins = s.doc.assembly.origins.iter().filter(|o| on(&o.origin)).map(|o| format!("joint origin {}", o.name));
    joints.chain(origins).collect()
}

/// Whether `name` references a linked face of Import feature `feature` (`F<feature>:link:...`,
/// `F<feature>:split:link:...`, or `F<feature>:fold:link:...`).
fn has_link_face(name: &str, feature: u64) -> bool {
    let link = format!("F{feature}:link:");
    let split = format!("F{feature}:split:link:");
    let fold = format!("F{feature}:fold:link:");
    name.trim_start_matches(solidcraft_doc::naming::LEGACY_MARK)
        .split('|')
        .any(|part| part.starts_with(&link) || part.starts_with(&split) || part.starts_with(&fold))
}

/// A joint side on a linked component referencing a linked face (`F<feature>:link:<digest>` or
/// positional tie-numbered `...#<k>`), captured before `component.update_links` replaces the bodies.
struct TieNumberedJointSide {
    joint_id: u64,
    joint_name: String,
    is_a: bool,
    face_name: String,
    tie_numbered: bool,
    before: Option<solidcraft_doc::Mat>,
    before_radius: Option<f64>,
    /// Whether a circle side's rim met the face its `end` names before the update.
    before_end_kept: Option<bool>,
}

/// Snapshot every joint side on occurrences of `comp` that references a positional tie-numbered
/// linked face of `feature`, together with its resolved origin frame before the update.
#[cfg(test)]
fn snapshot_tie_numbered_joints(s: &Session, comp: u64, feature: u64) -> Vec<TieNumberedJointSide> {
    snapshot_linked_joints_in(s, None, comp, feature, false)
}

/// Snapshot joint sides on `feature`'s linked faces before an update: tie-numbered ones, and when
/// `include_hashed` is true, plain `F<feature>:link:<digest>` faces as well.
fn snapshot_linked_joints_in(
    s: &Session,
    index: Option<&OccurrenceComponents>,
    comp: u64,
    feature: u64,
    include_hashed: bool,
) -> Vec<TieNumberedJointSide> {
    let st = s.model.state();
    let linked_face = |o: &solidcraft_doc::joints::JointOrigin| -> Option<(String, bool)> {
        if !part_within(s, index, o.part(), comp) {
            return None;
        }
        let names = o.snap.face_names();
        if let Some(n) = names.iter().find(|n| solidcraft_doc::naming::has_tie_numbered_link_face(n.as_str(), feature)) {
            return Some(((*n).clone(), true));
        }
        if include_hashed && let Some(n) = names.iter().find(|n| has_link_face(n.as_str(), feature)) {
            return Some(((*n).clone(), false));
        }
        None
    };
    let mut out = Vec::new();
    for j in &s.doc.assembly.joints {
        for (is_a, side) in [(true, &j.a), (false, &j.b)] {
            if let Some((face_name, tie_numbered)) = linked_face(side) {
                let before = solidcraft_doc::joints::resolve_origin(&s.doc, &st, side).ok();
                let before_radius = solidcraft_doc::joints::named_round_radius(&s.doc, &st, side);
                let before_end_kept = solidcraft_doc::joints::named_end_kept(&s.doc, &st, side);
                out.push(TieNumberedJointSide {
                    joint_id: j.id,
                    joint_name: j.name.clone(),
                    is_a,
                    face_name,
                    tie_numbered,
                    before,
                    before_radius,
                    before_end_kept,
                });
            }
        }
    }
    out
}

/// Named joint origins on occurrences of `comp` that reference a positional tie-numbered linked
/// face of `feature`.
fn tie_numbered_origin_references(s: &Session, index: Option<&OccurrenceComponents>, comp: u64, feature: u64) -> Vec<String> {
    s.doc
        .assembly
        .origins
        .iter()
        .filter(|o| {
            part_within(s, index, o.origin.part(), comp)
                && o.origin.snap.face_names().iter().any(|n| solidcraft_doc::naming::has_tie_numbered_link_face(n.as_str(), feature))
        })
        .map(|o| format!("joint origin {}", o.name))
        .collect()
}

/// Warnings for joints that still resolve through a linked face after `component.update_links`:
/// positional tie-numbered faces always warn (reporting shift/tilt), while hashed `link:<digest>`
/// faces warn when the named face tilted, changed radius or stopped being round (the linked
/// design may have given that name to another face), or when a circle side moved because its rim
/// no longer meets the face its end names (it then takes the rim nearer its pick, which can be
/// another edge of the hole).
fn tie_numbered_joint_warnings(s: &Session, cname: &str, sides: &[TieNumberedJointSide]) -> Vec<String> {
    let st = s.model.state();
    let mut out = Vec::new();
    for entry in sides {
        let Some(j) = s.doc.assembly.joints.iter().find(|j| j.id == entry.joint_id) else { continue };
        let side = if entry.is_a { &j.a } else { &j.b };
        let Ok(after) = solidcraft_doc::joints::resolve_origin(&s.doc, &st, side) else { continue };
        if !entry.tie_numbered {
            // A face moved along by the update is followed in silence; one of another size or
            // kind, or turned, may be another face the linked design now gives that name.
            let mut changes = Vec::new();
            match (entry.before_radius, solidcraft_doc::joints::named_round_radius(&s.doc, &st, side)) {
                (Some(was), Some(now)) if (now - was).abs() > 1e-3 => {
                    changes.push(format!("is now round with radius {now:.2} mm instead of {was:.2} mm"));
                }
                (Some(_), None) => changes.push("is no longer round (the joint takes a round face beside it)".to_string()),
                _ => {}
            }
            let (dist, deg) = entry.before.map_or((0.0, 0.0), |before| frame_deviation(&before, &after));
            // The face across the rim the joint was on is gone (a boss the hole went through was
            // removed, say): the joint moved to the rim nearer its pick, the same hole's other
            // edge or one at another height, unsaid.
            if entry.before_end_kept == Some(true) && dist > 1e-3 && solidcraft_doc::joints::named_end_kept(&s.doc, &st, side) == Some(false) {
                out.push(format!(
                    "joint {} moved by {dist:.2} mm to another rim of linked face `{}` of {cname}: the face across the rim it was on is gone; pick its edge again",
                    entry.joint_name, entry.face_name
                ));
            }
            if deg > 1.0 {
                changes.push(format!("tilted by {deg:.1}°"));
            }
            if !changes.is_empty() {
                if dist > 1e-3 {
                    changes.push(format!("moved by {dist:.2} mm"));
                }
                out.push(format!(
                    "joint {} is on linked face `{}` of {cname}, which {} in this update: if that is another face now, pick it again",
                    entry.joint_name,
                    entry.face_name,
                    changes.join(", ")
                ));
            }
            continue;
        }
        let moved = entry.before.and_then(|before| {
            let (dx, dy, dz) = (after[3][0] - before[3][0], after[3][1] - before[3][1], after[3][2] - before[3][2]);
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            let dot = before[2][0] * after[2][0] + before[2][1] * after[2][1] + before[2][2] * after[2][2];
            let shifted = dist > 1e-3;
            let tilted = dot < 1.0 - 1e-4;
            (shifted || tilted).then(|| (shifted.then_some(dist), tilted.then(|| dot.clamp(-1.0, 1.0).det_acos().to_degrees())))
        });
        match moved {
            Some((Some(dist), Some(deg))) => out.push(format!(
                "joint {} refers to a positional tie-numbered face of {cname} (`{}`) that shifted by {dist:.2} mm and tilted by {deg:.1}° in this update: check it, and pick its face again",
                entry.joint_name, entry.face_name
            )),
            Some((Some(dist), None)) => out.push(format!(
                "joint {} refers to a positional tie-numbered face of {cname} (`{}`) that shifted by {dist:.2} mm in this update: check it, and pick its face again",
                entry.joint_name, entry.face_name
            )),
            Some((None, Some(deg))) => out.push(format!(
                "joint {} refers to a positional tie-numbered face of {cname} (`{}`) that tilted by {deg:.1}° in this update: check it, and pick its face again",
                entry.joint_name, entry.face_name
            )),
            _ => out.push(format!(
                "joint {} refers to a positional tie-numbered face of {cname} (`{}`), which can shift when sibling faces are added or removed: check it, and pick its face again",
                entry.joint_name, entry.face_name
            )),
        }
    }
    out
}

/// The body names the link's previous import payload produced, read directly from stored
/// `ImportRecords` metadata when present (without rebuilding geometry) or from stored STEP text.
fn old_source_body_names(
    old_step: &str,
    old_records: Option<&solidcraft_kernel::ImportRecords>,
    file: &str,
    naming: solidcraft_io::StepNames,
    flat_names: bool,
) -> Option<Vec<String>> {
    if let Some(records) = old_records {
        return Some(solidcraft_io::records_body_names(records, naming));
    }
    (!old_step.is_empty())
        .then(|| {
            solidcraft_io::step_import_feature_named(old_step.as_bytes(), file, naming).ok().map(|f| {
                match file_names(&f.import, naming, flat_names) {
                    Some(names) => names,
                    None if flat_names => solidcraft_io::flat_body_names(&f.import, &f.body_names),
                    None => f.body_names,
                }
            })
        })
        .flatten()
}

/// The source names `stored` by a link saved before #29450, told in the names a link takes now,
/// or `None` when nothing in them changes. The import named a placeholder body (`Body1`) of a
/// component placed in the linked design after the design (`sub`); such a body now keeps the
/// name the design shows it under (`Body1`), from `new_names`. The import's own names for the
/// bodies `kind` holds give it away: a stored name that the import gives and `new_names` lack is
/// that body, its n-th time stored the n-th body so named. Matching by name then keeps its
/// assembly name, overrides and baseline instead of taking it for a removed body.
fn source_names_as_now(stored: &[String], kind: &FeatureKind, new_names: &[String]) -> Option<Vec<String>> {
    let FeatureKind::Import { records: Some(records), .. } = kind else { return None };
    let imported = solidcraft_io::records_body_names(records, solidcraft_io::StepNames::default());
    if imported.len() != new_names.len() || imported == new_names {
        return None;
    }
    let now: std::collections::HashSet<&str> = new_names.iter().map(String::as_str).collect();
    let mut slots: std::collections::HashMap<&str, Vec<usize>> = std::collections::HashMap::new();
    for (k, name) in imported.iter().enumerate() {
        if !now.contains(name.as_str()) {
            slots.entry(name.as_str()).or_default().push(k);
        }
    }
    let mut seen: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let renamed: Vec<String> = stored
        .iter()
        .map(|name| {
            let Some(at) = slots.get(name.as_str()) else { return name.clone() };
            let n = seen.entry(name.as_str()).or_insert(0);
            let slot = at.get(*n).copied();
            *n += 1;
            slot.map_or_else(|| name.clone(), |k| new_names[k].clone())
        })
        .collect();
    (renamed != stored).then_some(renamed)
}

/// The names a STEP `link` finds its bodies by in the file again: the file's own names where
/// automatic naming gives the bodies the part's (`file_names`), else `body_names`, the names the
/// file's bodies take here.
fn step_source_names(link: &DesignLink, import: &solidcraft_kernel::StepImport, body_names: &[String], flat_names: bool) -> Vec<String> {
    let naming = link.step_names.as_deref().and_then(solidcraft_io::StepNames::parse).unwrap_or_default();
    file_names(import, naming, flat_names).unwrap_or_else(|| body_names.to_vec())
}

/// The names SolidWorks gave the bodies of `import` from their last features (`Chamfer8`), where
/// automatic naming takes the part's name instead (#8196). All bodies of one part share that
/// name, so a link keeps these to tell them apart, as links saved before did.
pub(super) fn file_names(import: &solidcraft_kernel::StepImport, naming: solidcraft_io::StepNames, flat_names: bool) -> Option<Vec<String>> {
    (naming == solidcraft_io::StepNames::Auto).then(|| solidcraft_io::names_with_solidworks_features(import, flat_names)).flatten()
}

/// Result of realigning a linked Import feature's body slots after a source update or relink.
struct RealignedBodies {
    body_names: Vec<String>,
    inherited: Vec<LinkedBodyProperties>,
    removed: Vec<String>,
    /// For each new body slot, the prior slot index it matched (`None` for newly added bodies).
    old_slots: Vec<Option<usize>>,
    /// Number of new slots matched to surviving old slots (`0` means no body survived by name).
    matched_count: usize,
    /// The bodies the linked design renamed, as (slot, new source name, numbered when a body that
    /// went had it here). `body_names` still has the names they have here, for the caller to
    /// rename with all that refers to them. A body with a name of its own here is not listed: it
    /// keeps that name. Only with `same_place`.
    renamed: Vec<(usize, String)>,
}

/// [`realign_linked_bodies_with_records`] by names alone (no new records, no face names).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn realign_linked_bodies(
    old_source_names: &[String],
    old_step: &str,
    old_records: Option<&solidcraft_kernel::ImportRecords>,
    file: &str,
    naming: solidcraft_io::StepNames,
    flat_names: bool,
    old_names: &[String],
    old_inherited: &[LinkedBodyProperties],
    new_names: &[String],
    other_bodies: &std::collections::HashSet<String>,
) -> RealignedBodies {
    realign_linked_bodies_with_records(
        old_source_names,
        old_step,
        old_records,
        None,
        file,
        naming,
        flat_names,
        old_names,
        old_inherited,
        new_names,
        new_names,
        other_bodies,
        &[],
        &[],
        None,
    )
}

/// A body name without the numbers that tell same-named bodies apart (`Pin (2)`, `Pin (Sub:2)`,
/// `Pin (2) (3)` are all `Pin`): which body holds which number follows build order.
fn name_family(name: &str) -> &str {
    let mut base = name.trim();
    while let Some(inner) = base.strip_suffix(')') {
        match inner.rsplit_once(" (") {
            Some((head, tag)) if !head.trim().is_empty() && !tag.contains(['(', ')']) => base = head.trim_end(),
            _ => break,
        }
    }
    base
}

/// The design's own names for the bodies `records` hold, in order; none without records.
fn record_names(records: Option<&solidcraft_kernel::ImportRecords>) -> Vec<&str> {
    records.map_or_else(Vec::new, |r| r.bodies.iter().map(|b| b.name.as_str()).collect())
}

/// The state the linked Import `feature` was last built to, with where in it the body of each of
/// the feature's name slots is.
fn built_link_bodies(s: &Session, feature: u64) -> Option<(std::sync::Arc<solidcraft_doc::ModelState>, std::collections::HashMap<usize, usize>)> {
    let state = s.model.result(feature).filter(|r| r.error.is_none() && !r.skipped && !r.stale)?.state.clone();
    let made: Vec<usize> = state.bodies.iter().enumerate().filter(|(_, b)| b.feature == feature).map(|(i, _)| i).collect();
    let slots = s.doc.feature(feature)?.body_name_slots(made.len()).into_iter().zip(made).collect();
    Some((state, slots))
}

/// Whether the exact boxes of two versions of a linked body overlap: a body edited in its design
/// is still about where it was. No, when either has no exact box.
fn same_place(was: &solidcraft_kernel::Body, now: &solidcraft_kernel::Body) -> bool {
    matches!((was.exact_bounds(), now.exact_bounds()), (Ok(a), Ok(b)) if a.meets(&b))
}

/// For each body of `new_faces`, the body of `old_faces` it shares the most face names with, when
/// each is the other's best match on the names that only one body has on each side.
fn bodies_sharing_faces(old_faces: &[Vec<String>], new_faces: &[Vec<String>]) -> Vec<Option<usize>> {
    use std::collections::{HashMap, HashSet};
    // Each face name to the one body that has it; `None` when several do.
    fn owners(faces: &[Vec<String>]) -> HashMap<&str, Option<usize>> {
        let mut owner: HashMap<&str, Option<usize>> = HashMap::new();
        for (k, names) in faces.iter().enumerate() {
            for name in names.iter().filter(|n| !n.is_empty()) {
                owner.entry(name.as_str()).and_modify(|o| *o = o.filter(|was| *was == k)).or_insert(Some(k));
            }
        }
        owner
    }
    // The body of `to` that shares the most of `from`'s face names, when one does more than any other.
    fn best(names: &[String], own: usize, from: &HashMap<&str, Option<usize>>, to: &HashMap<&str, Option<usize>>) -> Option<usize> {
        let mut votes: HashMap<usize, usize> = HashMap::new();
        let mut seen: HashSet<&str> = HashSet::new();
        for name in names.iter().filter(|n| !n.is_empty()) {
            if seen.insert(name.as_str())
                && from.get(name.as_str()) == Some(&Some(own))
                && let Some(Some(k)) = to.get(name.as_str())
            {
                *votes.entry(*k).or_insert(0) += 1;
            }
        }
        let top = votes.values().copied().max()?;
        let mut leaders = votes.iter().filter(|(_, n)| **n == top).map(|(k, _)| *k);
        let first = leaders.next();
        if leaders.next().is_some() { None } else { first }
    }
    let (old_owner, new_owner) = (owners(old_faces), owners(new_faces));
    new_faces
        .iter()
        .enumerate()
        .map(|(j, names)| {
            let k = best(names, j, &new_owner, &old_owner)?;
            (best(&old_faces[k], k, &old_owner, &new_owner) == Some(j)).then_some(k)
        })
        .collect()
}

/// For each body of a linked design's new version, the body of the old version that is the same
/// body, told by the names the design gives their faces (`old_faces` / `new_faces`, by body).
/// Those names hold the numbers of the design's features, so they follow a body whatever name or
/// numbered suffix it has now. A pair is kept when each body is the other's best match on face
/// names that only one body has on each side, and both bodies' names are the same but for such
/// a suffix: two unrelated designs number their features alike, so their faces alone prove
/// nothing. For the same reason a pair yields to an exact name still carried by an unpaired body
/// on the other side, unless the design's own name for the body (`old_raw` / `new_raw`, as its
/// records hold it) is the same on both and no other body's: that number passed to it when a body
/// before it was deleted. Nothing is paired where either side has no face names.
fn same_bodies_by_faces(
    old_faces: &[Vec<String>],
    new_faces: &[Vec<String>],
    old_source: &[String],
    new_names: &[String],
    old_raw: &[&str],
    new_raw: &[&str],
) -> Vec<Option<usize>> {
    use std::collections::HashSet;
    if old_faces.len() != old_source.len() || new_faces.len() != new_names.len() || old_faces.is_empty() || new_faces.is_empty() {
        return Vec::new();
    }
    let mut pairs: Vec<Option<usize>> = bodies_sharing_faces(old_faces, new_faces)
        .into_iter()
        .enumerate()
        .map(|(j, pair)| {
            let family = name_family(&new_names[j]);
            pair.filter(|k| !family.is_empty() && family == name_family(&old_source[*k]))
        })
        .collect();
    let only = |names: &[&str], name: &str| names.iter().filter(|n| **n == name).count() == 1;
    let confirmed: Vec<bool> = pairs
        .iter()
        .enumerate()
        .map(|(j, pair)| {
            let was = pair.and_then(|k| old_raw.get(k)).filter(|was| !was.is_empty() && old_raw.len() == old_source.len());
            was.is_some_and(|was| new_raw.len() == new_names.len() && new_raw.get(j) == Some(was) && only(old_raw, was) && only(new_raw, was))
        })
        .collect();
    // A name that a body left unpaired still carries on the other side is the better witness:
    // the old body's exact name on a new body the faces don't pair (a body added in place of
    // it, or another design whose features happen to be numbered alike), or the new body's
    // exact name on an unpaired old body. Such a pair is left to the names. Dropping a pair can
    // leave another name unpaired, so this runs until nothing changes.
    loop {
        let paired_old: HashSet<usize> = pairs.iter().flatten().copied().collect();
        let unpaired_new: HashSet<&str> = new_names.iter().zip(&pairs).filter(|(_, p)| p.is_none()).map(|(n, _)| n.as_str()).collect();
        let unpaired_old: HashSet<&str> = old_source.iter().enumerate().filter(|(k, _)| !paired_old.contains(k)).map(|(_, n)| n.as_str()).collect();
        let mut dropped = false;
        for (j, pair) in pairs.iter_mut().enumerate() {
            if let Some(k) = *pair
                && confirmed.get(j) != Some(&true)
                && (unpaired_new.contains(old_source[k].as_str()) || unpaired_old.contains(new_names[j].as_str()))
            {
                *pair = None;
                dropped = true;
            }
        }
        if !dropped {
            return pairs;
        }
    }
}

/// Match each body of a linked design (for both changed and unchanged body counts) to its prior
/// slot, if any. Surviving bodies keep their stored assembly name and inherited baseline
/// (preserving local renames and overrides); unmatched new bodies get their new source name
/// (disambiguated against all prior assembly names and other features' bodies) and a fresh
/// baseline (`LinkedBodyProperties::default()`) so [`inherit_properties`] takes the source's
/// material and appearance rather than inheriting a deleted body's name or overrides.
///
/// A body that the names the design gives its faces show to be the same one
/// (`old_faces` / `new_faces`, by body, as `Feature::link_faces` holds them) is matched first,
/// whatever its name ([`same_bodies_by_faces`]): a numbered name (`Pin (2)`) that passed to
/// another body in the design doesn't take this body's assembly name, overrides and baseline
/// with it. The rest match by source name, then by the raw solid name in `new_records`.
///
/// `given_names` are the names a design gives the new bodies: `new_names`, but for a STEP file's
/// bodies that are named after their part and matched by the file's own names
/// ([`step_source_names`]).
///
/// `same_place` is given when the link reads the design it read before: whether an old and a new
/// body (by slot) overlap. A body left unmatched is then a renamed one when its faces and its
/// place say so ([`RealignedBodies::renamed`]).
#[allow(clippy::too_many_arguments)]
fn realign_linked_bodies_with_records(
    old_source_names: &[String],
    old_step: &str,
    old_records: Option<&solidcraft_kernel::ImportRecords>,
    new_records: Option<&solidcraft_kernel::ImportRecords>,
    file: &str,
    naming: solidcraft_io::StepNames,
    flat_names: bool,
    old_names: &[String],
    old_inherited: &[LinkedBodyProperties],
    new_names: &[String],
    given_names: &[String],
    other_bodies: &std::collections::HashSet<String>,
    old_faces: &[Vec<String>],
    new_faces: &[Vec<String>],
    same_place: Option<&dyn Fn(usize, usize) -> bool>,
) -> RealignedBodies {
    let parsed_source: Option<Vec<String>>;
    let old_source: Option<&[String]> = if !old_source_names.is_empty() && old_source_names.len() == old_names.len() {
        Some(old_source_names)
    } else {
        parsed_source = old_source_body_names(old_step, old_records, file, naming, flat_names).filter(|was| was.len() == old_names.len());
        parsed_source.as_deref()
    };
    let same_bodies = old_source
        .map(|src| same_bodies_by_faces(old_faces, new_faces, src, new_names, &record_names(old_records), &record_names(new_records)))
        .unwrap_or_default();
    let same_body = |j: usize| same_bodies.get(j).copied().flatten();

    if let Some(src) = old_source
        && src == new_names
        && (0..new_names.len()).all(|j| same_body(j).is_none_or(|k| k == j))
    {
        return RealignedBodies {
            body_names: old_names.to_vec(),
            inherited: old_inherited.to_vec(),
            removed: Vec::new(),
            old_slots: (0..new_names.len()).map(Some).collect(),
            matched_count: new_names.len(),
            renamed: Vec::new(),
        };
    }

    // Legacy files without recorded source names (or old STEP text / records) and an unchanged body
    // count: keep `old_names` and `old_inherited` untouched so local assembly renames such as
    // `[A, B]` -> `[Mount, A]` are never mis-mapped onto swapped overrides when old source order
    // is unknown — except when `old_names` and `new_names` are a non-trivial multiset permutation
    // (exact same non-empty body names, reordered). In that case falling through realigns each
    // body's name and inherited properties onto its new slot cleanly.
    let same_name_permutation = if old_source.is_none() && old_names.len() == new_names.len() && old_names != new_names {
        let mut old_sorted: Vec<&str> = old_names.iter().map(String::as_str).collect();
        let mut new_sorted: Vec<&str> = new_names.iter().map(String::as_str).collect();
        old_sorted.sort_unstable();
        new_sorted.sort_unstable();
        old_sorted.iter().all(|n| !n.is_empty()) && old_sorted == new_sorted
    } else {
        false
    };
    if old_source.is_none() && old_names.len() == new_names.len() && !same_name_permutation {
        return RealignedBodies {
            body_names: old_names.to_vec(),
            inherited: old_inherited.to_vec(),
            removed: Vec::new(),
            old_slots: (0..new_names.len()).map(Some).collect(),
            matched_count: 0,
            renamed: Vec::new(),
        };
    }

    let source = old_source.unwrap_or(old_names);
    let mut old_slots: std::collections::HashMap<&str, Vec<usize>> = std::collections::HashMap::new();
    for (k, name) in source.iter().enumerate() {
        if !name.is_empty() {
            old_slots.entry(name.as_str()).or_default().push(k);
        }
    }

    let mut seen_new: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let mut claimed = std::collections::HashSet::new();
    let mut claimed_names = std::collections::HashSet::new();
    // (old_slot, kept_assembly_name)
    let mut matches: Vec<Option<(usize, Option<String>)>> = Vec::with_capacity(new_names.len());

    // Pass 0: a body its faces show to be the same one keeps its slot, so its old name can't
    // match another body below.
    for k in (0..new_names.len()).filter_map(same_body) {
        claimed.insert(k);
    }

    // Pass 1: resolve every surviving body first so its stored assembly name is reserved before
    // any unmatched new body is named. Deterministic nth-occurrence matching pairs duplicate
    // source names (e.g. multiple bodies named "Bolt") in order.
    for (j, name) in new_names.iter().enumerate() {
        if let Some(k) = same_body(j) {
            let kept_name = old_names.get(k).filter(|n| !n.is_empty()).cloned();
            if let Some(ref kept) = kept_name {
                claimed_names.insert(kept.clone());
            }
            matches.push(Some((k, kept_name)));
            continue;
        }
        let occ = if name.is_empty() {
            None
        } else {
            let entry = seen_new.entry(name.as_str()).or_insert(0);
            let current = *entry;
            *entry += 1;
            Some(current)
        };
        let matched = occ.and_then(|idx| old_slots.get(name.as_str()).and_then(|slots| slots.get(idx)).copied()).filter(|k| claimed.insert(*k));
        if let Some(k) = matched {
            let kept_name = old_names.get(k).filter(|n| !n.is_empty()).cloned();
            if let Some(ref kept) = kept_name {
                claimed_names.insert(kept.clone());
            }
            matches.push(Some((k, kept_name)));
        } else {
            matches.push(None);
        }
    }

    // Pass 1b: when relinking a `.sc` design whose filename changed (e.g. `Battery.sc` ->
    // `Battery PAP 20 B3.sc`), generic solid names such as `Body3` take the file stem under
    // `StepNames::Auto`, so Pass 1a sees `"Battery"` vs `"Battery PAP 20 B3"`. Match any still-
    // unmatched slot by the raw solid name stored in the native B-rep records (falling back to
    // `old_names` for legacy STEP-backed links) so the body keeps its assembly name, overrides,
    // and hidden visibility instead of being replaced with the new filename (#28246).
    if let Some(new_recs) = new_records.filter(|r| r.bodies.len() == new_names.len()) {
        let old_solids: Vec<&str> = match old_records.filter(|r| r.bodies.len() == old_names.len()) {
            Some(old_recs) => old_recs.bodies.iter().map(|b| b.name.as_str()).collect(),
            None => old_names.iter().map(String::as_str).collect(),
        };
        for (j, slot) in matches.iter_mut().enumerate() {
            if slot.is_some() {
                continue;
            }
            let raw = new_recs.bodies[j].name.as_str();
            if raw.is_empty() {
                continue;
            }
            if let Some(k) = (0..old_solids.len()).find(|k| !claimed.contains(k) && old_solids[*k] == raw) {
                claimed.insert(k);
                let kept_name = old_names.get(k).filter(|n| !n.is_empty()).cloned();
                if let Some(ref kept) = kept_name {
                    claimed_names.insert(kept.clone());
                }
                *slot = Some((k, kept_name));
            }
        }
    }

    // Pass 1c: the design a link reads again may have renamed a body. A name that went and a name
    // that came are one body when their faces pair them and they are in the same place: the
    // names alone could be a deleted body's and a new one's. With fewer bodies than before, some
    // were deleted, and no name that went is taken for a renamed one.
    let mut renamed = Vec::new();
    if let Some(same_place) = same_place
        && let Some(src) = old_source
        && old_faces.len() == src.len()
        && new_faces.len() == new_names.len()
        && new_names.len() >= src.len()
        && matches.iter().any(Option::is_none)
    {
        for (j, pair) in bodies_sharing_faces(old_faces, new_faces).into_iter().enumerate() {
            if let Some(k) = pair
                && matches[j].is_none()
                && !claimed.contains(&k)
                && !new_names[j].is_empty()
                && !old_names[k].is_empty()
                && same_place(k, j)
            {
                claimed.insert(k);
                claimed_names.insert(old_names[k].clone());
                matches[j] = Some((k, Some(old_names[k].clone())));
                if name_family(&old_names[k]) == name_family(&src[k]) {
                    renamed.push((j, new_names[j].clone()));
                }
            }
        }
    }

    // Pass 2: assign surviving bodies their effective names and baselines; give unmatched new
    // bodies a fresh baseline and a name that cannot collide with any prior assembly name
    // (including removed bodies' local names) or another feature's body.
    let mut reserved = claimed_names.clone();
    reserved.extend(old_names.iter().filter(|n| !n.is_empty()).cloned());
    reserved.extend(other_bodies.iter().cloned());
    let mut next_names = Vec::with_capacity(new_names.len());
    let mut next_inherited = Vec::with_capacity(new_names.len());
    let disambiguate = |name: &String, reserved: &mut std::collections::HashSet<String>| -> String {
        let assigned = if !name.is_empty() && reserved.contains(name.as_str()) {
            (2usize..).map(|n| format!("{name} ({n})")).find(|candidate| !reserved.contains(candidate.as_str())).unwrap_or_else(|| name.clone())
        } else {
            name.clone()
        };
        if !assigned.is_empty() {
            reserved.insert(assigned.clone());
        }
        assigned
    };
    let old_slot_map: Vec<Option<usize>> = matches.iter().map(|m| m.as_ref().map(|(k, _)| *k)).collect();
    for (name, matched) in given_names.iter().zip(matches) {
        if let Some((k, kept_name)) = matched {
            let assigned = kept_name.unwrap_or_else(|| disambiguate(name, &mut reserved));
            next_names.push(assigned);
            next_inherited.push(old_inherited.get(k).cloned().unwrap_or_default());
        } else {
            next_names.push(disambiguate(name, &mut reserved));
            next_inherited.push(LinkedBodyProperties::default());
        }
    }

    // Only prune unmatched old names when we have the old source names (recorded `source_names` or
    // parsed `old_step` / `old_records`) to prove which source bodies actually disappeared; without
    // them (e.g. a legacy design saved without `source_names` or linked bodies), a surviving body
    // stored under a renamed/disambiguated assembly name would appear unmatched and must keep its
    // local overrides.
    let removed: Vec<String> = if old_source.is_some() {
        old_names
            .iter()
            .enumerate()
            .filter(|(k, name)| !claimed.contains(k) && !name.is_empty() && !claimed_names.contains(name.as_str()))
            .map(|(_, name)| name.clone())
            .collect()
    } else {
        Vec::new()
    };

    // A feature here can still name a body that went: a renamed one doesn't take that name.
    for (_, name) in &mut renamed {
        if removed.contains(name) {
            *name = disambiguate(name, &mut reserved);
        }
    }

    RealignedBodies { body_names: next_names, inherited: next_inherited, removed, old_slots: old_slot_map, matched_count: claimed.len(), renamed }
}

/// Map each non-empty name that appears exactly once in `names` to its slot index.
fn unique_name_slots(names: &[String]) -> std::collections::HashMap<&str, usize> {
    let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for name in names {
        if !name.is_empty() {
            *counts.entry(name.as_str()).or_insert(0) += 1;
        }
    }
    names.iter().enumerate().filter(|(_, name)| counts.get(name.as_str()) == Some(&1)).map(|(k, name)| (name.as_str(), k)).collect()
}

/// Effective per-slot body names produced by `feature` in the current evaluated model (falling
/// back to stored `f.body_names` for skipped or unevaluated slots), plus all body names currently
/// owned by other features.
fn feature_body_context(s: &Session, feature: u64) -> (Vec<String>, std::collections::HashSet<String>) {
    feature_body_context_excluding(s, feature, &std::collections::HashSet::new())
}

/// [`feature_body_context`], skipping stale `s.model` bodies for features already realigned in the
/// current batch whose updated `f.body_names` in `s.doc` already hold their effective names.
fn feature_body_context_excluding(
    s: &Session,
    feature: u64,
    stale_model_features: &std::collections::HashSet<u64>,
) -> (Vec<String>, std::collections::HashSet<String>) {
    let mut effective = s.doc.feature(feature).map(|f| f.body_names.clone()).unwrap_or_default();
    if let Some(f) = s.doc.feature(feature)
        && let Some(r) = s.model.result(feature).filter(|r| r.error.is_none() && !r.skipped && !r.stale)
    {
        let made: Vec<String> = r.state.bodies.iter().filter(|b| b.feature == feature).map(|b| b.name.clone()).collect();
        let slots = f.body_name_slots(made.len());
        if let Some(last) = slots.last().copied()
            && effective.len() <= last
        {
            effective.resize(last + 1, String::new());
        }
        for (slot, name) in slots.into_iter().zip(made) {
            if let Some(entry) = effective.get_mut(slot) {
                *entry = name;
            }
        }
    }
    let mut other_bodies: std::collections::HashSet<String> = s
        .model
        .state()
        .bodies
        .iter()
        .filter(|b| b.feature != feature && !stale_model_features.contains(&b.feature))
        .map(|b| b.name.clone())
        .collect();
    for f in &s.doc.features {
        if f.id != feature {
            other_bodies.extend(f.body_names.iter().filter(|n| !n.is_empty()).cloned());
        }
    }
    (effective, other_bodies)
}

/// When a link has no stored or evaluated body names yet (e.g. a file saved without linked bodies
/// and empty `body_names`), keep its existing `inherited` baseline when the body count still
/// matches; if the count changed, keep baselines only for slots whose names already exist in
/// `doc.materials` and give brand-new body names a fresh baseline so they inherit from the source.
fn realign_unpinned_inherited(doc: &Document, old_inherited: &[LinkedBodyProperties], new_names: &[String]) -> Option<Vec<LinkedBodyProperties>> {
    if old_inherited.is_empty() || old_inherited.len() == new_names.len() {
        return None;
    }
    Some(
        new_names
            .iter()
            .enumerate()
            .map(
                |(i, name)| {
                    if doc.materials.contains_key(name) { old_inherited.get(i).cloned().unwrap_or_default() } else { LinkedBodyProperties::default() }
                },
            )
            .collect(),
    )
}

/// Remove per-body material, appearance and metadata entries for bodies that a linked feature no
/// longer builds, leaving any name still owned by another feature or `body_components` alone.
/// The `removed` bodies of the Import `feature` whose names nothing else in `doc` still uses:
/// the ones [`remove_stale_body_properties`] clears.
fn stale_body_names<'a>(
    doc: &Document,
    feature: u64,
    removed: &'a [String],
    other_bodies: &std::collections::HashSet<String>,
) -> std::collections::HashSet<&'a str> {
    let still_used: std::collections::HashSet<&str> = doc
        .features
        .iter()
        .filter(|f| f.id != feature)
        .flat_map(|f| f.stored_body_names().map(String::as_str))
        .chain(other_bodies.iter().map(String::as_str))
        .chain(doc.body_components.keys().map(String::as_str))
        .collect();
    removed.iter().map(String::as_str).filter(|name| !still_used.contains(name)).collect()
}

fn remove_stale_body_properties(doc: &mut Document, feature: u64, removed: &[String], other_bodies: &std::collections::HashSet<String>) {
    if removed.is_empty() {
        return;
    }
    let stale = stale_body_names(doc, feature, removed, other_bodies);
    if stale.is_empty() {
        return;
    }
    doc.materials.retain(|name, _| !stale.contains(name.as_str()));
    doc.appearances.bodies.retain(|name, _| !stale.contains(name.as_str()));
    doc.identification.bodies.retain(|name, _| !stale.contains(name.as_str()));
    doc.appearances.faces.retain(|face| !stale.contains(face.body.as_str()));
    doc.collision_shapes.retain(|name, _| !stale.contains(name.as_str()));
    doc.body_visual_styles.retain(|name, _| !stale.contains(name.as_str()));
    doc.massless_bodies.retain(|name| !stale.contains(name.as_str()));
    doc.body_masses.retain(|name, _| !stale.contains(name.as_str()));
    doc.print_faces.retain(|name, _| !stale.contains(name.as_str()));
    doc.plastic.assigned.retain(|name, _| !stale.contains(name.as_str()));
    for g in doc.browser_groups.iter_mut().filter(|g| g.folder == "bodies") {
        g.items.retain(|entry| entry.as_item().is_none_or(|name| !stale.contains(name)));
    }
}

/// `component.relink`: a linked component shows the design at `path` instead, in all its
/// placements, or with `occurrence` in that placement only.
fn relink(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.relink";
    let comp = component_key(s, p, "component", cmd)?;
    let link = s.doc.links.get(&comp).cloned().ok_or_else(|| bad(cmd, "that component is not linked to a design"))?;
    if !link.is_design() {
        return Err(bad(
            cmd,
            "this is the link of an imported file (STEP or an importer plugin's), not of a design: break the link and insert the new file",
        ));
    }
    if !matches!(s.doc.feature(link.feature), Some(f) if f.component == comp && matches!(f.kind, FeatureKind::Import { .. })) {
        return Err(bad(cmd, "the linked bodies are gone; break the link or insert the design again"));
    }
    let given = str_(p, "path").filter(|x| !x.trim().is_empty() && x.len() < 4096).ok_or_else(|| bad(cmd, "`path` is required"))?;
    let sync = match p.get("names") {
        None => false,
        Some(Value::String(n)) if n == "keep" => false,
        Some(Value::String(n)) if n == "sync" => true,
        Some(_) => return Err(bad(cmd, "`names` must be \"keep\" or \"sync\"")),
    };
    let file = absolute(Path::new(given));
    // Any design Insert Design takes: a .sc container (or a legacy one) or a plain JSON design.
    if !solidcraft_io::is_design_path(given) {
        return Err(bad(cmd, "choose a saved design (.sc or .json)"));
    }
    // A network or device path is judged from its text before the disk is asked anything.
    link_refused(s.path.as_deref(), given).map_err(|e| bad(cmd, e.to_string()))?;
    let same_source = same_link_source(s, &link, &file);
    let selection = configuration_key(p, if same_source { link.configuration } else { None }, cmd)?;
    let expected_identity = expected_configuration_identity(p, cmd)?;
    // The same path, an alias of this assembly, or a design that links back to it by any chain
    // is refused: the one cycle rule Insert Design and Update Links use too.
    let bytes = read_link_checked(&file, s.path.as_deref()).map_err(|e| match e {
        EngineError::LinkCycle { .. } => e,
        _ => bad(cmd, e.to_string()),
    })?;
    let configuration = configuration_id(&bytes, selection, expected_identity).map_err(|e| bad(cmd, e.to_string()))?;
    let no_parameters = std::collections::BTreeMap::new();
    let configuration = with_parameters(configuration, &link_parameters(p, if same_source { &link.parameters } else { &no_parameters }, cmd)?);
    if same_source && p.get("configuration").is_none() && configuration.and_then(|c| c.identity) != link.configuration_identity {
        return Err(bad(cmd, "the selected configuration was replaced; select a configuration again"));
    }
    // How the link keeps the design: as it does now, unless told otherwise.
    let keep = keep_param(p, tree::Keep::of(link.tree.as_ref()), cmd)?;
    if let Some(occurrence) = lone_placement(s, p, comp, cmd)? {
        return relink_placement(s, comp, &link, occurrence, given, &file, configuration, keep);
    }
    // The joints and poses to compare with are read before anything changes, so a joint that
    // binds to the wrong face, or a placement that shifts, is named afterwards.
    let relink_joints_before = snapshot_relink_joints(s, comp, None);
    let poses_before = snapshot_occurrence_poses(s);
    let records_before = RelinkRecords::of(s);
    let (path, geometry_changed, mut warnings, _) = take_design(s, comp, &link, &file, configuration, keep, sync, cmd)?;
    // Every joint and motion link the relink removed is named, with why.
    let (removed_joints, removed_motion_links) = records_before.removed(s, &mut warnings);
    // Report the solver's diagnostics and any per-joint frame deviations or occurrence pose
    // displacements caused by the relink. A resolved joint can still bind to the wrong face
    // when a new source reuses the same carried face name; the deviation check catches that.
    let (mut joint_errors, joint_conflicts) = joint_diagnostics(s, &mut warnings);
    let joint_deviations = relink_joint_deviations(s, &relink_joints_before, &mut warnings, &mut joint_errors);
    let moved_occurrences = relink_moved_occurrences(s, &poses_before, &mut warnings);
    // A link to a design that came from this session had no file: it names none.
    let previous_path = if link.path.is_empty() { String::new() } else { stored(s.path.as_deref(), &resolve(s.path.as_deref(), &link.path)) };
    reply(
        cmd,
        RelinkResult {
            component: comp,
            previous_component: None,
            occurrence: None,
            feature: link.feature,
            path,
            previous_path,
            geometry_changed,
            warnings,
            joint_errors,
            joint_conflicts,
            joint_deviations,
            moved_occurrences,
            removed_joints,
            removed_motion_links,
            param_warnings: Vec::new(),
        },
    )
}

/// The joints and motion links of the design before a relink, read so the ones it removes can be
/// named afterwards.
struct RelinkRecords {
    /// Each joint: id, name and the occurrences it needs.
    joints: Vec<(u64, String, Vec<u64>)>,
    /// Each motion link: its joints and the values of theirs it ties.
    links: Vec<(u64, usize, u64, usize)>,
    /// Each joint's values, by name (`angle`, `distance`), as its kind gives them.
    values: std::collections::BTreeMap<u64, &'static [&'static str]>,
    occurrences: std::collections::BTreeMap<u64, String>,
}

impl RelinkRecords {
    fn of(s: &Session) -> Self {
        let joints = s.doc.assembly.joints.iter().map(|j| (j.id, j.name.clone(), j.a.occurrences().chain(j.b.occurrences()).collect())).collect();
        let links = s.doc.assembly.links.iter().map(|l| (l.a, l.ia, l.b, l.ib)).collect();
        let values = s.doc.assembly.joints.iter().map(|j| (j.id, j.kind.dofs())).collect();
        let occurrences = s.doc.occurrences.iter().map(|o| (o.id, o.name.clone())).collect();
        RelinkRecords { joints, links, values, occurrences }
    }

    /// The joints and motion links that were there before and are gone now, with why. Each is
    /// named in `warnings` too, unless a warning already says that joint went.
    fn removed(&self, s: &Session, warnings: &mut Vec<String>) -> (Vec<JointDiagnostic>, Vec<RemovedMotionLink>) {
        let alive: std::collections::BTreeSet<u64> = s.doc.assembly.joints.iter().map(|j| j.id).collect();
        let placed: std::collections::BTreeSet<u64> = s.doc.occurrences.iter().map(|o| o.id).collect();
        let mut joints = Vec::new();
        for (id, name, needs) in self.joints.iter().filter(|(id, ..)| !alive.contains(id)) {
            let mut gone: Vec<&str> =
                needs.iter().filter(|o| !placed.contains(o)).map(|o| self.occurrences.get(o).map_or("an occurrence", String::as_str)).collect();
            gone.sort_unstable();
            gone.dedup();
            let why = if gone.is_empty() {
                "the linked design no longer has this joint here".to_string()
            } else {
                format!("the part it was on ({}) is no longer in the linked design", gone.join(", "))
            };
            // The sync of a link that keeps its design's components names those already.
            let named = format!("joint {name} went with the component it was on");
            if !warnings.iter().any(|w| w.starts_with(&named)) {
                warnings.push(format!("joint {name} was removed: {why}"));
            }
            joints.push(JointDiagnostic { joint: *id, name: name.clone(), why });
        }
        let name_of = |id: u64| self.joints.iter().find(|(j, ..)| *j == id).map_or_else(String::new, |(_, name, _)| name.clone());
        let now: std::collections::BTreeSet<(u64, usize, u64, usize)> = s.doc.assembly.links.iter().map(|l| (l.a, l.ia, l.b, l.ib)).collect();
        let mut links = Vec::new();
        for &(a, ia, b, ib) in &self.links {
            if now.contains(&(a, ia, b, ib)) {
                continue;
            }
            let (a_name, b_name) = (name_of(a), name_of(b));
            let lost: Vec<&str> =
                [(a, a_name.as_str()), (b, b_name.as_str())].into_iter().filter(|(id, _)| !alive.contains(id)).map(|(_, n)| n).collect();
            let why = if lost.is_empty() {
                "the linked design no longer has this motion link".to_string()
            } else {
                format!("it went with joint {}", lost.join(" and "))
            };
            // Two links between the same joints tie different values: name the values too.
            let value =
                |joint: u64, i: usize| self.values.get(&joint).and_then(|v| v.get(i)).map_or_else(|| format!("value {i}"), |v| (*v).to_string());
            let (a_value, b_value) = (value(a, ia), value(b, ib));
            warnings.push(format!("motion link {a_name} ({a_value}) -> {b_name} ({b_value}) was removed: {why}"));
            links.push(RemovedMotionLink { a, ia, a_name, b, ib, b_name, why });
        }
        (joints, links)
    }
}

/// Rename the bodies of the linked Import `feature` that are still in the model to the name
/// `target` gives their slot, with all that refers to them, as `body.rename` does.
fn rename_linked_slots<'a>(s: &mut Session, cmd: &str, feature: u64, target: impl Fn(usize) -> Option<&'a str>, warnings: &mut Vec<String>) {
    // The feature's own build result names every body it made, in build order, which is what the
    // stored name slots follow; a later feature may have removed some of them from the model.
    let made: Vec<String> =
        s.model.result(feature).map(|r| r.state.bodies.iter().filter(|b| b.feature == feature).map(|b| b.name.clone()).collect()).unwrap_or_default();
    let slots = s.doc.feature(feature).map(|f| f.body_name_slots(made.len())).unwrap_or_default();
    let alive: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == feature).map(|b| b.name.clone()).collect();
    let candidates: Vec<(String, usize, String)> = made
        .iter()
        .zip(slots)
        .filter(|(name, _)| alive.contains(name))
        .filter_map(|(old, slot)| {
            let target = target(slot).map(str::trim).filter(|n| !n.is_empty())?;
            (old != target).then(|| (old.clone(), slot, target.to_string()))
        })
        .collect();
    // One pass and one refresh for all accepted renames.
    super::browser::rename_import_bodies_batch(s, cmd, feature, &candidates, warnings);
}

/// `names: "sync"`: the linked bodies, by position, take the names the new source gives them,
/// through the rename `body.rename` does, so the materials, appearances and later features that
/// name a body follow it. A body whose new name another body has takes the first free
/// `name (2)`, `name (3)`…, as Insert Design names it, and is reported. The linked feature takes
/// the source design's name when it still has the component's (the pair Insert Design makes); the
/// component keeps its name.
fn sync_names(s: &mut Session, comp: u64, feature: u64, source_name: &str, source: &[String], warnings: &mut Vec<String>) {
    // Syncing linked bodies' names doesn't move a body local history removed (#28147).
    rename_linked_slots(s, "component.relink", feature, |slot| source.get(slot).map(String::as_str), warnings);
    let name = source_name.trim();
    let own = s.doc.components.iter().find(|c| c.id == comp).map(|c| c.name.clone());
    let taken = s.doc.features.iter().any(|f| f.name == name && f.id != feature);
    if !name.is_empty()
        && !taken
        && let Some(f) = s.doc_mut().feature_mut(feature).filter(|f| Some(&f.name) == own.as_ref())
    {
        f.name = name.to_string();
    }
}

/// The solver's joint errors and conflicts after a relink: added to `warnings`, and as rows.
fn joint_diagnostics(s: &Session, warnings: &mut Vec<String>) -> (Vec<JointDiagnostic>, Vec<JointDiagnostic>) {
    let sol = solidcraft_doc::joints::solve_holding_with_analysis(
        &s.doc,
        &s.model.state(),
        &std::collections::BTreeMap::new(),
        solidcraft_doc::joints::Analysis::Placement,
    );
    for (_, name, why) in sol.errors.iter().chain(&sol.conflicts) {
        warnings.push(format!("joint {name}: {why}"));
    }
    let rows = |rows: &[(u64, String, String)]| {
        rows.iter().map(|(joint, name, why)| JointDiagnostic { joint: *joint, name: name.clone(), why: why.clone() }).collect()
    };
    (rows(&sol.errors), rows(&sol.conflicts))
}

/// Thresholds for reporting joint frame deviations and occurrence pose shifts after `component.relink`.
const RELINK_SHIFT_TOL_MM: f64 = 1e-3;
const RELINK_ANGLE_TOL_DEG: f64 = 0.1;
/// Normal/axis rotation (degrees) at or above which a re-resolved face is flagged as incompatible
/// (e.g., a perpendicular or opposite face carrying the same carried link face name).
const RELINK_INCOMPATIBLE_ANGLE_DEG: f64 = 45.0;

/// A resolved joint side on a linked component (or single placement), captured before `component.relink`.
struct RelinkJointSnapshot {
    joint_id: u64,
    joint_name: String,
    is_a: bool,
    before: solidcraft_doc::Mat,
}

/// Snapshot every unsuppressed joint side whose snap resolves on `comp` (or on `occurrence` alone
/// when relinking one placement of several).
fn snapshot_relink_joints(s: &Session, comp: u64, occurrence: Option<u64>) -> Vec<RelinkJointSnapshot> {
    let st = s.model.state();
    let matches_side = |side: &solidcraft_doc::joints::JointOrigin| match occurrence {
        Some(occ) => side.part() == occ || side.occurrences().any(|id| id == occ),
        None => s.doc.occurrences.iter().any(|x| x.id == side.part() && s.doc.component_within(x.component, comp)),
    };
    let mut out = Vec::new();
    for j in &s.doc.assembly.joints {
        if j.suppressed {
            continue;
        }
        for (is_a, side) in [(true, &j.a), (false, &j.b)] {
            if matches_side(side)
                && let Ok(before) = solidcraft_doc::joints::resolve_origin(&s.doc, &st, side)
            {
                out.push(RelinkJointSnapshot { joint_id: j.id, joint_name: j.name.clone(), is_a, before });
            }
        }
    }
    out
}

/// Snapshot every occurrence's world transform before `component.relink`.
fn snapshot_occurrence_poses(s: &Session) -> Vec<(u64, String, solidcraft_doc::Mat)> {
    s.doc.occurrences.iter().map(|o| (o.id, o.name.clone(), solidcraft_doc::joints::occurrence_world(&s.doc, o.id))).collect()
}

/// How far two resolved origin frames differ: (origin shift mm, Z-axis angle deg).
fn frame_deviation(before: &solidcraft_doc::Mat, after: &solidcraft_doc::Mat) -> (f64, f64) {
    solidcraft_kernel::frame_z_deviation(before, after)
}

/// How far two rigid world transforms differ: (translation mm, rotation deg).
fn pose_delta(a: &solidcraft_doc::Mat, b: &solidcraft_doc::Mat) -> (f64, f64) {
    solidcraft_kernel::rigid_pose_delta(a, b)
}

/// Per-joint frame deviations after `component.relink`: records every snapshotted joint side that
/// still resolves but whose origin shifted or normal/axis rotated, adds explicit warnings, and
/// flags sharply rotated (incompatible) face re-bindings in `joint_errors`.
fn relink_joint_deviations(
    s: &Session,
    before: &[RelinkJointSnapshot],
    warnings: &mut Vec<String>,
    joint_errors: &mut Vec<JointDiagnostic>,
) -> Vec<JointDeviation> {
    let st = s.model.state();
    let mut out = Vec::new();
    for entry in before {
        let Some(j) = s.doc.assembly.joints.iter().find(|j| j.id == entry.joint_id) else { continue };
        let side = if entry.is_a { &j.a } else { &j.b };
        let Ok(after) = solidcraft_doc::joints::resolve_origin(&s.doc, &st, side) else { continue };
        let (origin_shift_mm, normal_angle_deg) = frame_deviation(&entry.before, &after);
        let shifted = origin_shift_mm > RELINK_SHIFT_TOL_MM;
        let tilted = normal_angle_deg > RELINK_ANGLE_TOL_DEG;
        if !shifted && !tilted {
            continue;
        }
        let incompatible = normal_angle_deg >= RELINK_INCOMPATIBLE_ANGLE_DEG;
        let side_label = if entry.is_a { "a" } else { "b" };
        let face = side.snap.face_names().into_iter().next().cloned();
        let face_note = face.as_deref().map_or_else(String::new, |f| format!(", face `{f}`"));
        if incompatible {
            let detail = format!(
                "side {side_label}{face_note} resolved to an incompatible face (origin shifted by {origin_shift_mm:.2} mm, normal rotated by {normal_angle_deg:.1}°); check and re-pick its face"
            );
            warnings.push(format!("joint {}: {detail}", entry.joint_name));
            if !joint_errors.iter().any(|e| e.joint == entry.joint_id) {
                joint_errors.push(JointDiagnostic { joint: entry.joint_id, name: entry.joint_name.clone(), why: detail });
            }
        } else if shifted && tilted {
            warnings.push(format!(
                "joint {} (side {side_label}{face_note}): resolved face shifted by {origin_shift_mm:.2} mm and tilted by {normal_angle_deg:.1}° after relink",
                entry.joint_name
            ));
        } else if shifted {
            warnings.push(format!(
                "joint {} (side {side_label}{face_note}): resolved face shifted by {origin_shift_mm:.2} mm after relink",
                entry.joint_name
            ));
        } else {
            warnings.push(format!(
                "joint {} (side {side_label}{face_note}): resolved face tilted by {normal_angle_deg:.1}° after relink",
                entry.joint_name
            ));
        }
        out.push(JointDeviation {
            joint: entry.joint_id,
            name: entry.joint_name.clone(),
            side: side_label.to_string(),
            face,
            origin_shift_mm,
            normal_angle_deg,
            incompatible,
        });
    }
    out
}

/// Occurrences whose solved world pose shifted or rotated after `component.relink`.
fn relink_moved_occurrences(s: &Session, before: &[(u64, String, solidcraft_doc::Mat)], warnings: &mut Vec<String>) -> Vec<MovedOccurrence> {
    let mut out = Vec::new();
    for (id, old_name, before_world) in before {
        let Some(occ) = s.doc.occurrences.iter().find(|o| o.id == *id) else { continue };
        let after_world = solidcraft_doc::joints::occurrence_world(&s.doc, *id);
        let (translation_mm, rotation_deg) = pose_delta(before_world, &after_world);
        let moved = translation_mm > RELINK_SHIFT_TOL_MM;
        let rotated = rotation_deg > RELINK_ANGLE_TOL_DEG;
        if !moved && !rotated {
            continue;
        }
        let name = if occ.name.is_empty() { old_name.clone() } else { occ.name.clone() };
        if moved && rotated {
            warnings.push(format!("occurrence {name} moved by {translation_mm:.2} mm and rotated by {rotation_deg:.1}° after relink"));
        } else if moved {
            warnings.push(format!("occurrence {name} moved by {translation_mm:.2} mm after relink"));
        } else {
            warnings.push(format!("occurrence {name} rotated by {rotation_deg:.1}° after relink"));
        }
        out.push(MovedOccurrence { occurrence: *id, name, translation_mm, rotation_deg });
    }
    out
}

/// The placement `occurrence` of `comp` to relink on its own: `None` when none is given, or when
/// it is the only placement, which a relink of the whole component covers.
fn lone_placement(s: &Session, p: &Value, comp: u64, cmd: &str) -> Result<Option<u64>> {
    let Some(given) = p.get("occurrence") else { return Ok(None) };
    let occurrence = given.as_u64().ok_or_else(|| bad(cmd, "`occurrence` must be a placement id"))?;
    if !s.doc.occurrences.iter().any(|o| o.id == occurrence && o.component == comp) {
        return Err(bad(cmd, format!("placement {occurrence} doesn't show that component")));
    }
    Ok((s.doc.occurrences.iter().filter(|o| o.component == comp).count() > 1).then_some(occurrence))
}

/// Built bodies of a linked component's `Import` or `MeshImport` feature as
/// `(assembly_name, source_name)` pairs in build order.
fn linked_body_entries(s: &Session, feature_id: u64) -> Vec<(String, String)> {
    let Some(f) = s.doc.feature(feature_id) else {
        return Vec::new();
    };
    let skip: std::collections::HashSet<u64> = match &f.kind {
        FeatureKind::Import { skip, .. } => skip.iter().copied().collect(),
        _ => std::collections::HashSet::new(),
    };
    let built: Vec<(usize, String)> = if let Some(r) = s.model.result(feature_id).filter(|r| r.error.is_none() && !r.skipped && !r.stale) {
        let made: Vec<String> = r.state.bodies.iter().filter(|b| b.feature == feature_id).map(|b| b.name.clone()).collect();
        f.body_name_slots(made.len()).into_iter().zip(made).collect()
    } else {
        let made: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == feature_id).map(|b| b.name.clone()).collect();
        if !made.is_empty() {
            f.body_name_slots(made.len()).into_iter().zip(made).collect()
        } else {
            f.body_names
                .iter()
                .enumerate()
                .filter(|(k, n)| !skip.contains(&(*k as u64)) && !n.trim().is_empty())
                .map(|(k, n)| (k, n.clone()))
                .collect()
        }
    };
    let source_names: Vec<String> = match &f.kind {
        FeatureKind::Import { step, records, components, .. } => {
            let imp = match records {
                Some(r) => solidcraft_kernel::records_import_shared(r).ok(),
                None if !step.is_empty() => solidcraft_kernel::step_import_of_design(step, None, None, f.step_read_mode(), components).ok(),
                None => None,
            };
            imp.map(|imp| imp.bodies.iter().map(|b| b.name.clone()).collect()).unwrap_or_default()
        }
        FeatureKind::MeshImport { meshes, .. } => meshes.iter().map(|m| m.name.clone()).collect(),
        _ => Vec::new(),
    };
    built
        .into_iter()
        .map(|(slot, assembly)| {
            let source = source_names.get(slot).filter(|n| !n.trim().is_empty()).cloned().unwrap_or_else(|| assembly.clone());
            (assembly, source)
        })
        .collect()
}

/// Match bodies built by the old linked feature (`old`: `(assembly_name, source_name)`) to bodies
/// built by the replacement linked feature (`new`: `(assembly_name, source_name)`) for retargeting
/// downstream body patterns and mirrors of a relinked placement (#21378).
///
/// Only unambiguous 1-to-1 mappings are emitted:
/// 1. Unique exact source-name matches (so disambiguated assembly names like `Block` -> `Block (2)`
///    still pair cleanly).
/// 2. Unique exact assembly-name matches against the replacement's remaining source names (for
///    bodies renamed locally in the assembly).
/// 3. When exactly one old body and one new body remain unclaimed (including the common 1 -> 1
///    single-body swap where the new design names its sole body differently), pair them.
fn match_relink_bodies(old: &[(String, String)], new: &[(String, String)]) -> std::collections::BTreeMap<String, String> {
    let mut map = std::collections::BTreeMap::new();
    if old.is_empty() || new.is_empty() {
        return map;
    }
    let mut claimed_old = vec![false; old.len()];
    let mut claimed_new = vec![false; new.len()];

    // Pass 1: unique exact source-name match.
    let old_sources: Vec<String> = old.iter().map(|(_, src)| src.clone()).collect();
    let new_sources: Vec<String> = new.iter().map(|(_, src)| src.clone()).collect();
    let old_src_slots = unique_name_slots(&old_sources);
    let new_src_slots = unique_name_slots(&new_sources);
    for (name, &oi) in &old_src_slots {
        if let Some(&ni) = new_src_slots.get(name) {
            claimed_old[oi] = true;
            claimed_new[ni] = true;
            map.insert(old[oi].0.clone(), new[ni].0.clone());
        }
    }

    // Pass 2: unique match between unclaimed old assembly names and unclaimed new source names.
    let rem_old_asm: Vec<String> = old.iter().enumerate().map(|(i, (asm, _))| if claimed_old[i] { String::new() } else { asm.clone() }).collect();
    let rem_new_src: Vec<String> = new.iter().enumerate().map(|(i, (_, src))| if claimed_new[i] { String::new() } else { src.clone() }).collect();
    let old_asm_slots = unique_name_slots(&rem_old_asm);
    let rem_new_src_slots = unique_name_slots(&rem_new_src);
    for (name, &oi) in &old_asm_slots {
        if let Some(&ni) = rem_new_src_slots.get(name) {
            claimed_old[oi] = true;
            claimed_new[ni] = true;
            map.insert(old[oi].0.clone(), new[ni].0.clone());
        }
    }

    // Pass 3: sole remaining old body <-> sole remaining new body.
    let unclaimed_old: Vec<usize> = claimed_old.iter().enumerate().filter_map(|(i, c)| (!*c).then_some(i)).collect();
    let unclaimed_new: Vec<usize> = claimed_new.iter().enumerate().filter_map(|(i, c)| (!*c).then_some(i)).collect();
    if let ([oi], [ni]) = (unclaimed_old.as_slice(), unclaimed_new.as_slice()) {
        map.insert(old[*oi].0.clone(), new[*ni].0.clone());
    }

    map
}

/// The deepest timeline folder spanning the insertion slot between `slot - 1` and `slot`.
fn timeline_group_at_slot(doc: &Document, slot: usize) -> Option<ObjectId> {
    let before = doc.features.get(slot.checked_sub(1)?)?.id;
    let after = doc.features.get(slot)?.id;
    let direct = |feature| doc.timeline_groups.iter().find(|group| group.features.contains(&feature)).map(|group| group.id);
    let parents: std::collections::BTreeMap<ObjectId, Option<ObjectId>> = doc.timeline_groups.iter().map(|group| (group.id, group.parent)).collect();
    let mut before_ancestors = std::collections::BTreeSet::new();
    let mut current = direct(before);
    let mut steps = 0usize;
    while let Some(id) = current {
        if !before_ancestors.insert(id) || steps >= doc.timeline_groups.len() {
            return None;
        }
        current = parents.get(&id).copied().flatten();
        steps = steps.saturating_add(1);
    }
    current = direct(after);
    steps = 0;
    while let Some(id) = current {
        if before_ancestors.contains(&id) {
            return Some(id);
        }
        if steps >= doc.timeline_groups.len() {
            return None;
        }
        current = parents.get(&id).copied().flatten();
        steps = steps.saturating_add(1);
    }
    None
}

/// Move `moving_ids` earlier in `doc.features` to `raw_target` while keeping `doc.marker` and
/// every `doc.timeline_groups` folder contiguous and ordered by timeline index.
pub(super) fn move_features_to(doc: &mut Document, moving_ids: &[u64], raw_target: usize) {
    if moving_ids.is_empty() {
        return;
    }
    let moving_set: std::collections::BTreeSet<u64> = moving_ids.iter().copied().collect();
    let before_target = doc.features.iter().take(raw_target).filter(|f| moving_set.contains(&f.id)).count();
    let target = raw_target.saturating_sub(before_target);
    let crossed_marker =
        doc.marker.map_or(0, |m| doc.features.iter().enumerate().filter(|(i, f)| moving_set.contains(&f.id) && *i >= m && target < m).count());
    let mut moving = Vec::with_capacity(moving_ids.len());
    doc.features.retain(|f| {
        if moving_set.contains(&f.id) {
            moving.push(f.clone());
            false
        } else {
            true
        }
    });
    if moving.is_empty() {
        return;
    }
    for group in &mut doc.timeline_groups {
        group.features.retain(|id| !moving_set.contains(id));
    }
    let insert_at = target.min(doc.features.len());
    let spanning_group = timeline_group_at_slot(doc, insert_at);
    let moved_ids: Vec<u64> = moving.iter().map(|f| f.id).collect();
    doc.features.splice(insert_at..insert_at, moving);
    if let Some(m) = &mut doc.marker {
        *m = m.saturating_add(crossed_marker).min(doc.features.len());
    }
    if let Some(group_id) = spanning_group
        && let Some(group) = doc.timeline_groups.iter_mut().find(|g| g.id == group_id)
    {
        group.features.extend(moved_ids);
    }
    if !doc.timeline_groups.is_empty() {
        let positions: std::collections::BTreeMap<u64, usize> = doc.features.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
        for group in &mut doc.timeline_groups {
            group.features.sort_by_key(|id| positions.get(id).copied().unwrap_or(usize::MAX));
        }
    }
}

/// The earliest timeline index of a body pattern or mirror referencing a body of `occurrence`
/// that `body_map` can retarget.
fn earliest_retargeted_consumer(doc: &Document, occurrence: u64, body_map: &std::collections::BTreeMap<String, String>) -> Option<usize> {
    if body_map.is_empty() {
        return None;
    }
    doc.features.iter().enumerate().find_map(|(i, f)| match &f.kind {
        FeatureKind::Pattern { bodies, placements, .. } | FeatureKind::Mirror { bodies, placements, .. }
            if bodies
                .iter()
                .zip(placements.iter())
                .any(|(body, path)| path.last() == Some(&occurrence) && body_map.contains_key(body.0.as_str())) =>
        {
            Some(i)
        }
        _ => None,
    })
}

/// Retarget body patterns and mirrors referencing `occurrence`'s old body names to the
/// replacement linked component's matched body names (#21378).
fn retarget_occurrence_copies(doc: &mut Document, occurrence: u64, body_map: &std::collections::BTreeMap<String, String>) {
    if body_map.is_empty() {
        return;
    }
    for f in &mut doc.features {
        match &mut f.kind {
            FeatureKind::Pattern { bodies, placements, .. } | FeatureKind::Mirror { bodies, placements, .. } => {
                for (body, path) in bodies.iter_mut().zip(placements.iter()) {
                    if path.last() == Some(&occurrence)
                        && let Some(mapped) = body_map.get(body.0.as_str())
                    {
                        body.0.clone_from(mapped);
                    }
                }
            }
            _ => {}
        }
    }
}

/// One placement of `comp` comes to show the design at `file` instead: as a placement of a
/// component already linked to it, or of a new one under the same parent. The placement keeps
/// its id, position and grounding, so its joints stay (moved to the new bodies' faces), and
/// downstream body patterns and mirrors referencing its bodies are retargeted when the new
/// design has an unambiguous 1-to-1 body match (#21378). A new link keeps its design as `keep`
/// says.
#[allow(clippy::too_many_arguments)]
fn relink_placement(
    s: &mut Session,
    comp: u64,
    link: &DesignLink,
    occurrence: u64,
    given: &str,
    file: &Path,
    configuration: Option<SelectedConfiguration>,
    keep: tree::Keep,
) -> Result<Value> {
    let cmd = "component.relink";
    if same_link_source(s, link, file) && selected_configuration(link) == configuration {
        return Err(bad(cmd, "that placement already shows this design"));
    }
    let parent = s.doc.occurrences.iter().find(|o| o.id == occurrence).map_or(0, |o| o.parent);
    let old = s.model.state();
    let relink_joints_before = snapshot_relink_joints(s, comp, Some(occurrence));
    let poses_before = snapshot_occurrence_poses(s);
    let records_before = RelinkRecords::of(s);
    // A joint of this design on an occurrence inside this one is on an occurrence the old link
    // keeps, which the new design does not have: it stays where it is, as a frame on this
    // occurrence, and is named so its face can be picked again.
    let mut warnings: Vec<String> = Vec::new();
    let own: std::collections::BTreeSet<u64> = s
        .doc
        .links
        .get(&comp)
        .and_then(|link| link.tree.as_ref())
        .and_then(|tree| tree.flexible.get(&occurrence))
        .map(|joints| joints.values().copied().collect())
        .unwrap_or_default();
    let frozen: Vec<(u64, bool, solidcraft_doc::joints::JointOrigin)> = s
        .doc
        .assembly
        .joints
        .iter()
        .filter(|j| !own.contains(&j.id))
        .flat_map(|j| [(j.id, false, &j.a), (j.id, true, &j.b)])
        .filter(|(_, _, side)| side.occurrence == occurrence && !side.inside.is_empty())
        .filter_map(|(id, second, side)| {
            let frame = solidcraft_doc::joints::resolve_origin(&s.doc, &old, side).ok()?;
            Some((id, second, solidcraft_doc::joints::JointOrigin::new(occurrence, solidcraft_doc::joints::frame_snap(&frame))))
        })
        .collect();
    // A link made for it keeps its design's components as this placement's link did; one that
    // is there stays as it is. The placement comes rigid unless asked for flexible: the joints
    // and the pose it had for itself were its old design's.
    let there = s.doc.links.values().any(|other| {
        selected_configuration(other) == configuration
            && same_link_target(s.path.as_deref(), &link_target(&resolve(s.path.as_deref(), &other.path)), &link_target(file))
    });
    let mut insert = json!({
        "path": given, "parent": parent, "reuse": true,
        "configuration": configuration.and_then(|c| c.row), "parameters": parameters_json(configuration),
    });
    if !there {
        insert["structure"] = json!(keep.structure());
    }
    // A pattern or mirror of this placement can stop working: the reply names each feature that does.
    let failing_before: std::collections::BTreeSet<u64> = s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.id).collect();
    let warned_before: std::collections::BTreeSet<u64> = s.model.results.iter().filter(|r| r.warning.is_some()).map(|r| r.id).collect();
    let old_mesh_feature = link_mesh_feature(s, comp, link).map(|(id, _)| id);
    let old_solid_bodies = linked_body_entries(s, link.feature);
    let old_mesh_bodies = old_mesh_feature.map(|id| linked_body_entries(s, id)).unwrap_or_default();
    let made = insert_design(s, &insert)?;
    let linked = made["component"].as_u64().ok_or_else(|| bad(cmd, "the linked component was not created"))?;
    if s.doc.links.get(&linked).and_then(selected_configuration) != configuration {
        return Err(bad(cmd, "the selected configuration changed while relinking; try again"));
    }
    let new_link = s.doc.links.get(&linked).cloned().ok_or_else(|| bad(cmd, "the design was not linked"))?;
    let feature = new_link.feature;
    let new_mesh_feature = link_mesh_feature(s, linked, &new_link).map(|(id, _)| id);
    let geometry_changed = match (s.doc.feature(link.feature), s.doc.feature(feature)) {
        (Some(was), Some(now)) => !same_import_source(&was.kind, &now.kind) || link_meshes(s, comp, link) != link_meshes(s, linked, &new_link),
        _ => true,
    };
    warnings.extend(made["warnings"].as_array().into_iter().flatten().filter_map(|w| w.as_str().map(str::to_string)));
    if geometry_changed && s.doc.assembly.joints.iter().any(|j| j.a.occurrence == occurrence || j.b.occurrence == occurrence) {
        warnings.push("the linked geometry changed; check this placement's joints, even when the solver reports no error".to_string());
    }
    // Pin evaluated body names before repositioning the replacement's Import feature or
    // retargeting patterns/mirrors so moving an import earlier never renumbers existing bodies
    // or shifts inherited materials/appearances.
    s.pin_timeline_body_names();
    let new_solid_bodies = linked_body_entries(s, feature);
    let new_mesh_bodies = new_mesh_feature.map(|id| linked_body_entries(s, id)).unwrap_or_default();
    let mut body_map = match_relink_bodies(&old_solid_bodies, &new_solid_bodies);
    for (old_name, new_name) in match_relink_bodies(&old_mesh_bodies, &new_mesh_bodies) {
        body_map.entry(old_name).or_insert(new_name);
    }
    let earliest_consumer = earliest_retargeted_consumer(&s.doc, occurrence, &body_map);
    // Insert Design placed the design once; this placement takes that one's place and name.
    let added = made["occurrence"].as_u64().ok_or_else(|| bad(cmd, "the design was not placed"))?;
    let d = s.doc_mut();
    if let Some(first) = earliest_consumer {
        let mut moving_ids = Vec::new();
        if d.feature_index(feature).is_some_and(|i| i >= first) {
            moving_ids.push(feature);
        }
        if let Some(mesh_id) = new_mesh_feature
            && d.feature_index(mesh_id).is_some_and(|i| i >= first)
        {
            moving_ids.push(mesh_id);
        }
        if !moving_ids.is_empty() {
            let after_old = match (d.feature_index(link.feature), old_mesh_feature.and_then(|id| d.feature_index(id))) {
                (Some(a), Some(b)) if b == a + 1 => b + 1,
                (Some(a), _) => a + 1,
                (None, _) => first,
            };
            move_features_to(d, &moving_ids, after_old.min(first));
        }
    }
    retarget_occurrence_copies(d, occurrence, &body_map);
    let name = d.occurrences.iter().find(|o| o.id == added).map(|o| o.name.clone()).unwrap_or_default();
    d.occurrences.retain(|o| o.id != added);
    if let Some(o) = d.occurrences.iter_mut().find(|o| o.id == occurrence) {
        o.component = linked;
        o.name = name;
    }
    // The pose and the joints it had for itself were its old design's: the placement comes rigid
    // unless asked for flexible below.
    let gone = tree::forget_placement(d, comp, occurrence);
    let mut kept_in_place: Vec<String> = Vec::new();
    for (id, second, side) in frozen {
        let Some(j) = d.assembly.joints.iter_mut().find(|j| j.id == id) else { continue };
        *(if second { &mut j.b } else { &mut j.a }) = side;
        if !kept_in_place.contains(&j.name) {
            kept_in_place.push(j.name.clone());
        }
    }
    if !kept_in_place.is_empty() {
        warnings.push(format!(
            "joint {} was on a component inside this occurrence as it was: it stays where it is, as a frame on the occurrence. Pick its face again on the new design's component",
            kept_in_place.join(", ")
        ));
    }
    s.visibility.hidden_joints.retain(|h| !gone.contains(h));
    if s.active_occurrence_path.as_ref().is_some_and(|path| path.contains(&occurrence)) {
        s.active_component = 0;
        s.active_occurrence_path = None;
    }
    s.refresh();
    extract::rename_joint_faces(s, &old, feature, &std::collections::BTreeSet::from([occurrence]));
    s.refresh();
    // Flexible, when asked: the new design's joints, for this occurrence.
    if keep.flexible == Some(true) {
        match s.doc.links.get(&linked).cloned().filter(|link| link.tree.is_some()) {
            Some(new) => {
                let mine = tree::Keep { structure: true, flexible: Some(true), occurrence: Some(occurrence) };
                let (_, _, told, _) = take_design(s, linked, &new, file, configuration, mine, false, cmd)?;
                warnings.extend(told);
                if !flexible_occurrences(s, linked).contains(&occurrence) {
                    warnings.push("the design has no joints to carry: the occurrence is rigid".to_string());
                }
                super::joints::resolve(s);
            }
            None => warnings.push(
                "`flexible` needs the design's components, and the link to that design keeps it in one component: the occurrence is rigid"
                    .to_string(),
            ),
        }
    }
    warnings.extend(
        s.model
            .results
            .iter()
            .filter(|r| !failing_before.contains(&r.id))
            .filter_map(|r| r.error.as_ref().map(|e| format!("`{}` worked before this relink and fails now: {e}", r.name))),
    );
    warnings.extend(
        s.model
            .results
            .iter()
            .filter(|r| {
                r.id != feature
                    && Some(r.id) != new_mesh_feature
                    && r.error.is_none()
                    && !failing_before.contains(&r.id)
                    && !warned_before.contains(&r.id)
            })
            .filter_map(|r| r.warning.as_ref().map(|w| format!("`{}` worked before this relink and now warns: {w}", r.name))),
    );
    let (removed_joints, removed_motion_links) = records_before.removed(s, &mut warnings);
    let (mut joint_errors, joint_conflicts) = joint_diagnostics(s, &mut warnings);
    let joint_deviations = relink_joint_deviations(s, &relink_joints_before, &mut warnings, &mut joint_errors);
    let moved_occurrences = relink_moved_occurrences(s, &poses_before, &mut warnings);
    reply(
        cmd,
        RelinkResult {
            component: linked,
            previous_component: Some(comp),
            occurrence: Some(occurrence),
            feature,
            path: stored(s.path.as_deref(), file),
            previous_path: stored(s.path.as_deref(), &resolve(s.path.as_deref(), &link.path)),
            geometry_changed,
            warnings,
            joint_errors,
            joint_conflicts,
            joint_deviations,
            moved_occurrences,
            removed_joints,
            removed_motion_links,
            param_warnings: Vec::new(),
        },
    )
}

/// The occurrences of linked component `component` that are flexible, by id.
fn flexible_occurrences(s: &Session, component: u64) -> Vec<u64> {
    let tree = s.doc.links.get(&component).and_then(|link| link.tree.as_ref());
    tree.map(|tree| tree.flexible.keys().copied().collect()).unwrap_or_default()
}

/// Occurrence `to` was made as a copy of occurrence `from`: a copy of a flexible occurrence of a
/// linked subassembly is flexible too, in the same pose, with joints of its own.
pub(crate) fn copied_occurrence(s: &mut Session, from: u64, to: u64) -> Result<()> {
    let flexible =
        |d: &solidcraft_doc::Document| d.links.values().filter_map(|link| link.tree.as_ref()).any(|tree| tree.flexible.contains_key(&from));
    if !flexible(&s.doc) {
        return Ok(());
    }
    tree::copy_placement(s.doc_mut(), from, to)
}

/// `component.link_mode`: the link reads its design again and keeps it as told.
fn link_mode(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.link_mode";
    check_cancelled(cmd)?;
    let comp = component_key(s, p, "component", cmd)?;
    let link = s.doc.links.get(&comp).cloned().ok_or_else(|| bad(cmd, "that component is not linked to a design"))?;
    if !matches!(s.doc.feature(link.feature), Some(f) if f.component == comp && matches!(f.kind, FeatureKind::Import { .. })) {
        return Err(bad(cmd, "the linked bodies are gone; break the link or insert the design again"));
    }
    let was = tree::Keep::of(link.tree.as_ref());
    // One occurrence of the component, or every one.
    let occurrence = match p.get("occurrence") {
        None => None,
        Some(given) => {
            let key = match given {
                Value::Number(n) => n.to_string(),
                Value::String(name) => name.clone(),
                _ => return Err(bad(cmd, "`occurrence` must be an id or name")),
            };
            let found = s.doc.occurrences.iter().find(|o| o.component == comp && (o.id.to_string() == key || o.name == key)).map(|o| o.id);
            Some(found.ok_or_else(|| bad(cmd, format!("no occurrence `{key}` of that component")))?)
        }
    };
    let keep = keep_param(p, tree::Keep { occurrence, ..was }, cmd)?;
    let rigid = matches!(p.get("flexible"), Some(Value::Bool(false)));
    if occurrence.is_some() && !keep.structure() {
        return Err(bad(
            cmd,
            "`occurrence` is for a link that keeps its design's components (`structure`): this one keeps the design in one component",
        ));
    }
    if occurrence.is_some() && keep.flexible.is_none() {
        return Err(bad(cmd, "`occurrence` needs `flexible`: true or false for that occurrence"));
    }
    // Rigid again, with nothing else asked: the occurrence gives up its joints and its pose,
    // which needs nothing of the linked design, also when its file is not there. A link that
    // keeps its design in one component has rigid occurrences only, and stays as it is.
    if rigid && keep.structure() == was.structure() {
        let gone: Vec<u64> = flexible_occurrences(s, comp).into_iter().filter(|o| occurrence.is_none_or(|one| one == *o)).collect();
        for o in gone {
            let joints = tree::forget_placement(s.doc_mut(), comp, o);
            s.visibility.hidden_joints.retain(|h| !joints.contains(h));
        }
        let tree = s.doc.links.get(&comp).and_then(|link| link.tree.as_ref());
        let subcomponents = tree.map_or(0, |tree| tree.components.len());
        let joints = tree.and_then(|tree| tree.flexible.values().map(std::collections::BTreeMap::len).max()).unwrap_or(0);
        check_cancelled(cmd)?;
        super::joints::resolve(s);
        return reply(
            cmd,
            LinkModeResult {
                component: comp,
                structure: keep.structure(),
                flexible: flexible_occurrences(s, comp),
                subcomponents,
                joints,
                warnings: Vec::new(),
                param_warnings: Vec::new(),
            },
        );
    }
    link_refused(s.path.as_deref(), &link.path).map_err(|e| bad(cmd, e.to_string()))?;
    let file = resolve(s.path.as_deref(), &link.path);
    let (_, _, mut warnings, kept) = take_design(s, comp, &link, &file, selected_configuration(&link), keep, false, cmd)?;
    // Asked to keep the design's components, and it has none: nothing shows that, so it is
    // said. The link is set to keep them all the same, for when the design has some.
    if matches!(p.get("structure"), Some(Value::Bool(true))) && kept.components == 0 {
        warnings.push("the linked design has no components of its own to keep: it stays one component until it has some".to_string());
    }
    // An occurrence is flexible by the joints it has from the linked design.
    if keep.flexible == Some(true) && flexible_occurrences(s, comp).is_empty() {
        warnings.push("the linked design has no joints to carry: every occurrence is rigid".to_string());
    }
    check_cancelled(cmd)?;
    // The occurrences made flexible stand where the design's joints put them.
    let sol = super::joints::resolve(s);
    warnings.extend(sol.errors.iter().chain(&sol.conflicts).map(|(_, name, why)| format!("joint {name}: {why}")));
    reply(
        cmd,
        LinkModeResult {
            component: comp,
            structure: keep.structure(),
            flexible: flexible_occurrences(s, comp),
            subcomponents: kept.components,
            joints: kept.joints,
            warnings,
            param_warnings: Vec::new(),
        },
    )
}

/// What to tell when a later feature of the timeline removes bodies of link `feature` (a Remove,
/// as a frozen "Saved Model" copy puts before itself): the linked design is read, but the bodies
/// shown after that feature are not its. Only a Remove that runs counts (not a suppressed one, or
/// one past the timeline marker). `None` when none is removed.
fn masked_link_warning(s: &Session, comp: u64, feature: u64) -> Option<String> {
    let at = s.doc.features.iter().position(|f| f.id == feature)?;
    let made: Vec<String> = s.model.result(feature)?.state.bodies.iter().filter(|b| b.feature == feature).map(|b| b.name.clone()).collect();
    let mut first = None;
    let mut removes: Vec<&str> = Vec::new();
    let mut gone: Vec<String> = Vec::new();
    for (i, f) in s.doc.features.iter().enumerate().skip(at + 1) {
        let FeatureKind::Remove { bodies, body_features } = &f.kind else { continue };
        if !s.model.result(f.id).is_some_and(|r| !r.skipped && r.error.is_none()) {
            continue;
        }
        // A Remove names the bodies it takes, or the features whose bodies it takes.
        let mut hit: Vec<String> = bodies.iter().filter(|b| made.contains(&b.0)).map(|b| b.0.clone()).collect();
        if body_features.iter().any(|id| id.0 == feature) {
            hit.extend(made.iter().filter(|n| !hit.contains(n)).cloned().collect::<Vec<_>>());
        }
        if !hit.is_empty() {
            if first.is_none() {
                first = Some(i);
            }
            removes.push(f.name.as_str());
            for n in hit {
                if !gone.contains(&n) {
                    gone.push(n);
                }
            }
        }
    }
    let first = first?;
    // The first later feature of this component that makes a body of the same name again.
    let again = s.doc.features.iter().skip(first + 1).find(|f| {
        f.component == comp
            && s.model.result(f.id).is_some_and(|r| !r.skipped && r.state.bodies.iter().any(|b| b.feature == f.id && gone.contains(&b.name)))
    });
    let name = s.doc.components.iter().find(|c| c.id == comp).map_or_else(|| comp.to_string(), |c| c.name.clone());
    let back = again.map(|f| format!(" and `{}` makes them again", f.name)).unwrap_or_default();
    let (gone_list, by) = (gone.join(", "), removes.join("`, `"));
    Some(if gone.len() >= made.len() {
        format!(
            "{name}: all the linked bodies ({gone_list}) are removed by `{by}`{back}, so the linked design is read but not shown: delete those features (timeline.delete) to show it"
        )
    } else {
        format!(
            "{name}: these linked bodies are not shown: {gone_list} are removed by `{by}`{back}; delete those features (timeline.delete) to show them"
        )
    })
}

/// Linked component `comp` takes the design at `file`, kept as `keep` says: its bodies replace
/// the link's, and the components and joints the link keeps follow. Returns the file as the
/// link stores it, whether the geometry changed, what to tell and what the link now keeps.
#[allow(clippy::too_many_arguments)]
fn take_design(
    s: &mut Session,
    comp: u64,
    link: &DesignLink,
    file: &Path,
    configuration: Option<SelectedConfiguration>,
    keep: tree::Keep,
    sync: bool,
    cmd: &str,
) -> Result<(String, bool, Vec<String>, tree::Synced)> {
    let structure = keep.structure();
    // Read/evaluate the candidate before changing anything. Session::execute owns the single
    // undo step and restores both the document and evaluated state on any later failure.
    let joints = !keep.flexible_in(&s.doc, comp).is_empty();
    let ((source_name, sf, faces, metadata, properties, meshes, repair_notes), source, read) =
        linked_bodies_read(s, file, configuration, structure, joints)
            .map_err(|e| if is_cancelled() { EngineError::Other(format!("{cmd} cancelled")) } else { bad(cmd, e.to_string()) })?;
    let source_names = sf.body_names.clone();
    let geometry_changed =
        !s.doc.feature(link.feature).is_some_and(|f| same_import_source(&f.kind, &sf.kind)) || link_meshes(s, comp, link) != meshes.as_slice();
    let faces_changed = s.doc.feature(link.feature).is_none_or(|f| *f.link_faces != faces);
    let path = stored(s.path.as_deref(), file);
    let mut warnings = sf.warnings;
    warnings.extend(repair_notes);
    if structure || link.tree.is_some() {
        tree::fits(s, comp, &source, keep).map_err(|e| bad(cmd, e.to_string()))?;
    }
    // The joints of this design on the component or on an occurrence the link keeps inside it.
    // A flexible occurrence's own joints are its design's, written again below.
    let own_holds: std::collections::BTreeSet<u64> =
        link.tree.iter().flat_map(|tree| tree.flexible.values()).flat_map(|joints| joints.values().copied()).collect();
    let kept: std::collections::BTreeSet<u64> = link
        .tree
        .iter()
        .flat_map(|tree| tree.occurrences.values().copied())
        .chain(s.doc.occurrences.iter().filter(|o| o.component == comp).map(|o| o.id))
        .collect();
    let on_link = |side: &solidcraft_doc::joints::JointOrigin| side.occurrences().any(|occurrence| kept.contains(&occurrence));
    if geometry_changed && s.doc.assembly.joints.iter().any(|j| !own_holds.contains(&j.id) && (on_link(&j.a) || on_link(&j.b))) {
        warnings.push("the linked geometry changed; check this component's joints, even when the solver reports no error".to_string());
    }
    // The model before the link's bodies are replaced: a joint that stays where it is when the
    // link starts to keep components was found on these bodies ([`tree::sync`]).
    let as_it_was = s.model.state();
    let bodies_before = bodies_to_rebind(s, link.feature);
    let previous_world_names: std::collections::HashMap<String, Vec<String>> = {
        let names = solidcraft_doc::WorldNames::new(&s.doc, &as_it_was);
        let mut placements_by_component: std::collections::HashMap<u64, Vec<Vec<u64>>> = std::collections::HashMap::new();
        for (component, path, _) in s.doc.placements() {
            placements_by_component.entry(component).or_default().push(path);
        }
        as_it_was
            .bodies
            .iter()
            .filter(|b| b.feature == link.feature)
            .map(|b| {
                let component = s.doc.model_body_component(b);
                let worlds = placements_by_component
                    .get(&component)
                    .map(|paths| paths.iter().map(|path| names.name(&b.name, component, path)).collect())
                    .unwrap_or_else(|| vec![b.name.clone()]);
                (b.name.clone(), worlds)
            })
            .collect()
    };
    let mut inherited = link.inherited.clone();
    let mut removed = Vec::new();
    let mut unmatched_slots: Option<Vec<bool>> = None;
    let (old_names, other_bodies) = feature_body_context(s, link.feature);
    let names_before = old_names.clone();
    let mut unpinned_inherited = if old_names.is_empty() { realign_unpinned_inherited(&s.doc, &inherited, &sf.body_names) } else { None };
    let cname = s.doc.components.iter().find(|c| c.id == comp).map(|c| c.name.clone()).unwrap_or_default();
    // Update the link's Mesh Import before overwriting `link.feature`'s Import.file (session-only
    // links with empty `link.path` match their Mesh Import against the pre-relink Import.file).
    set_link_meshes(s, comp, link, &cname, &mesh_file_name(file), meshes)?;
    if let Some(f) = s.doc_mut().feature_mut(link.feature) {
        // Both name modes start by preserving surviving bodies' assembly names and overrides; `sync`
        // renames them to the new source's names below.
        if old_names.is_empty() {
            unmatched_slots = Some(vec![true; sf.body_names.len()]);
            f.body_names = sf.body_names;
            if let Some(next_inherited) = unpinned_inherited.take() {
                inherited = next_inherited;
            }
        } else if old_names.len() != sf.body_names.len() || !same_import_source(&f.kind, &sf.kind) {
            let (old_step, old_records) = match &f.kind {
                FeatureKind::Import { step, records, .. } => (step.as_ref(), records.as_deref()),
                _ => ("", None),
            };
            let new_records = match &sf.kind {
                FeatureKind::Import { records, .. } => records.as_deref(),
                _ => None,
            };
            let out = realign_linked_bodies_with_records(
                &link.source_names,
                old_step,
                old_records,
                new_records,
                &file.display().to_string(),
                solidcraft_io::StepNames::default(),
                false,
                &old_names,
                &inherited,
                &sf.body_names,
                &sf.body_names,
                &other_bodies,
                &f.link_faces,
                &faces,
                None,
            );
            // With `names: "keep"` (default), if the body count is unchanged and no surviving body
            // matched by source name (e.g. relinking a single-body part to another part), leave
            // `old_names` and `inherited` untouched so `names: "keep"` keeps the existing names
            // (and `names: "sync"` renames them via `sync_names`).
            if old_names.len() == sf.body_names.len() && out.matched_count == 0 {
                if f.body_names.is_empty() {
                    f.body_names = old_names;
                }
            } else {
                unmatched_slots = Some(out.old_slots.iter().map(Option::is_none).collect());
                f.body_names = out.body_names;
                inherited = out.inherited;
                removed = out.removed;
            }
        } else if f.body_names.is_empty() {
            f.body_names = old_names;
        }
        f.kind = sf.kind;
        f.complex_unit_factors = matches!(f.kind, FeatureKind::Import { records: None, .. });
        f.link_faces = faces.into();
        if geometry_changed {
            // Another design's faces: the numbers were for the ones before.
            f.link_face_numbers = Default::default();
        }
    }
    warnings.extend(lost_body_overrides(&s.doc, link.feature, &removed, &other_bodies, &names_before, &link.inherited));
    remove_stale_body_properties(s.doc_mut(), link.feature, &removed, &other_bodies);
    s.doc_mut().links.insert(
        comp,
        DesignLink {
            path: file.to_string_lossy().into_owned(),
            file_sha256: Some(read),
            configuration: configuration.and_then(|c| c.row),
            configuration_identity: configuration.and_then(|c| c.identity),
            parameters: parameters_map(configuration),
            inherited,
            source_names: source_names.clone(),
            ..link.clone()
        },
    );
    if geometry_changed || faces_changed || s.model.result(link.feature).is_none_or(|r| r.error.is_some() || r.stale) {
        s.refresh();
    }
    if let Some(error) = s.model.result(link.feature).and_then(|r| r.error.clone()) {
        return Err(bad(cmd, error));
    }
    check_cancelled(cmd)?;
    // The components and joints the link keeps follow the new design; a link told to keep
    // none gives up the ones it had (the read gave no structure then).
    let kept = if structure || link.tree.is_some() {
        tree::sync(s, comp, link.feature, &source, keep, Some(as_it_was.as_ref()), &mut warnings)?
    } else {
        tree::Synced::default()
    };
    prune_removed_hidden_bodies(s, link.feature, &removed, &other_bodies, &previous_world_names);
    if sync {
        sync_names(s, comp, link.feature, &source_name, &source_names, &mut warnings);
    }
    inherit_properties(s, comp, &properties)?;
    // Only the bodies new to the link, placement by placement when it keeps the components: the
    // placements that are already here keep the eyes set here (#25141).
    match unmatched_slots.as_deref() {
        Some(slots) if source.is_empty() => hide_hidden_source_slots(s, link.feature, &properties, Some(slots)),
        Some(slots) => hide_hidden_source_placements(s, comp, link.feature, &properties, &[], Some(slots)),
        None => {}
    }
    let (_, kept_metadata) = inherit_metadata(s, comp, &metadata);
    warnings.extend(kept_metadata);
    // An image on a face of the bodies replaced goes on that face of the new ones.
    if let (Some(before), Some(now)) = (bodies_before, bodies_to_rebind(s, link.feature)) {
        warnings.extend(s.doc_mut().rebind_linked_canvases(link.feature, &before, &now));
    }
    s.refresh();
    // A face the new design names otherwise (its feature made again, a STEP imported again) is
    // found again where it was, so a joint on it is not lost; a face that still has its name, or
    // one with no face where it was, stays as it is.
    let own: std::collections::BTreeSet<u64> = s.doc.occurrences.iter().filter(|o| s.doc.component_within(o.component, comp)).map(|o| o.id).collect();
    let found_again = extract::recover_lost_joint_faces(s, &as_it_was, link.feature, &own);
    if !found_again.is_empty() {
        warnings.push(format!(
            "{} named a face the new design calls otherwise: it is on the face at the same place now; check it",
            found_again.join(", ")
        ));
    }
    warnings.extend(masked_link_warning(s, comp, link.feature));
    Ok((path, geometry_changed, warnings, kept))
}

/// `component.break_link`: the component keeps its bodies and forgets the design file. The
/// joints and poses its flexible occurrences had for themselves go with the link.
fn break_link(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.break_link";
    let comp = component_key(s, p, "component", cmd)?;
    // Whether the link kept the design's components: they move as the link says (as one, or by
    // the design's joints) until it is broken, and on their own afterwards (#34020).
    let kept_components = s.doc.links.get(&comp).and_then(|link| link.tree.as_ref()).is_some_and(|tree| !tree.occurrences.is_empty());
    // A flexible occurrence's joints and its pose are on its own copy of the linked design's
    // parts. Without the link those parts are the component's own, the same in each of its
    // occurrences: every occurrence shows them as the design was saved, and the design's own
    // joints come in from its history where the history can come in.
    let mut removed: Vec<String> = Vec::new();
    for occurrence in flexible_occurrences(s, comp) {
        let before: Vec<(u64, String)> = s.doc.assembly.joints.iter().map(|j| (j.id, j.name.clone())).collect();
        let joints = tree::forget_placement(s.doc_mut(), comp, occurrence);
        removed.extend(
            before.into_iter().filter(|(id, _)| joints.contains(id) && !s.doc.assembly.joints.iter().any(|j| j.id == *id)).map(|(_, name)| name),
        );
        s.visibility.hidden_joints.retain(|h| !joints.contains(h));
    }
    // Read again after the placements were forgotten: what the link keeps for a flexible
    // occurrence is no longer in it.
    let link = s.doc.links.get(&comp).cloned().ok_or_else(|| bad(cmd, "that component is not linked to a design"))?;
    let path = stored(s.design_path(), &resolve(s.design_path(), &link.path));
    let mut brought = extract::break_link(s, comp, &link)?;
    let name = s.doc.components.iter().find(|c| c.id == comp).map(|c| c.name.clone()).unwrap_or_default();
    if !removed.is_empty() {
        let list = removed.iter().map(|j| format!("`{j}`")).collect::<Vec<_>>().join(", ");
        brought.warnings.push(format!(
            "Break Link removed the joints that {name}'s linked design gave its flexible occurrences: {list}. Its components stay as ordinary components, without these joints"
        ));
    }
    if kept_components {
        brought.warnings.push(format!(
            "the link no longer holds {name}'s components together: each of them can now move on its own; add joints to hold them again"
        ));
    }
    reply(cmd, BreakLinkResult { component: comp, path, param_warnings: Vec::new(), ..brought })
}

/// What reads `link`'s file: the built-in STEP reader, an importer, or (for a design) nothing
/// to name.
fn link_source(s: &Session, link: &DesignLink) -> Option<LinkSource> {
    let plain =
        |format: &str| LinkSource { format: format.into(), plugin: None, version: None, available: None, installed_version: None, needs: None };
    match (&link.importer, &link.step_names) {
        (Some(i), _) if i.is_kicad() => Some(plain(&i.format)),
        (Some(i), _) => {
            let Some(plugin) = &i.plugin else {
                return Some(LinkSource {
                    available: Some(false),
                    needs: Some("this link's record names no importer plugin, so nothing can read its file again".into()),
                    ..plain(&i.format)
                });
            };
            let status = crate::plugin::importer_status(s, plugin, &i.format);
            let needs = importer_needs(i, &status);
            let differs = status.installed_version.as_ref().is_some_and(|v| Some(v) != i.version.as_ref());
            Some(LinkSource {
                format: i.format.clone(),
                plugin: i.plugin.clone(),
                version: i.version.clone(),
                available: Some(status.problem.is_none()),
                installed_version: status.installed_version.filter(|_| differs || needs.is_some()),
                needs,
            })
        }
        (None, Some(_)) => Some(plain("step")),
        (None, None) => None,
    }
}

/// What a link needs when the importer plugin it names can't read its file: which plugin and
/// version, and why it can't. `None` when it can.
fn importer_needs(importer: &solidcraft_doc::LinkImporter, status: &crate::plugin::ImporterStatus) -> Option<String> {
    let problem = status.problem?;
    let plugin = importer.plugin.as_deref().unwrap_or(&importer.format);
    let version = importer.version.as_deref().map_or_else(String::new, |v| format!(" version {v}"));
    let installed = match &status.installed_version {
        Some(v) if Some(v) != importer.version.as_ref() => format!(" (version {v} is installed)"),
        _ => String::new(),
    };
    Some(format!("importer plugin `{plugin}`{version} is needed to read this file again, but it is {problem}{installed}"))
}

enum ListEntry {
    Empty {
        c: u64,
        name: Option<String>,
        configuration: Option<u64>,
    },
    ImporterNotAllowed {
        c: u64,
        name: Option<String>,
        configuration: Option<u64>,
        importer: Option<LinkSource>,
        path: String,
        shown: String,
        reason: String,
    },
    Network {
        c: u64,
        name: Option<String>,
        configuration: Option<u64>,
        importer: Option<LinkSource>,
        path: String,
        shown: String,
        host: String,
    },
    Device {
        c: u64,
        name: Option<String>,
        configuration: Option<u64>,
        importer: Option<LinkSource>,
        path: String,
        shown: String,
    },
    LookUp {
        c: u64,
        name: Option<String>,
        configuration: Option<u64>,
        importer: Option<LinkSource>,
        path: String,
        shown: String,
        abs: PathBuf,
        any: bool,
        kept_sha256: Option<String>,
        is_left_out: bool,
    },
}

/// How many linked designs one inside the other `component.links` follows to a component's file.
const MAX_NESTED_LINKS: usize = 64;

/// The design file that `component`, which the link of `keeper` keeps for one of its design's own
/// components, is made in: the file it is linked to in that design or in one further down, or
/// else the design that holds it. The designs on the way are read for their links alone. A file
/// on the way that may not or can't be read is an error; the last one is only looked for.
fn nested_link(s: &Session, component: u64, keeper: u64) -> Result<LinkInfo> {
    let kept_for = |components: &std::collections::BTreeMap<u64, u64>, here: u64| components.iter().find(|(_, c)| **c == here).map(|(id, _)| *id);
    let own = s.path.as_deref();
    let name = s.doc.components.iter().find(|c| c.id == component).map(|c| c.name.clone());
    let link = s.doc.links.get(&keeper).ok_or_else(|| bad("component.links", format!("component {keeper} is no longer linked")))?;
    // The component's id in the design at `path`, a link of the design at `from`.
    let mut there = link.tree.as_ref().filter(|_| link.is_design()).and_then(|tree| kept_for(&tree.components, component));
    let mut from = own.map(str::to_string);
    let mut path = link.path.clone();
    let mut structure = true;
    let mut configuration = link.configuration;
    let importer = link_source(s, link);
    let mut depth = 0;
    while let Some(id) = there
        && !path.is_empty()
    {
        depth += 1;
        if depth > MAX_NESTED_LINKS {
            return Err(EngineError::Other(format!(
                "more than {MAX_NESTED_LINKS} linked designs, one inside the other: the last one read is {path}"
            )));
        }
        let file = resolve(from.as_deref(), &path);
        let shown = file.to_string_lossy().into_owned();
        if let (_, Some(why), _) = link_stat(&file, from.as_deref()) {
            return Err(EngineError::Other(why.reason));
        }
        let mut links =
            solidcraft_io::read_design_linked_components_file(&shown, from.as_deref()).map_err(|e| EngineError::Other(format!("{shown}: {e}")))?;
        links.retain(|_, link| link.design && !link.path.is_empty());
        if let Some(linked) = links.remove(&id) {
            (path, structure, configuration, there) = (linked.path, linked.components.is_some(), linked.configuration, None);
        } else if let Some((linked, inside)) =
            links.into_values().find_map(|link| link.components.as_ref().and_then(|c| kept_for(c, id)).map(|inside| (link, inside)))
        {
            (path, configuration, there) = (linked.path, linked.configuration, Some(inside));
        } else {
            break;
        }
        from = Some(shown);
    }
    let from = from.as_deref();
    let file = resolve(from, &path);
    let shown = file.to_string_lossy().into_owned();
    if path.is_empty() {
        return Err(EngineError::Other("the linked design that holds this component has no file".into()));
    }
    let kept = stored(own, &file);
    Ok(match link_refusal(from, &path) {
        Some(solidcraft_io::vfs::Remote::Network(host)) => LinkInfo::Network {
            component,
            configuration,
            importer,
            name,
            path: kept,
            file: shown,
            found: None,
            state: LinkState::NotAllowed,
            reason: format!("on the network location \\\\{host}, which is not allowed"),
            host,
        },
        Some(solidcraft_io::vfs::Remote::Device) => LinkInfo::Device {
            component,
            configuration,
            importer,
            name,
            path: kept,
            file: shown,
            found: None,
            state: LinkState::Unreadable,
            reason: "names a device, not a file".into(),
        },
        None => {
            let (found, why, _) = link_stat(&file, from);
            let (state, reason) = why.map(|why| (why.state, why.reason)).unzip();
            LinkInfo::Looked {
                component,
                configuration,
                importer,
                name,
                path: kept,
                file: shown,
                found,
                changed: None,
                structure,
                flexible: Vec::new(),
                state,
                reason,
            }
        }
    })
}

/// `component.links`: every linked component with its design file, whether the file is there and
/// still what this design last read, and how the link keeps the design. With `component`, the
/// design file of that one alone ([`nested_link`] for one a linked design keeps).
fn list_links(s: &mut Session, p: &Value) -> Result<Value> {
    let only = p.get("component").map(|_| component_key(s, p, "component", "component.links")).transpose()?;
    if let Some(component) = only
        && !s.doc.links.contains_key(&component)
        && let Some(keeper) = s.doc.link_keeping_component(component)
    {
        let links = vec![nested_link(s, component, keeper)?];
        return reply("component.links", LinksResult { links, param_warnings: Vec::new() });
    }
    let own = s.path.as_deref();
    let comp_names: std::collections::HashMap<u64, String> = s.doc.components.iter().map(|c| (c.id, c.name.clone())).collect();
    let mut entries: Vec<ListEntry> = Vec::with_capacity(s.doc.links.len());
    let mut unique_shown: Vec<String> = Vec::new();
    let mut seen_shown = std::collections::HashSet::new();

    for (&c, l) in s.doc.links.iter().filter(|(c, _)| only.is_none_or(|only| only == **c)) {
        let name = comp_names.get(&c).cloned();
        // A design that came from this session has no file: it is not looked for.
        if l.path.is_empty() {
            entries.push(ListEntry::Empty { c, name, configuration: l.configuration });
            continue;
        }
        let file = resolve(own, &l.path);
        let path = stored(own, &file);
        let shown = file.to_string_lossy().into_owned();
        let importer = link_source(s, l);
        // A refused path is not looked for at all: on Windows asking whether a file on
        // `\\host\share` exists already connects to the host.
        match link_refusal(own, &l.path) {
            None => {
                if l.importer.is_some()
                    && let Some(reason) = importer_file_refusal(s, &file)
                {
                    // Not read, not even hashed: an importer's file outside the design's folder
                    // waits for its folder to be allowed.
                    entries.push(ListEntry::ImporterNotAllowed { c, name, configuration: l.configuration, importer, path, shown, reason });
                    continue;
                }
                if seen_shown.insert(shown.clone()) {
                    unique_shown.push(shown.clone());
                }
                entries.push(ListEntry::LookUp {
                    c,
                    name,
                    configuration: l.configuration,
                    importer,
                    path,
                    abs: absolute(&file),
                    shown,
                    any: l.importer.is_some(),
                    kept_sha256: l.file_sha256.clone(),
                    is_left_out: left_out(&s.doc, c, l),
                });
            }
            Some(solidcraft_io::vfs::Remote::Network(host)) => {
                entries.push(ListEntry::Network { c, name, configuration: l.configuration, importer, path, shown, host });
            }
            Some(solidcraft_io::vfs::Remote::Device) => {
                entries.push(ListEntry::Device { c, name, configuration: l.configuration, importer, path, shown });
            }
        }
    }

    // Coalesce presence, regular-file, and stamp lookups into one stat per unique resolved path.
    // Capture the digest cache generation beforehand so a concurrent save invalidation cannot pair
    // an earlier stat stamp with a later cache entry.
    type LinkStatus = (Option<bool>, Option<(LinkState, String)>, Option<(std::time::SystemTime, u64)>);
    let mut statuses: std::collections::HashMap<String, LinkStatus> = std::collections::HashMap::with_capacity(unique_shown.len());
    let mut digests_map: std::collections::HashMap<(PathBuf, bool), Option<FileDigests>> = std::collections::HashMap::new();
    if !unique_shown.is_empty() {
        let stat_generation = digests_cache().lock().ok().map(|d| d.generation);
        for shown in unique_shown {
            let (found, presence, stamp) = link_stat(Path::new(&shown), own);
            statuses.insert(shown, (found, presence.map(|why| (why.state, why.reason)), stamp));
        }

        // Deduplicate SHA-256 checks per unique resolved `(absolute_path, any)` and hash uncached
        // files in parallel. Left-out links are unconditionally out of date when present, so their
        // files need not be read or hashed here.
        struct DigestJobMeta {
            need_whole: bool,
            stamp: Option<(std::time::SystemTime, u64)>,
        }
        let mut digest_meta: std::collections::HashMap<(PathBuf, bool), DigestJobMeta> = std::collections::HashMap::new();
        let mut digest_keys: Vec<(PathBuf, bool)> = Vec::new();
        for entry in &entries {
            let ListEntry::LookUp { shown, abs, any, kept_sha256, is_left_out, .. } = entry else { continue };
            if *is_left_out || kept_sha256.is_none() {
                continue;
            }
            let Some((Some(true), _, stamp)) = statuses.get(shown) else {
                continue;
            };
            let needs = kept_sha256.as_deref().is_some_and(|k| !k.starts_with(CONTENT_DIGEST_PREFIX));
            let key = (abs.clone(), *any);
            match digest_meta.entry(key.clone()) {
                std::collections::hash_map::Entry::Occupied(mut existing) => {
                    existing.get_mut().need_whole |= needs;
                }
                std::collections::hash_map::Entry::Vacant(vacant) => {
                    vacant.insert(DigestJobMeta { need_whole: needs, stamp: *stamp });
                    digest_keys.push(key);
                }
            }
        }
        struct UncachedDigest {
            abs: PathBuf,
            any: bool,
            need_whole: bool,
            generation: u64,
            stamp: Option<(std::time::SystemTime, u64)>,
        }
        let mut uncached: Vec<UncachedDigest> = Vec::new();
        if !digest_keys.is_empty()
            && let Some(stat_generation) = stat_generation
            && let Ok(mut cache) = digests_cache().lock()
        {
            let current_generation = cache.generation;
            for (abs, any) in digest_keys {
                let meta = digest_meta.get(&(abs.clone(), any));
                let need_whole = meta.is_some_and(|m| m.need_whole);
                let stamp = meta.and_then(|m| m.stamp);
                if current_generation == stat_generation
                    && let Some(stamp) = stamp
                    && let Some(entry) = cache.entries.get(&(abs.clone(), any))
                    && entry.stamp == stamp
                    && (!need_whole || entry.digests.has_whole())
                {
                    digests_map.insert((abs, any), Some(entry.digests.clone()));
                } else {
                    uncached.push(UncachedDigest {
                        abs,
                        any,
                        need_whole,
                        generation: stat_generation,
                        stamp: (current_generation == stat_generation).then_some(stamp).flatten(),
                    });
                }
            }
        }
        if !uncached.is_empty() {
            let computed = map_link_work(&uncached, |item| compute_file_sha256(&item.abs, own, item.any, item.need_whole));
            for (item, outcome) in uncached.into_iter().zip(computed) {
                let digest = match outcome.flatten() {
                    Some((d, bytes_hash)) => {
                        if let Some(stamp) = item.stamp {
                            store_cached_entry(
                                item.abs.clone(),
                                item.any,
                                item.generation,
                                DigestEntry { stamp, bytes_hash, digests: d.clone(), link_paths: None },
                            );
                        }
                        Some(d)
                    }
                    None => None,
                };
                digests_map.insert((item.abs, item.any), digest);
            }
        }
    }

    let mut observations = Vec::new();
    let mut recorded_stamps: std::collections::BTreeMap<u64, Option<(std::time::SystemTime, u64)>> = std::collections::BTreeMap::new();
    // How the link keeps its design: whether it keeps the design's components, and which of its
    // occurrences are flexible.
    let keeping = |c: u64| -> (bool, Vec<u64>) {
        let structure = s.doc.links.get(&c).is_some_and(|link| link.tree.is_some());
        (structure, flexible_occurrences(s, c))
    };
    let links: Vec<LinkInfo> = entries
        .into_iter()
        .map(|entry| match entry {
            ListEntry::Empty { c, name, configuration } => {
                recorded_stamps.insert(c, None);
                let (structure, flexible) = keeping(c);
                LinkInfo::Looked {
                    component: c,
                    configuration,
                    importer: None,
                    name,
                    path: String::new(),
                    file: String::new(),
                    found: None,
                    changed: None,
                    structure,
                    flexible,
                    state: None,
                    reason: None,
                }
            }
            ListEntry::ImporterNotAllowed { c, name, configuration, importer, path, shown, reason } => {
                recorded_stamps.insert(c, None);
                let (structure, flexible) = keeping(c);
                LinkInfo::Looked {
                    component: c,
                    configuration,
                    importer,
                    name,
                    path,
                    file: shown,
                    found: None,
                    changed: None,
                    structure,
                    flexible,
                    state: Some(LinkState::NotAllowed),
                    reason: Some(reason),
                }
            }
            ListEntry::Network { c, name, configuration, importer, path, shown, host } => {
                recorded_stamps.insert(c, None);
                LinkInfo::Network {
                    component: c,
                    configuration,
                    importer,
                    name,
                    path,
                    file: shown,
                    found: None,
                    state: LinkState::NotAllowed,
                    reason: format!("on the network location \\\\{host}, which is not allowed"),
                    host,
                }
            }
            ListEntry::Device { c, name, configuration, importer, path, shown } => {
                recorded_stamps.insert(c, None);
                LinkInfo::Device {
                    component: c,
                    configuration,
                    importer,
                    name,
                    path,
                    file: shown,
                    found: None,
                    state: LinkState::Unreadable,
                    reason: "names a device, not a file".into(),
                }
            }
            ListEntry::LookUp { c, name, configuration, importer, path, shown, abs, any, kept_sha256, is_left_out } => {
                let (found, presence, stamp) = statuses.get(&shown).cloned().unwrap_or((None, None, None));
                recorded_stamps.insert(c, if found == Some(true) { stamp } else { None });
                // Whether the file is no longer what this design last read (#9739): `null`
                // when it isn't found, or the link keeps no digest (made before they were).
                // A link opened without its bodies has read nothing of its file yet, so its file
                // is not read or hashed here; when present it is unconditionally out of date, while
                // still recording an unread observation token for `design.links_changed` listeners.
                let (current, changed) = if is_left_out {
                    let present = found == Some(true);
                    let token = present.then(|| match stamp {
                        Some((mtime, len)) => match mtime.duration_since(std::time::UNIX_EPOCH) {
                            Ok(d) => format!("left-out:{}:{}:{}", d.as_secs(), d.subsec_nanos(), len),
                            Err(e) => {
                                let d = e.duration();
                                format!("left-out:-{}:{}:{}", d.as_secs(), d.subsec_nanos(), len)
                            }
                        },
                        None => "left-out:present".to_string(),
                    });
                    (token, present.then_some(true))
                } else {
                    let current = kept_sha256
                        .as_ref()
                        .filter(|_| found == Some(true))
                        .and_then(|kept| digests_map.get(&(abs, any)).cloned().flatten().and_then(|d| d.against(kept).map(str::to_string)));
                    let changed = current.as_ref().zip(kept_sha256.as_ref()).map(|(now, kept)| now != kept);
                    (current, changed)
                };
                if let (Some(digest), Some(changed)) = (current, changed)
                    && (changed || s.plugin_state.link_changes.get(&c).is_some_and(|change| !change.read))
                {
                    observations.push((c, shown.clone(), digest, !changed));
                }
                // Why a file that can't be reached can't be: `None` when it can be read.
                let (state, reason) = match presence {
                    Some((state, reason)) => (Some(state), Some(reason)),
                    None => (None, None),
                };
                let (structure, flexible) = keeping(c);
                LinkInfo::Looked {
                    component: c,
                    configuration,
                    importer,
                    name,
                    path,
                    file: shown,
                    found,
                    changed,
                    structure,
                    flexible,
                    state,
                    reason,
                }
            }
        })
        .collect();
    if only.is_some() {
        s.last_link_stamps.append(&mut recorded_stamps);
    } else {
        s.last_link_stamps = recorded_stamps;
    }
    for (component, path, digest, read) in observations {
        crate::plugin::record_link_change(s, component, path, digest, read);
    }
    reply("component.links", LinksResult { links, param_warnings: Vec::new() })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    /// Each body's name, volume, stamped component and recorded component.
    fn stamped(model: &solidcraft_doc::Model, doc: &solidcraft_doc::Document) -> Vec<(String, i64, u64, u64)> {
        let state = model.state();
        let bodies = state.bodies.iter();
        let mut shown: Vec<_> = bodies
            .map(|b| {
                let volume = (b.body.volume_at(1e-3).unwrap() * 10.0).round() as i64;
                (b.name.clone(), volume, b.component, doc.model_body_component(b))
            })
            .collect();
        shown.sort();
        shown
    }

    /// The session's kept model, which is what a fresh evaluation of its design gives.
    fn as_fresh(s: &Session, case: &str) -> Vec<(String, i64, u64, u64)> {
        let mut fresh = solidcraft_doc::Model::new();
        fresh.evaluate(&s.doc);
        assert_eq!(stamped(&s.model, &s.doc), stamped(&fresh, &s.doc), "{case}");
        stamped(&s.model, &s.doc)
    }

    /// #33535: Break Link puts an inserted design's bodies in its components by their records
    /// alone. A later cut must work on them there, in the session and in the design saved and
    /// opened again, with its model cache and without.
    #[test]
    fn a_cut_after_break_link_sees_bodies_in_their_subcomponents() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-records-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("unit.solidcraft");
        let mut source = Session::default();
        run(&mut source, "component.create", json!({"name": "P", "parent": "root", "activate": true}));
        run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "One"}));
        run(&mut source, "file.save", json!({"path": path}));
        let cut = json!({"length": 4, "width": 4, "height": 10, "corner": [2, 2, 5], "operation": "cut"});
        for cache in [true, false] {
            let mut host = Session::default();
            run(&mut host, "component.insert_design", json!({"path": path, "structure": true}));
            run(&mut host, "component.break_link", json!({"component": "unit"}));
            as_fresh(&host, "link broken");
            let broken = dir.join(format!("broken-{cache}.solidcraft"));
            run(&mut host, "file.save", json!({"path": broken, "cache": cache}));
            run(&mut host, "component.activate", json!({"component": "P"}));
            run(&mut host, "solid.box", cut.clone());
            let live = as_fresh(&host, "cut");
            assert_eq!(live.iter().map(|b| (b.0.as_str(), b.1)).collect::<Vec<_>>(), [("One", 9200)], "cache {cache}");

            let saved = dir.join(format!("cut-{cache}.solidcraft"));
            run(&mut host, "file.save", json!({"path": saved, "cache": cache}));
            let bytes = std::fs::read(&saved).unwrap();
            let reader = solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(&bytes[..])).unwrap();
            assert_eq!(reader.has_model_cache(), cache);
            let mut reopened = Session::default();
            run(&mut reopened, "doc.open", json!({"path": saved}));
            assert_eq!(as_fresh(&reopened, "reopened"), live, "cache {cache}");

            // Cut only after opening the design as it was saved with the link just broken.
            let mut later = Session::default();
            run(&mut later, "doc.open", json!({"path": broken}));
            as_fresh(&later, "opened after break");
            run(&mut later, "component.activate", json!({"component": "P"}));
            run(&mut later, "solid.box", cut.clone());
            assert_eq!(as_fresh(&later, "cut after opening"), live, "cache {cache}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #33535: Update Links after the linked design moved a body to another component leaves the
    /// kept model as a fresh evaluation makes it.
    #[test]
    fn update_links_after_a_body_changed_component_restamps_it() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-moved-body-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("unit.solidcraft");
        let mut source = Session::default();
        run(&mut source, "component.create", json!({"name": "Q", "parent": "root", "activate": false}));
        run(&mut source, "component.create", json!({"name": "P", "parent": "root", "activate": true}));
        run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "One"}));
        run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Two"}));
        run(&mut source, "file.save", json!({"path": path}));
        let mut host = Session::default();
        run(&mut host, "component.insert_design", json!({"path": path, "structure": true}));
        let before = as_fresh(&host, "inserted");
        run(&mut source, "component.move_bodies", json!({"bodies": ["Two"], "component": "Q"}));
        run(&mut source, "file.save", json!({}));
        run(&mut host, "component.update_links", json!({}));
        assert_ne!(as_fresh(&host, "updated"), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #33535: a file whose saved model holds a body in another component than the design
    /// records is shown as saved by `Session::provisional_from` and `Session::opened`: neither
    /// evaluates anything (`provisional_from` says it shows a model "without evaluating
    /// anything"). An evaluation the caller makes puts the model right, and a later default-scope
    /// cut works as on a fresh one; `doc.open` and the steps a web app opens in evaluate the design
    /// themselves (the next test).
    #[test]
    fn opening_a_file_with_stale_component_stamps_evaluates_nothing_itself() {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "P", "parent": "root", "activate": false}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "One"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [6, 0, 0], "body_name": "Two"}));
        let part = s.doc.components.iter().find(|c| c.name == "P").map(|c| c.id).unwrap();
        let mut file = s.model.saved(&s.doc).expect("the model is saved");
        for body in file.records["model_bodies"].as_array_mut().unwrap() {
            if body["name"] == "Two" {
                body["component"] = json!(part);
            }
        }
        let doc = (*s.doc).clone();
        let opened = [
            ("provisional_from", Session::provisional_from(doc.clone(), &file).expect("shown")),
            ("opened", Session::opened(doc.clone(), Some(&file))),
        ];
        for (how, mut opened) in opened {
            assert_eq!(opened.model.last_recomputed, 0, "{how}: nothing is evaluated to show the saved model");
            assert!(!opened.model.is_current(&opened.doc), "{how}: the stale model does not stand");
            assert!(opened.model.state().bodies.iter().any(|b| b.name == "Two" && b.component == part), "{how}: shown as saved");
            let doc = opened.doc.clone();
            opened.model.evaluate(&doc);
            assert_eq!(as_fresh(&opened, how), stamped(&opened.model, &doc), "{how}");
            assert!(opened.model.is_current(&doc), "{how}");
        }
    }

    /// #33535: a file this build saved whose model holds a body in another component than the
    /// design records is put right with no edit, by every way the session opens a file. `doc.open`
    /// runs through `Session::execute` (a window's file load, a script, the CLI), whose refresh
    /// after the command evaluates the design; the steps a web app opens in evaluate it in
    /// `OpenSteps::finish`. Only the stale result is evaluated again, the bodies end in their
    /// recorded components and the model stands. A file whose stamps hold opens as before.
    #[test]
    fn opening_a_file_with_stale_component_stamps_puts_it_right_with_no_edit() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "P", "parent": "root", "activate": false}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "One"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [6, 0, 0], "body_name": "Two"}));
        let part = s.doc.components.iter().find(|c| c.name == "P").map(|c| c.id).unwrap();
        let sound = s.model.saved(&s.doc).expect("the model is saved");
        // Both bodies were made in the active component, the root.
        let root = sound.records["model_bodies"].as_array().unwrap().iter().find(|b| b["name"] == "One").unwrap()["component"].as_u64().unwrap();
        assert_ne!(root, part);
        let write = |name: &str, doc: &solidcraft_doc::Document, saved: &solidcraft_doc::SavedModel| {
            let bytes = solidcraft_io::write_design_container_with_cache(doc, solidcraft_io::DesignCompression::Fast, None, Some(saved)).unwrap();
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let components = |s: &Session| {
            let mut shown: Vec<_> = s.model.state().bodies.iter().map(|b| (b.name.clone(), b.component)).collect();
            shown.sort();
            shown
        };

        // A file whose stamps hold opens as it always has: nothing evaluates beside the window.
        let mut held = Session::default();
        run(&mut held, "doc.open", json!({"path": write("held.sc", &s.doc, &sound), "reuse_import": false}));
        assert!(!held.rechecking(), "no evaluation for a model whose stamps hold");
        assert_eq!(components(&held), [("One".to_string(), root), ("Two".to_string(), root)]);

        // The design records Two in P since the model was evaluated, and the file keeps that
        // model for the new design, as builds before #33535 saved it.
        let mut moved = (*s.doc).clone();
        moved.body_components.insert("Two".into(), part);
        let stale = s.model.saved_before_stamps_for_tests(&moved).expect("an older build saved the model");
        let stale_path = write("stale.sc", &moved, &stale);
        let recorded = [("One".to_string(), root), ("Two".to_string(), part)];

        // `doc.open` through the session, as a window's file load, a script or the CLI runs it.
        let mut executed = Session::default();
        run(&mut executed, "doc.open", json!({"path": stale_path, "reuse_import": false}));
        assert!(!executed.rechecking());
        // Only Two was evaluated again: the file's model was taken, not a fresh evaluation.
        assert_eq!(executed.model.last_recomputed, 1);
        assert_eq!(components(&executed), recorded);
        assert!(executed.model.is_current(&executed.doc));
        assert!(!executed.is_dirty());

        // The steps a web app opens a file in.
        let mut stepped = Session::default();
        let steps = super::super::OpenSteps::start(&json!({"path": stale_path, "reuse_import": false}), stepped.validation())
            .unwrap()
            .expect("a design is opened in steps");
        steps.finish(&mut stepped).unwrap();
        assert!(!stepped.rechecking());
        assert_eq!(stepped.model.last_recomputed, 1, "the file's model was taken, not a fresh evaluation");
        assert_eq!(components(&stepped), recorded);
        assert!(stepped.model.is_current(&stepped.doc));
        assert!(!stepped.is_dirty());
    }

    fn save_box(path: &Path, height: f64) {
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 10, "width": 20, "height": height, "body_name": "Plate"}));
        run(&mut part, "file.save", json!({"path": path}));
    }

    /// Relink Source: a linked body the new design lacks takes its hidden, locked and see-through
    /// settings with it, as Delete does, so a body that comes in later under its name starts
    /// shown; the settings of a body that stays are kept.
    #[test]
    fn relink_forgets_how_a_vanished_linked_body_was_shown() {
        let dir = std::env::temp_dir().join(format!("solidcraft-relink-vanished-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.sc"), dir.join("b.sc"));
        let save = |path: &std::path::Path, bodies: &[(&str, f64, f64)]| {
            let mut p = Session::default();
            for (name, height, x) in bodies {
                run(&mut p, "solid.box", json!({"length": 10, "width": 20, "height": height, "x": x, "body_name": name}));
            }
            run(&mut p, "file.save", json!({"path": path}));
        };
        save(&a, &[("Plate", 5.0, 0.0), ("Helper", 4.0, 30.0), ("Tall", 9.0, 60.0)]);
        save(&b, &[("Plate", 8.0, 0.0)]);
        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": a}))["component"].as_u64().unwrap();
        run(&mut s, "browser.visibility", json!({"items": ["Helper"], "visible": false}));
        run(&mut s, "browser.opacity", json!({"percent": 40, "bodies": ["Tall"]}));
        s.visibility.locked_bodies.extend(["Plate".to_string(), "Helper".to_string(), "Tall".to_string()]);
        run(&mut s, "component.relink", json!({"component": comp, "path": b}));
        assert!(s.visibility.hidden_bodies.is_empty(), "{:?}", s.visibility.hidden_bodies);
        assert_eq!(s.visibility.locked_bodies, ["Plate"]);
        assert!(s.visibility.opacity.bodies().is_empty(), "{:?}", s.visibility.opacity.bodies());
        // Undo of the relink gives the settings back.
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility.hidden_bodies, ["Helper"]);
        assert_eq!(s.visibility.locked_bodies.len(), 3);
        assert_eq!(s.visibility.opacity.bodies().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Relink Source as the window runs it: on a copy of the session, taken in with
    /// `accept_computed`. A vanished body's hidden, locked and see-through settings go on that
    /// path too, so a later body of its name starts plain, and Undo gives them back.
    #[test]
    fn relink_on_a_copy_forgets_how_a_vanished_linked_body_was_shown() {
        let dir = std::env::temp_dir().join(format!("solidcraft-relink-vanished-copy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.sc"), dir.join("b.sc"));
        let save = |path: &std::path::Path, bodies: &[(&str, f64, f64)]| {
            let mut p = Session::default();
            for (name, height, x) in bodies {
                run(&mut p, "solid.box", json!({"length": 10, "width": 20, "height": height, "x": x, "body_name": name}));
            }
            run(&mut p, "file.save", json!({"path": path}));
        };
        save(&a, &[("Plate", 5.0, 0.0), ("Helper", 4.0, 30.0), ("Tall", 9.0, 60.0)]);
        save(&b, &[("Plate", 8.0, 0.0)]);
        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": a}))["component"].as_u64().unwrap();
        run(&mut s, "browser.visibility", json!({"items": ["Helper"], "visible": false}));
        run(&mut s, "browser.opacity", json!({"percent": 40, "bodies": ["Tall"]}));
        s.visibility.locked_bodies.extend(["Plate".to_string(), "Helper".to_string(), "Tall".to_string()]);
        let mut copy = s.scratch();
        run(&mut copy, "component.relink", json!({"component": comp, "path": b}));
        s.accept_computed(copy).unwrap();
        assert!(s.visibility.hidden_bodies.is_empty(), "{:?}", s.visibility.hidden_bodies);
        assert_eq!(s.visibility.locked_bodies, ["Plate"]);
        assert!(s.visibility.opacity.bodies().is_empty(), "{:?}", s.visibility.opacity.bodies());
        // Undo of the relink gives the settings back.
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility.hidden_bodies, ["Helper"]);
        assert_eq!(s.visibility.locked_bodies.len(), 3);
        assert_eq!(s.visibility.opacity.bodies().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Update Links: a linked body the design no longer has takes its hidden, locked and
    /// see-through settings with it, so a body that comes in later under its name starts shown;
    /// the settings of a body that stays are kept, and Undo gives all of them back.
    #[test]
    fn update_links_forgets_how_a_vanished_linked_body_was_shown() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-vanished-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("part.sc");
        let save = |bodies: &[(&str, f64, f64)]| {
            let mut p = Session::default();
            for (name, height, x) in bodies {
                run(&mut p, "solid.box", json!({"length": 10, "width": 20, "height": height, "x": x, "body_name": name}));
            }
            run(&mut p, "file.save", json!({"path": part}));
        };
        save(&[("Plate", 5.0, 0.0), ("Helper", 4.0, 30.0), ("Tall", 9.0, 60.0)]);
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": part}));
        run(&mut s, "browser.visibility", json!({"items": ["Helper"], "visible": false}));
        run(&mut s, "browser.opacity", json!({"percent": 40, "bodies": ["Tall"]}));
        s.visibility.locked_bodies.extend(["Plate".to_string(), "Tall".to_string()]);
        // The design drops Helper and Tall: their settings go, Plate's stay.
        save(&[("Plate", 8.0, 0.0)]);
        assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"], json!(["part"]));
        assert!(s.visibility.hidden_bodies.is_empty(), "{:?}", s.visibility.hidden_bodies);
        assert_eq!(s.visibility.locked_bodies, ["Plate"]);
        assert!(s.visibility.opacity.bodies().is_empty(), "{:?}", s.visibility.opacity.bodies());
        // Bodies of those names that come in later start shown.
        save(&[("Plate", 8.0, 0.0), ("Helper", 4.0, 30.0), ("Tall", 9.0, 60.0)]);
        run(&mut s, "component.update_links", json!({}));
        assert!(s.body_visible("Helper") && s.body_visible("Tall"), "{:?}", s.visibility.hidden_bodies);
        assert_eq!(s.visibility.locked_bodies, ["Plate"]);
        assert!(s.visibility.opacity.bodies().is_empty());
        // Undo of the update that dropped them gives their settings back.
        save(&[("Plate", 8.0, 0.0)]);
        run(&mut s, "browser.visibility", json!({"items": ["Helper"], "visible": false}));
        run(&mut s, "component.update_links", json!({}));
        assert!(s.visibility.hidden_bodies.is_empty());
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility.hidden_bodies, ["Helper"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Update Links as the window runs it: on a copy of the session, taken in with
    /// `accept_computed`. A vanished body's hidden, locked and see-through settings go on that
    /// path too, so a body that comes in later under its name starts shown.
    #[test]
    fn update_links_on_a_copy_forgets_how_a_vanished_linked_body_was_shown() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-vanished-copy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("part.sc");
        let save = |bodies: &[(&str, f64, f64)]| {
            let mut p = Session::default();
            for (name, height, x) in bodies {
                run(&mut p, "solid.box", json!({"length": 10, "width": 20, "height": height, "x": x, "body_name": name}));
            }
            run(&mut p, "file.save", json!({"path": part}));
        };
        let update_on_a_copy = |s: &mut Session| {
            let mut copy = s.scratch();
            assert_eq!(run(&mut copy, "component.update_links", json!({}))["updated"], json!(["part"]));
            s.accept_computed(copy).unwrap();
        };
        save(&[("Plate", 5.0, 0.0), ("Helper", 4.0, 30.0), ("Tall", 9.0, 60.0)]);
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": part}));
        run(&mut s, "browser.visibility", json!({"items": ["Helper"], "visible": false}));
        run(&mut s, "browser.opacity", json!({"percent": 40, "bodies": ["Tall"]}));
        s.visibility.locked_bodies.extend(["Plate".to_string(), "Tall".to_string()]);
        // The design drops Helper and Tall: their settings go, Plate's stay.
        save(&[("Plate", 8.0, 0.0)]);
        update_on_a_copy(&mut s);
        assert!(s.visibility.hidden_bodies.is_empty(), "{:?}", s.visibility.hidden_bodies);
        assert_eq!(s.visibility.locked_bodies, ["Plate"]);
        assert!(s.visibility.opacity.bodies().is_empty(), "{:?}", s.visibility.opacity.bodies());
        // Bodies of those names that come in later start shown, whole and unlocked.
        save(&[("Plate", 8.0, 0.0), ("Helper", 4.0, 30.0), ("Tall", 9.0, 60.0)]);
        update_on_a_copy(&mut s);
        assert!(s.body_visible("Helper") && s.body_visible("Tall"), "{:?}", s.visibility.hidden_bodies);
        assert_eq!(s.visibility.locked_bodies, ["Plate"]);
        assert!(s.visibility.opacity.bodies().is_empty(), "{:?}", s.visibility.opacity.bodies());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The reply names the component the insert made, as the design holds it: a name is trimmed,
    /// and a blank one is the file's name.
    #[test]
    fn insert_design_replies_with_the_name_the_component_holds() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-name-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("part.sc");
        let mut source = Session::default();
        run(&mut source, "solid.box", json!({"length": 10, "width": 20, "height": 5, "body_name": "Plate"}));
        run(&mut source, "file.save", json!({"path": part}));
        let mut s = Session::default();
        let padded = run(&mut s, "component.insert_design", json!({"path": part, "name": "  Bracket  "}));
        assert_eq!(padded["name"], json!("Bracket"), "{padded}");
        let blank = run(&mut s, "component.insert_design", json!({"path": part, "name": "   "}));
        for reply in [&padded, &blank] {
            let held = s.doc.components.iter().find(|c| Some(c.id) == reply["component"].as_u64()).map(|c| c.name.clone());
            assert_eq!(reply["name"].as_str(), held.as_deref(), "{reply}");
        }
        // The name the reply gives finds the component again.
        let found = run(&mut s, "component.activate", json!({"component": padded["name"]}));
        assert_eq!(found["active"], padded["component"], "{found}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #25107: a design inserted as a component keeps the bodies it saved hidden hidden, as
    /// opening it does, and so does a copy of that component pasted from it.
    #[test]
    fn inserted_design_keeps_the_bodies_it_saved_hidden() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-hidden-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("part.sc");
        let mut source = Session::default();
        run(&mut source, "solid.box", json!({"length": 10, "width": 20, "height": 5, "body_name": "Plate"}));
        run(&mut source, "solid.box", json!({"length": 4, "width": 4, "height": 4, "x": 30, "body_name": "Helper"}));
        run(&mut source, "browser.visibility", json!({"items": ["Helper"], "visible": false}));
        run(&mut source, "file.save", json!({"path": part}));
        let mut s = Session::default();
        let inserted = run(&mut s, "component.insert_design", json!({"path": part}));
        let bodies: Vec<String> = serde_json::from_value(inserted["bodies"].clone()).unwrap();
        let shown: Vec<&String> = bodies.iter().filter(|b| s.body_visible(b)).collect();
        assert_eq!(shown.len(), 1, "only the plate is shown: {bodies:?} {:?}", s.visibility.hidden_bodies);
        let comp = inserted["component"].as_u64().unwrap();
        for command in ["occurrence.copy", "component.paste_new"] {
            let before: std::collections::HashSet<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
            run(&mut s, command, json!({"component": comp, "translate": [0, 50, 0]}));
            let added: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).filter(|n| !before.contains(n)).collect();
            let shown: Vec<&String> = added.iter().filter(|b| s.body_visible(b)).collect();
            assert_eq!((added.len(), shown.len()), (2, 1), "{command}: {added:?} {:?}", s.visibility.hidden_bodies);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A design inserted from a file is named after the file, not the name stored inside it: a
    /// copy of `A.sc` saved as `B.sc` comes in as "B". The stored name is used only when there is
    /// no file (a design held in memory), and a name the call gives wins over both.
    #[test]
    fn inserted_design_is_named_after_its_file_not_its_stored_name() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-stem-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("A.sc"), dir.join("B.sc"));
        let mut source = Session::default();
        run(&mut source, "file.new", json!({"name": "A"}));
        run(&mut source, "solid.box", json!({"length": 10, "width": 20, "height": 5, "body_name": "Plate"}));
        run(&mut source, "file.save", json!({"path": a}));
        std::fs::copy(&a, &b).unwrap();
        assert_eq!(solidcraft_io::read_design_with_model(&std::fs::read(&b).unwrap()).unwrap().0.name, "A", "B.sc stores the name A");

        let mut s = Session::default();
        let name = |s: &Session, inserted: &Value| {
            let id = inserted["component"].as_u64().unwrap();
            s.doc.components.iter().find(|c| c.id == id).unwrap().name.clone()
        };
        let first = run(&mut s, "component.insert_design", json!({"path": b}));
        assert_eq!(name(&s, &first), "B", "{first}");
        // Inserting the same file again makes a second component with the same name, as
        // inserting any file twice does; one more occurrence of the first keeps its component.
        let second = run(&mut s, "component.insert_design", json!({"path": b, "translate": [40, 0, 0]}));
        assert_ne!(second["component"], first["component"], "{second}");
        assert_eq!(name(&s, &second), "B", "{second}");
        let reused = run(&mut s, "component.insert_design", json!({"path": b, "reuse": true, "translate": [80, 0, 0]}));
        assert!(reused["component"] == first["component"] || reused["component"] == second["component"], "{reused}");
        assert_eq!(name(&s, &reused), "B", "{reused}");
        // The file A.sc is still "A", a name the call gives is kept, and a design with no file
        // takes the name it stores.
        let original = run(&mut s, "component.insert_design", json!({"path": a, "translate": [0, 40, 0]}));
        assert_eq!(name(&s, &original), "A", "{original}");
        let named = run(&mut s, "component.insert_design", json!({"path": b, "name": "Bracket", "translate": [0, 80, 0]}));
        assert_eq!(name(&s, &named), "Bracket", "{named}");
        let held = run(&mut s, "component.insert_design", json!({"document": source.doc.to_json(), "translate": [0, 120, 0]}));
        assert_eq!(name(&s, &held), "A", "{held}");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn volume(s: &mut Session) -> f64 {
        run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
    }

    fn measure(s: &mut Session) -> (f64, f64) {
        let m = run(s, "inspect.measure", json!({}));
        (m["total"]["volume_mm3"].as_f64().unwrap(), m["total"]["area_mm2"].as_f64().unwrap())
    }

    /// A 10 mm cube design, and a session with three placements of it at x = 0, 30 and 60 and a pin.
    fn three_cubes(tag: &str, edge: f64) -> (Session, std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("solidcraft-join-reused-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cube = dir.join("cube.sc");
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": edge, "width": edge, "height": edge, "body_name": "Cube"}));
        run(&mut part, "file.save", json!({"path": cube}));
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": cube, "name": "P1"}));
        for (name, x) in [("P2", 30), ("P3", 60)] {
            run(&mut s, "component.insert_design", json!({"path": cube, "name": name, "matrix": [[1,0,0,x],[0,1,0,0],[0,0,1,0]], "reuse": true}));
        }
        (s, dir, cube)
    }

    fn placed_at(s: &Session) -> Vec<f64> {
        let linked = s.doc.links.keys().next().copied().unwrap();
        let mut xs: Vec<f64> = s.doc.occurrences.iter().filter(|o| o.component == linked).map(|o| o.transform[3][0]).collect();
        xs.sort_by(f64::total_cmp);
        xs
    }

    /// joining the middle of three placements consumes that placement only, as joining a copy made on its own.
    #[test]
    fn joining_the_middle_of_three_placements_consumes_only_it() {
        let (mut s, dir, cube) = three_cubes("mid", 10.0);
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 20, "base": [35, 5, -5], "body_name": "Pin"}));
        let before = measure(&mut s);
        run(&mut s, "solid.combine", json!({"target": "Pin", "tools": ["Cube (P1:2)"], "operation": "join"}));
        // The same join of a cube made on its own, in the same place.
        let mut r = Session::default();
        run(&mut r, "component.insert_design", json!({"path": cube, "name": "P2", "matrix": [[1,0,0,30],[0,1,0,0],[0,0,1,0]]}));
        run(&mut r, "solid.cylinder", json!({"radius": 3, "height": 20, "base": [35, 5, -5], "body_name": "Pin"}));
        run(&mut r, "solid.combine", json!({"target": "Pin", "tools": ["Cube"], "operation": "join"}));
        let (joined_only_v, joined_only_a) = measure(&mut r);
        let (all_v, all_a) = measure(&mut s);
        let (others_v, others_a) = (2000.0, 1200.0);
        assert!((all_v - others_v - joined_only_v).abs() <= 1e-12 * all_v, "{all_v} {joined_only_v}");
        assert!((all_a - others_a - joined_only_a).abs() <= 1e-12 * all_a, "{all_a} {joined_only_a}");
        assert!(all_v < before.0 + 1e-9, "the join cannot add material");
        assert_eq!(placed_at(&s), vec![0.0, 60.0], "the other placements keep their places and link");
        assert_eq!(s.doc.links.len(), 1, "the copy is not linked: only the part's link remains");
        assert_eq!(s.doc.notes.len(), 1, "the user is told the placement was made independent");
        assert!(s.doc.notes[0].text.contains("independent"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// two placements of one part joined into each other.
    #[test]
    fn joining_two_placements_of_one_part_into_each_other_keeps_the_third() {
        let (mut s, dir, cube) = three_cubes("two", 10.0);
        run(&mut s, "solid.combine", json!({"target": "Cube", "tools": ["Cube (P1:2)"], "operation": "join", "touching": "one_body"}));
        assert_eq!(placed_at(&s), vec![60.0], "only the third placement is still the linked part");
        // The same two cubes made on their own, joined.
        let mut r = Session::default();
        run(&mut r, "component.insert_design", json!({"path": cube, "name": "A"}));
        run(&mut r, "component.insert_design", json!({"path": cube, "name": "B", "matrix": [[1,0,0,30],[0,1,0,0],[0,0,1,0]]}));
        let names: Vec<String> = r.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        run(&mut r, "solid.combine", json!({"target": names[0], "tools": [names[1]], "operation": "join", "touching": "one_body"}));
        let (rv, ra) = measure(&mut r);
        let (v, a) = measure(&mut s);
        assert!((v - 1000.0 - rv).abs() <= 1e-12 * v && (a - 600.0 - ra).abs() <= 1e-12 * a, "{v} {rv} {a} {ra}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// after the join the source is edited: the linked placements follow it, the joined one does not.
    #[test]
    fn editing_the_source_after_a_join_updates_linked_placements_only() {
        let (mut s, dir, cube) = three_cubes("edit", 10.0);
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 20, "base": [35, 5, -5], "body_name": "Pin"}));
        run(&mut s, "solid.combine", json!({"target": "Pin", "tools": ["Cube (P1:2)"], "operation": "join"}));
        let (v0, _) = measure(&mut s);
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Cube"}));
        run(&mut part, "file.save", json!({"path": cube}));
        run(&mut s, "component.update_links", json!({}));
        let (v1, _) = measure(&mut s);
        assert!((v1 - v0 - 2.0 * 7000.0).abs() < 1e-6, "two linked cubes grew from 1000 to 8000 each; the joined one stayed: {v0} {v1}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// the join through undo, redo, save and reload.
    #[test]
    fn a_join_of_one_placement_survives_undo_redo_and_reload() {
        let (mut s, dir, _) = three_cubes("undo", 10.0);
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 20, "base": [35, 5, -5], "body_name": "Pin"}));
        let before = measure(&mut s);
        run(&mut s, "solid.combine", json!({"target": "Pin", "tools": ["Cube (P1:2)"], "operation": "join"}));
        let joined = measure(&mut s);
        run(&mut s, "edit.undo", json!({}));
        let undone = measure(&mut s);
        assert!((undone.0 - before.0).abs() < 1e-9 && placed_at(&s) == vec![0.0, 30.0, 60.0], "undo restores all three placements");
        assert!(s.doc.notes.is_empty());
        run(&mut s, "edit.redo", json!({}));
        let redone = measure(&mut s);
        assert!((redone.0 - joined.0).abs() < 1e-9 && placed_at(&s) == vec![0.0, 60.0]);
        let saved = dir.join("out.sc");
        run(&mut s, "file.save", json!({"path": saved}));
        run(&mut s, "doc.open", json!({"path": saved}));
        let reloaded = measure(&mut s);
        assert!((reloaded.0 - joined.0).abs() < 1e-9 && (reloaded.1 - joined.1).abs() < 1e-9);
        assert_eq!(placed_at(&s), vec![0.0, 60.0]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A later placement as the combine's TARGET is made independent at its own placement.
    #[test]
    fn a_later_placement_as_the_target_is_cut_intersected_and_joined_at_its_place() {
        for placement in ["Cube (P1:2)", "Cube (P1:3)"] {
            let x = if placement.contains(":2") { 30.0 } else { 60.0 };
            for operation in ["cut", "intersect", "join"] {
                let (mut s, dir, cube) = three_cubes(&format!("target-{operation}-{x}"), 10.0);
                let pin = json!({"radius": 3, "height": 20, "base": [x + 5.0, 5, -5], "body_name": "Pin"});
                run(&mut s, "solid.cylinder", pin.clone());
                run(&mut s, "solid.combine", json!({"target": placement, "tools": ["Pin"], "operation": operation}));
                let mut r = Session::default();
                run(&mut r, "component.insert_design", json!({"path": cube, "name": "P", "matrix": [[1,0,0,x],[0,1,0,0],[0,0,1,0]]}));
                run(&mut r, "solid.cylinder", pin);
                run(&mut r, "solid.combine", json!({"target": "Cube", "tools": ["Pin"], "operation": operation}));
                let (rv, ra) = measure(&mut r);
                let (v, a) = measure(&mut s);
                assert!((v - 2000.0 - rv).abs() <= 1e-12 * v && (a - 1200.0 - ra).abs() <= 1e-12 * a, "{placement} {operation}: {v} {rv} {a} {ra}");
                let linked = s.doc.links.keys().next().copied().unwrap();
                assert_eq!(s.doc.occurrences.iter().filter(|o| o.component == linked).count(), 2, "{placement} {operation}");
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }

    /// The first placement joined into a later one, and the reverse, are joins of two placements.
    #[test]
    fn joining_the_first_placement_into_a_later_one_and_back() {
        for (target, tool) in [("Cube (P1:3)", "Cube"), ("Cube", "Cube (P1:3)"), ("Cube (P1:3)", "Cube (P1:2)"), ("Cube (P1:2)", "Cube (P1:3)")] {
            let (mut s, dir, cube) = three_cubes("both", 10.0);
            run(&mut s, "solid.combine", json!({"target": target, "tools": [tool], "operation": "join", "touching": "one_body"}));
            let mut r = Session::default();
            run(&mut r, "component.insert_design", json!({"path": cube, "name": "A"}));
            run(&mut r, "component.insert_design", json!({"path": cube, "name": "B", "matrix": [[1,0,0,60],[0,1,0,0],[0,0,1,0]]}));
            let names: Vec<String> = r.model.state().bodies.iter().map(|b| b.name.clone()).collect();
            run(&mut r, "solid.combine", json!({"target": names[0], "tools": [names[1]], "operation": "join", "touching": "one_body"}));
            let (rv, _) = measure(&mut r);
            let (v, _) = measure(&mut s);
            assert!((v - 1000.0 - rv).abs() <= 1e-12 * v, "{target} {tool}: {v} {rv}");
            let linked = s.doc.links.keys().next().copied().unwrap();
            assert_eq!(s.doc.occurrences.iter().filter(|o| o.component == linked).count(), 1, "{target} {tool}: one placement is left");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// Every placement of one part as a tool of one combine, and as target and tools.
    #[test]
    fn one_combine_takes_several_placements_of_the_same_part() {
        let (mut s, dir, cube) = three_cubes("several", 10.0);
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 20, "base": [5, 5, -5], "body_name": "Pin"}));
        run(
            &mut s,
            "solid.combine",
            json!({"target": "Pin", "tools": ["Cube", "Cube (P1:2)", "Cube (P1:3)"], "operation": "join", "touching": "one_body"}),
        );
        let mut r = Session::default();
        run(&mut r, "solid.cylinder", json!({"radius": 3, "height": 20, "base": [5, 5, -5], "body_name": "Pin"}));
        for (name, x) in [("A", 0), ("B", 30), ("C", 60)] {
            run(&mut r, "component.insert_design", json!({"path": cube, "name": name, "matrix": [[1,0,0,x],[0,1,0,0],[0,0,1,0]]}));
        }
        let tools: Vec<String> = r.model.state().bodies.iter().map(|b| b.name.clone()).filter(|n| n != "Pin").collect();
        run(&mut r, "solid.combine", json!({"target": "Pin", "tools": tools, "operation": "join", "touching": "one_body"}));
        let ((v, a), (rv, ra)) = (measure(&mut s), measure(&mut r));
        assert!((v - rv).abs() <= 1e-12 * v && (a - ra).abs() <= 1e-12 * a, "{v} {rv} {a} {ra}");
        // Target and tools from the same part.
        let (mut t, dir2, _) = three_cubes("several-target", 10.0);
        run(&mut t, "solid.combine", json!({"target": "Cube (P1:2)", "tools": ["Cube", "Cube (P1:3)"], "operation": "join", "touching": "one_body"}));
        assert!((measure(&mut t).0 - 3000.0).abs() <= 1e-9);
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(dir2);
    }

    /// #41806: a 60 x 40 x 5 `Panel` at the root, and a part `Latch` holding `Hook`, 10 x 10 x 8 on
    /// the panel at x 20..30, y 10..20, and `Cutter`, 10 x 10 x 10 through the panel below it.
    fn panel_and_latch() -> Session {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 5, "body_name": "Panel"}));
        run(&mut s, "component.create", json!({"name": "Latch", "activate": true}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 8, "corner": [20, 10, 5], "body_name": "Hook", "operation": "new"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 10, -5], "body_name": "Cutter", "operation": "new"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        s
    }

    /// The panel cut by the latch's cutter, tools not kept (or kept).
    fn slot(keep_tools: bool) -> Value {
        json!({"target": "Panel", "tools": ["Cutter"], "operation": "cut", "keep_tools": keep_tools})
    }

    /// Each body shown: its name, volume (mm³, to 1e-6), face count and the low corner of its box.
    fn bodies_shown(s: &mut Session) -> Vec<(String, i64, u64, [i64; 3])> {
        let m = run(s, "inspect.measure", json!({}));
        let mut shown: Vec<_> = m["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| {
                let at = |k: usize| b["bbox"]["min"][k].as_f64().unwrap().round() as i64;
                let volume = (b["volume_mm3"].as_f64().unwrap() * 1e6).round() as i64;
                (b["name"].as_str().unwrap().to_owned(), volume, b["faces"].as_u64().unwrap(), [at(0), at(1), at(2)])
            })
            .collect();
        shown.sort();
        shown
    }

    /// The same bodies right after `when`, after a full rebuild, and after saving and opening.
    #[track_caller]
    fn stays(s: &mut Session, when: &str, want: &[(String, i64, u64, [i64; 3])]) {
        assert_eq!(bodies_shown(s), want, "{when}");
        let rebuilt = run(s, "timeline.compute_all", json!({}));
        assert_eq!(rebuilt["errors"], 0, "{when}, rebuilt: {rebuilt}");
        assert_eq!(bodies_shown(s), want, "{when}, rebuilt");
        let dir = std::env::temp_dir().join(format!("solidcraft-placed-again-{}-{}", when.replace(' ', "-"), std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("latch.sc");
        run(s, "file.save", json!({"path": path}));
        let opened = run(s, "doc.open", json!({"path": path}));
        assert_eq!(opened["errors"], 0, "{when}, opened: {opened}");
        assert_eq!(bodies_shown(s), want, "{when}, opened");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// #41806: `Latch` placed again after a Combine used up its `Cutter`, tools not kept, would lose
    /// it at every placement, which the Combine refuses at the next rebuild. The new placements
    /// place a copy of its own, `Latch (2)`, as Paste New makes it: the part as it is shown, the
    /// cutter removed. The Combine keeps the placement it used, so the panel keeps its slot right
    /// after the placing, after a full rebuild and after opening: 60·40·5 − 10·10·5 = 11500 mm³ with
    /// 6 + 4 faces, and each placement shows its 10·10·8 = 800 mm³ hook alone, as a pattern of the
    /// part made after the Combine does. The copy places the part 30 along x; the mirror across
    /// x = 45 places it 40 along x, the part being symmetric about its own mid-plane x = 25; the
    /// pattern of the picked placement, 3 at 30 apart, made with a part placed moved active, places
    /// free copies 30 and 60 along x.
    #[test]
    fn a_part_placed_again_after_a_combine_used_its_body_places_a_copy_of_its_own() {
        let mm3 = |v: i64| v * 1_000_000;
        for (command, copies) in [
            ("occurrence.copy", vec![("Hook (2)", 50)]),
            ("component.mirror", vec![("Hook (2)", 60)]),
            ("solid.pattern.rectangular", vec![("Hook (2)", 50), ("Hook (2) (Latch (2):2)", 80)]),
        ] {
            let mut s = panel_and_latch();
            run(&mut s, "solid.combine", slot(false));
            let placed = match command {
                "occurrence.copy" => run(&mut s, command, json!({"component": "Latch", "translate": [30, 0, 0]})),
                "component.mirror" => run(&mut s, command, json!({"components": ["Latch"], "plane": {"origin": [45, 0, 0], "normal": [1, 0, 0]}})),
                _ => {
                    run(&mut s, "component.create", json!({"name": "Frame", "activate": false}));
                    run(&mut s, "occurrence.move", json!({"occurrence": "Frame:1", "translate": [0, 0, 50]}));
                    run(&mut s, "component.activate", json!({"component": "Frame"}));
                    let latch = s.doc.occurrences.iter().find(|o| o.name == "Latch:1").unwrap().id;
                    let pattern = json!({"occurrences": [[latch]], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30});
                    let placed = run(&mut s, command, pattern);
                    run(&mut s, "component.activate", json!({"component": 0}));
                    placed
                }
            };
            assert!(placed.get("failing").is_none(), "{command}: {placed}");
            let copy = s.doc.resolve_component("Latch (2)").unwrap().unwrap();
            let said = json!([{"part": "Latch", "copy": "Latch (2)", "component": copy, "combine": "Combine1", "body": "Cutter"}]);
            assert_eq!(placed["independent"], said, "{command}: {placed}");
            match command {
                "occurrence.copy" => assert_eq!(placed["component"], copy, "{placed}"),
                "component.mirror" => {
                    assert_eq!(placed["mirrored"][0]["component"], copy, "{placed}");
                    assert_eq!(placed["mirrored"][0]["follows"], false, "the copy does not follow the part's placement: {placed}");
                }
                _ => assert_eq!(placed["occurrences"].as_array().map(Vec::len), Some(2), "{placed}"),
            }
            // The copy's own history says where its cutter went.
            let removes = s.doc.features.iter().filter(|f| f.component == copy && matches!(f.kind, FeatureKind::Remove { .. })).count();
            assert_eq!(removes, 1, "{command}");
            // The Combine and the part's one placement are as they were.
            let used = s.doc.features.iter().find(|f| f.name == "Combine1").unwrap();
            assert!(matches!(&used.kind, FeatureKind::Combine { tools, .. } if tools.len() == 1 && tools[0].0 == "Cutter"), "{command}");
            let latch = s.doc.resolve_component("Latch").unwrap().unwrap();
            let places: Vec<f64> = s.doc.occurrences.iter().filter(|o| o.component == latch).map(|o| o.transform[3][0]).collect();
            assert_eq!(places, [0.0], "{command}");
            assert_eq!(s.doc.notes.len(), 1, "{command}: the design notes the copy");
            let mut want = vec![("Hook".to_owned(), mm3(800), 6, [20, 10, 5]), ("Panel".to_owned(), mm3(11500), 10, [0, 0, 0])];
            want.extend(copies.into_iter().map(|(name, x)| (name.to_owned(), mm3(800), 6, [x, 10, 5])));
            want.sort();
            stays(&mut s, command, &want);
        }
    }

    /// #41806: a part changed after the Combine that used up its cutter (the hook's top edge
    /// chamfered 1 mm: 800 − 1·1/2·10 = 795 mm³, 7 faces) is placed again with the change: its copy
    /// of its own is made of all of the part's features, the later ones too.
    #[test]
    fn a_part_changed_after_a_combine_used_its_body_is_placed_again_as_it_is() {
        let mm3 = |v: i64| v * 1_000_000;
        let mut s = panel_and_latch();
        run(&mut s, "solid.combine", slot(false));
        run(&mut s, "component.activate", json!({"component": "Latch"}));
        run(&mut s, "solid.chamfer", json!({"edges": [[25, 10, 13]], "distance": 1}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let placed = run(&mut s, "occurrence.copy", json!({"component": "Latch", "translate": [30, 0, 0]}));
        assert_eq!(placed["independent"][0]["copy"], "Latch (2)", "{placed}");
        let want = vec![
            ("Hook".to_owned(), mm3(795), 7, [20, 10, 5]),
            ("Hook (2)".to_owned(), mm3(795), 7, [50, 10, 5]),
            ("Panel".to_owned(), mm3(11500), 10, [0, 0, 0]),
        ];
        stays(&mut s, "changed after", &want);
    }

    /// #41806: a pattern of the part later in the timeline than the Combine copies the part as the
    /// Combine left it: the Combine counts the placements where it stands, as it does when it is
    /// made. So the panel keeps its slot (11500 mm³, 10 faces) right after the pattern, after a full
    /// rebuild and after opening, and each placement shows its 800 mm³ hook alone.
    #[test]
    fn a_pattern_of_a_part_after_a_combine_used_its_body_copies_it_as_the_combine_left_it() {
        let mm3 = |v: i64| v * 1_000_000;
        let mut s = panel_and_latch();
        run(&mut s, "solid.combine", slot(false));
        let pattern = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Latch"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
        assert!(pattern.get("failing").is_none() && pattern["occurrences"].as_array().is_some_and(|o| o.len() == 1), "{pattern}");
        let want = vec![
            ("Hook".to_owned(), mm3(800), 6, [20, 10, 5]),
            ("Hook (Latch:2)".to_owned(), mm3(800), 6, [50, 10, 5]),
            ("Panel".to_owned(), mm3(11500), 10, [0, 0, 0]),
        ];
        stays(&mut s, "pattern", &want);
    }

    /// #41806: a pattern of the part before the Combine places it there only while it is built. The
    /// Combine made while it is suppressed uses up the cutter (the panel 11500 mm³); turned on again,
    /// the pattern places the part twice there, and the Combine fails at once, as it does rebuilt.
    #[test]
    fn a_pattern_of_a_part_turned_on_before_a_combine_that_used_its_body_fails_it_at_once() {
        let mut s = panel_and_latch();
        run(&mut s, "solid.pattern.rectangular", json!({"components": ["Latch"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30, "name": "Row"}));
        run(&mut s, "timeline.suppress", json!({"features": ["Row"], "suppressed": true}));
        let made = run(&mut s, "solid.combine", slot(false));
        let combine = made["feature"].as_u64().unwrap();
        assert!(s.model.result(combine).is_some_and(|r| r.error.is_none()), "{made}");
        assert!(bodies_shown(&mut s).iter().any(|b| b.0 == "Panel" && b.1 == 11_500_000_000), "the slot is cut");
        run(&mut s, "timeline.suppress", json!({"features": ["Row"], "suppressed": false}));
        let failed = |s: &Session| s.model.result(combine).and_then(|r| r.error.clone()).unwrap_or_default();
        assert!(failed(&s).contains("placed more than once"), "at once: {:?}", failed(&s));
        let shown = bodies_shown(&mut s);
        run(&mut s, "timeline.compute_all", json!({}));
        assert!(failed(&s).contains("placed more than once"), "rebuilt: {:?}", failed(&s));
        assert_eq!(bodies_shown(&mut s), shown, "rebuilt");
    }

    /// #41806: with Keep Tools the Combine uses up nothing, and placing the part again places the
    /// part itself: the panel keeps its slot (11500 mm³) and each placement shows its hook (800 mm³)
    /// and its cutter (1000 mm³).
    #[test]
    fn a_part_placed_again_after_a_combine_that_kept_its_tools_is_the_part() {
        let mm3 = |v: i64| v * 1_000_000;
        let mut s = panel_and_latch();
        run(&mut s, "solid.combine", slot(true));
        let placed = run(&mut s, "occurrence.copy", json!({"component": "Latch", "translate": [30, 0, 0]}));
        assert!(placed.get("independent").is_none(), "{placed}");
        let want = vec![
            ("Cutter".to_owned(), mm3(1000), 6, [20, 10, -5]),
            ("Cutter (Latch:2)".to_owned(), mm3(1000), 6, [50, 10, -5]),
            ("Hook".to_owned(), mm3(800), 6, [20, 10, 5]),
            ("Hook (Latch:2)".to_owned(), mm3(800), 6, [50, 10, 5]),
            ("Panel".to_owned(), mm3(11500), 10, [0, 0, 0]),
        ];
        stays(&mut s, "keep tools", &want);
    }

    /// #41806: `latch-pattern-after-cut-0.74.0.sc`, saved by SolidCraft 0.74.0, is the panel cut by
    /// the latch's cutter, then a pattern of the latch, two placements 30 apart. 0.74.0 counted the
    /// pattern's copy where the Combine stands, so rebuilt, the Combine failed and the panel lost its
    /// slot. It opens as saved and rebuilds the same: the panel 60·40·5 − 10·10·5 = 11500 mm³, each
    /// placement's hook 800 mm³, and no cutter.
    #[test]
    fn a_pattern_after_a_cut_saved_by_0_74_0_opens_and_rebuilds_as_saved() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/latch-pattern-after-cut-0.74.0.sc");
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path}));
        let want = vec![
            ("Hook".to_owned(), 800_000_000, 6, [20, 10, 5]),
            ("Hook (Latch:2)".to_owned(), 800_000_000, 6, [50, 10, 5]),
            ("Panel".to_owned(), 11_500_000_000, 10, [0, 0, 0]),
        ];
        assert_eq!(bodies_shown(&mut s), want, "shown as saved");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.is_empty(), "{said}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        assert_eq!(bodies_shown(&mut s), want, "rebuilt");
        let rebuilt = run(&mut s, "timeline.compute_all", json!({}));
        assert_eq!(rebuilt["errors"], 0, "{rebuilt}");
        assert_eq!(bodies_shown(&mut s), want, "rebuilt again");
    }

    /// #41806: one Combine uses up a body of each of two parts, `LatchA` (x 10..20) and `LatchB`
    /// (x 30..40), and both are placed again together: by Mirror Components across x = 45 (their
    /// images at x 70..80 and 50..60), and by a pattern of both picked placements, 50 along y,
    /// made with a part placed moved active (free copies). Each copy of its own shows its part as
    /// the Combine left it, its cutter removed, whichever part is copied first. The panel keeps
    /// both slots, 80·40·5 − 2·10·10·5 = 15000 mm³ with 6 + 2·4 faces; each hook is 800 mm³.
    #[test]
    fn two_parts_a_combine_used_bodies_of_placed_again_together_each_place_a_copy_as_it_is_shown() {
        let mm3 = |v: i64| v * 1_000_000;
        for (command, at) in [("component.mirror", [[70, 10], [50, 10]]), ("solid.pattern.rectangular", [[10, 60], [30, 60]])] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 5, "body_name": "Panel"}));
            for (part, x) in [("A", 10), ("B", 30)] {
                run(&mut s, "component.create", json!({"name": format!("Latch{part}"), "activate": true}));
                let hook =
                    json!({"length": 10, "width": 10, "height": 8, "corner": [x, 10, 5], "body_name": format!("Hook{part}"), "operation": "new"});
                run(&mut s, "solid.box", hook);
                let cutter =
                    json!({"length": 10, "width": 10, "height": 10, "corner": [x, 10, -5], "body_name": format!("Cutter{part}"), "operation": "new"});
                run(&mut s, "solid.box", cutter);
                run(&mut s, "component.activate", json!({"component": 0}));
            }
            run(&mut s, "solid.combine", json!({"target": "Panel", "tools": ["CutterA", "CutterB"], "operation": "cut"}));
            let placed = if command == "component.mirror" {
                run(&mut s, command, json!({"components": ["LatchA", "LatchB"], "plane": {"origin": [45, 0, 0], "normal": [1, 0, 0]}}))
            } else {
                run(&mut s, "component.create", json!({"name": "Frame", "activate": false}));
                run(&mut s, "occurrence.move", json!({"occurrence": "Frame:1", "translate": [0, 0, 50]}));
                run(&mut s, "component.activate", json!({"component": "Frame"}));
                let first = |name: &str| s.doc.occurrences.iter().find(|o| o.name == name).unwrap().id;
                let pattern = json!({"occurrences": [[first("LatchA:1")], [first("LatchB:1")]], "dir1": [0, 1, 0], "count1": 2, "spacing1": 50});
                let placed = run(&mut s, command, pattern);
                run(&mut s, "component.activate", json!({"component": 0}));
                placed
            };
            assert_eq!(placed["independent"].as_array().map(Vec::len), Some(2), "{command}: {placed}");
            for copy in ["LatchA (2)", "LatchB (2)"] {
                let id = s.doc.resolve_component(copy).unwrap().unwrap();
                let removes = s.doc.features.iter().filter(|f| f.component == id && matches!(f.kind, FeatureKind::Remove { .. })).count();
                assert_eq!(removes, 1, "{command}: {copy} shows its part without its cutter");
            }
            let mut want = vec![
                ("HookA".to_owned(), mm3(800), 6, [10, 10, 5]),
                ("HookA (2)".to_owned(), mm3(800), 6, [at[0][0], at[0][1], 5]),
                ("HookB".to_owned(), mm3(800), 6, [30, 10, 5]),
                ("HookB (2)".to_owned(), mm3(800), 6, [at[1][0], at[1][1], 5]),
                ("Panel".to_owned(), mm3(15000), 14, [0, 0, 0]),
            ];
            want.sort();
            stays(&mut s, &format!("two parts {command}"), &want);
        }
    }

    /// #41806: a Combine that fails for another reason (the box that makes its target suppressed)
    /// used nothing up: the part placed again is the part itself, as before, each placement shows
    /// its hook (800 mm³) and cutter (1000 mm³), and the Combine says why it fails.
    #[test]
    fn a_part_placed_again_after_a_combine_that_fails_for_another_reason_is_the_part() {
        let mm3 = |v: i64| v * 1_000_000;
        let mut s = panel_and_latch();
        let combine = run(&mut s, "solid.combine", slot(false))["feature"].as_u64().unwrap();
        run(&mut s, "timeline.suppress", json!({"features": ["Box1"], "suppressed": true}));
        let placed = run(&mut s, "occurrence.copy", json!({"component": "Latch", "translate": [30, 0, 0]}));
        assert!(placed.get("independent").is_none(), "{placed}");
        let latch = s.doc.resolve_component("Latch").unwrap().unwrap();
        assert_eq!(placed["component"], latch, "{placed}");
        assert!(s.doc.resolve_component("Latch (2)").unwrap().is_none());
        let error = s.model.result(combine).and_then(|r| r.error.clone()).unwrap_or_default();
        assert!(error.contains("`Panel`"), "{error}");
        let want = vec![
            ("Cutter".to_owned(), mm3(1000), 6, [20, 10, -5]),
            ("Cutter (Latch:2)".to_owned(), mm3(1000), 6, [50, 10, -5]),
            ("Hook".to_owned(), mm3(800), 6, [20, 10, 5]),
            ("Hook (Latch:2)".to_owned(), mm3(800), 6, [50, 10, 5]),
        ];
        assert_eq!(bodies_shown(&mut s), want);
    }

    /// #41806: the copy of its own that Paste Instance places is marked as the placement it is
    /// copied from is (#25107): a hook hidden, locked and drawn 40 % see-through there is so in the
    /// copy.
    #[test]
    fn a_part_placed_again_as_a_copy_of_its_own_keeps_its_bodys_hide_lock_and_opacity() {
        let mut s = panel_and_latch();
        run(&mut s, "solid.combine", slot(false));
        run(&mut s, "browser.visibility", json!({"items": ["Hook"], "visible": false}));
        s.visibility.locked_bodies.push("Hook".to_owned());
        run(&mut s, "browser.opacity", json!({"percent": 40, "bodies": ["Hook"]}));
        let placed = run(&mut s, "occurrence.copy", json!({"component": "Latch", "translate": [30, 0, 0]}));
        assert_eq!(placed["independent"][0]["copy"], "Latch (2)", "{placed}");
        assert!(!s.body_visible("Hook (2)"), "the copy of a hidden body is hidden");
        assert!(s.visibility.locked_bodies.iter().any(|b| b == "Hook (2)"), "the copy of a locked body is locked: {:?}", s.visibility.locked_bodies);
        assert_eq!(s.visibility.opacity.body("Hook (2)"), 40, "the copy of a see-through body is as see-through");
    }

    #[cfg(unix)]
    #[test]
    fn save_as_through_directory_alias_keeps_links_after_reopening_and_moving() {
        for format in ["json", "container"] {
            let dir = std::env::temp_dir().join(format!("solidcraft-link-directory-alias-{format}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let dir = dir.canonicalize().unwrap();
            let project = dir.join("projects/example");
            std::fs::create_dir_all(project.join("out")).unwrap();
            let alias = dir.join("output");
            std::os::unix::fs::symlink(project.join("out"), &alias).unwrap();
            let source_alias = dir.join("source");
            std::os::unix::fs::symlink(&project, &source_alias).unwrap();
            let part = project.join("part.sc");
            let assembly = project.join("assembly.sc");
            save_box(&part, 30.0);
            let mut s = Session::default();
            run(&mut s, "component.insert_design", json!({"path": part}));
            run(&mut s, "file.save", json!({"path": assembly}));
            run(&mut s, "doc.open", json!({"path": assembly}));
            let saved = alias.join("assembly.sc");
            run(&mut s, "file.save_as", json!({"path": saved, "format": format}));
            let disk = solidcraft_io::read_design(&std::fs::read(&saved).unwrap()).unwrap();
            assert_eq!(disk.links.len(), 1);
            let link = &disk.links.values().next().unwrap().path;
            assert_eq!(link, "../part.sc");
            assert!(saved.parent().unwrap().join(link).is_file());
            for reopened in [saved, project.join("out/assembly.sc")] {
                run(&mut s, "doc.open", json!({"path": reopened}));
                assert_eq!(run(&mut s, "component.links", json!({}))["links"][0]["found"], true);
                let mut reused = s.scratch();
                run(&mut reused, "component.insert_design", json!({"path": source_alias.join("part.sc"), "reuse": true}));
                assert_eq!(reused.doc.links.len(), 1);
            }
            let moved = dir.join("moved");
            std::fs::rename(&project, &moved).unwrap();
            save_box(&moved.join("part.sc"), 40.0);
            run(&mut s, "doc.open", json!({"path": moved.join("out/assembly.sc")}));
            assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"], json!(["part"]));
            assert!((volume(&mut s) - 8000.0).abs() < 1e-6);
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// #6860: Save As changes the file's folder, not the targets kept in the edit history.
    #[test]
    fn save_as_keeps_link_targets_through_undo_redo_and_checkpoints() {
        for on_copy in [false, true] {
            let dir = std::env::temp_dir().join(format!("solidcraft-link-save-as-{}-{on_copy}", std::process::id()));
            std::fs::create_dir_all(dir.join("parts")).unwrap();
            std::fs::create_dir_all(dir.join("asm/sub/deeper")).unwrap();
            let part = dir.join("parts/plate.solidcraft");
            let case = dir.join("asm/case.solidcraft");
            save_box(&part, 30.0);
            let mut s = Session::default();
            run(&mut s, "component.insert_design", json!({"path": part}));
            run(&mut s, "file.save", json!({"path": case}));
            // Opening starts from the relative paths actually written to disk.
            run(&mut s, "doc.open", json!({"path": case}));
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0]}));
            let checkpoint = s.checkpoint();
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [80, 0, 0]}));
            run(&mut s, "edit.undo", json!({}));
            let before = s.doc.clone();
            let undo_before = s.undo.last().unwrap().doc.clone();
            let missing = dir.join("missing/case.solidcraft");
            assert!(s.execute("file.save_as", &json!({"path": missing})).is_err());
            assert_eq!(s.path.as_deref(), case.to_str());
            for folder in ["asm/sub", "asm/sub/deeper"] {
                let path = dir.join(folder).join("case.solidcraft");
                if on_copy {
                    let mut copy = s.scratch();
                    run(&mut copy, "file.save_as", json!({"path": path}));
                    s.adopt_save(&copy);
                } else {
                    run(&mut s, "file.save_as", json!({"path": path}));
                }
                assert!(!s.is_dirty());
                for command in ["edit.redo", "edit.undo", "edit.undo", "edit.redo"] {
                    run(&mut s, command, json!({}));
                    let links = run(&mut s, "component.links", json!({}));
                    assert_eq!(links["links"][0]["found"], true, "{on_copy}, {folder}, {command}: {links}");
                    assert!(same_file(Path::new(links["links"][0]["file"].as_str().unwrap()), &part));
                }
            }
            assert!(std::sync::Arc::ptr_eq(&s.doc, &before), "saving does not rewrite the live document");
            assert!(std::sync::Arc::ptr_eq(&s.undo.last().unwrap().doc, &undo_before), "saving does not copy the edit history");
            s.restore_checkpoint(checkpoint).unwrap();
            assert_eq!(run(&mut s, "component.links", json!({}))["links"][0]["found"], true);
            let path = s.path.clone().unwrap();
            for format in ["json", "container"] {
                run(&mut s, "file.save", json!({"format": format}));
                let disk = solidcraft_io::read_design(&std::fs::read(&path).unwrap()).unwrap();
                assert_eq!(disk.links.values().next().unwrap().path, "../../../parts/plate.solidcraft");
                run(&mut s, "doc.open", json!({"path": path}));
                assert!(!s.is_dirty());
                assert_eq!(run(&mut s, "component.links", json!({}))["links"][0]["found"], true);
            }
            save_box(&part, 45.0);
            assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"], json!(["plate"]));
            assert!((volume(&mut s) - 9125.0).abs() < 1e-6);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn recovered_relative_links_keep_their_targets_after_save_as() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-recovery-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("parts")).unwrap();
        std::fs::create_dir_all(dir.join("asm/sub")).unwrap();
        let part = dir.join("parts/plate.solidcraft");
        save_box(&part, 30.0);
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": part}));
        run(&mut s, "file.save", json!({"path": dir.join("asm/case.solidcraft")}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0]}));
        let recovery = dir.join("recovery");
        let mut autosaver = crate::recovery::Autosaver::new(&recovery, std::time::Duration::ZERO).unwrap();
        assert!(autosaver.save(&s).unwrap());
        drop(autosaver);
        let entry = crate::recovery::orphans(&recovery).pop().unwrap();
        // Older autosaves hold paths relative to the design, not the recovery folder.
        std::fs::write(recovery.join(format!("{}.solidcraft", entry.id)), solidcraft_io::write_design(&s.design()).unwrap()).unwrap();
        let mut recovered = Session::default();
        run(&mut recovered, "doc.recover", json!({"dir": recovery, "id": entry.id}));
        assert_eq!(run(&mut recovered, "component.links", json!({}))["links"][0]["found"], true);
        run(&mut recovered, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [80, 0, 0]}));
        run(&mut recovered, "file.save_as", json!({"path": dir.join("asm/sub/case.solidcraft")}));
        run(&mut recovered, "edit.undo", json!({}));
        assert_eq!(run(&mut recovered, "component.links", json!({}))["links"][0]["found"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn save_design_with_damaged_spline(part: &Path) {
        use solidcraft_sketch::{CurveKind, Sketch};
        let mut source = Session::default();
        run(&mut source, "solid.box", json!({"length": 10, "width": 20, "height": 30}));
        source.doc_mut().name = "Repaired part".into();
        let mut sketch = Sketch::new();
        for n in 1..=15 {
            sketch.add_point(cad_values::Vec2::new(n as f64, (n * n) as f64), None).unwrap();
        }
        sketch
            .add_curve(
                CurveKind::Spline {
                    pts: vec![9, 8, 3, 4, 5, 6],
                    handles: vec![10, 11, 15, 12, 13, 14],
                    degree: 3,
                    control: false,
                    periodic: false,
                    nurbs: None,
                },
                Some("s1"),
            )
            .unwrap();
        for (n, a, b) in [(1, 9, 10), (2, 8, 11), (3, 3, 15), (4, 4, 12), (5, 5, 13), (6, 14, 6)] {
            let line = sketch.add_line_pts(a, b, Some(&format!("h{n}"))).unwrap();
            sketch.curves[line].construction = true;
            sketch.curves[line].spline_handle_of = Some("s1".into());
        }
        source
            .doc_mut()
            .add_feature(FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Origin { name: "XY".into() }, sketch }, Some("Sketch3"))
            .unwrap();
        let mut data = serde_json::to_value(&source.doc).unwrap();
        let feature = data["features"].as_array_mut().unwrap().last_mut().unwrap();
        feature["sketch"]["curves"].as_array_mut().unwrap().retain(|c| c["id"] != "h3");
        std::fs::write(part, data.to_string()).unwrap();
    }

    #[test]
    fn linked_spline_repairs_are_reported_on_insert_and_unchanged_opens() {
        let dir = std::env::temp_dir().join(format!("solidcraft-linked-spline-repair-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("part.sc");
        let parent = dir.join("parent.sc");
        save_design_with_damaged_spline(&part);
        let expected = "Repaired part: Sketch3: spline s1 was missing 1 tangent line; it was restored";
        let assert_note = |reply: &Value| {
            assert!(reply["warnings"].as_array().unwrap().iter().any(|note| note.as_str() == Some(expected)), "{reply}");
        };
        let mut assembly = Session::default();
        assert_note(&run(&mut assembly, "component.insert_design", json!({"path": part})));
        run(&mut assembly, "file.save", json!({"path": parent, "linked_bodies": false}));
        for _ in 0..2 {
            let mut reopened = Session::default();
            let reply = run(&mut reopened, "doc.open", json!({"path": parent}));
            assert_note(&reply);
            assert_eq!(reply["warnings"], json!([expected]), "{reply}");
            assert_eq!(run(&mut reopened, "component.links", json!({}))["links"][0]["changed"], false);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn nested_linked_spline_repairs_are_reported_on_insert_and_unchanged_opens() {
        let dir = std::env::temp_dir().join(format!("solidcraft-nested-linked-spline-repair-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let damaged = dir.join("damaged.sc");
        let middle = dir.join("B.sc"); // file and document both named B: main names a linked design by either
        let parent = dir.join("parent.sc");
        save_design_with_damaged_spline(&damaged);
        let mut b = Session::default();
        b.doc_mut().name = "B".into();
        run(&mut b, "component.insert_design", json!({"path": damaged}));
        run(&mut b, "file.save", json!({"path": middle, "linked_bodies": false}));
        let expected = "B: Repaired part: Sketch3: spline s1 was missing 1 tangent line; it was restored";
        let mut assembly = Session::default();
        let inserted = run(&mut assembly, "component.insert_design", json!({"path": middle}));
        assert_eq!(inserted["warnings"], json!([expected]), "{inserted}");
        run(&mut assembly, "file.save", json!({"path": parent, "linked_bodies": false}));
        for _ in 0..2 {
            let mut reopened = Session::default();
            let reply = run(&mut reopened, "doc.open", json!({"path": parent}));
            assert_eq!(reply["warnings"], json!([expected]), "{reply}");
            assert_eq!(run(&mut reopened, "component.links", json!({}))["links"][0]["changed"], false);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_saved_assembly_reopens_with_its_link_updates_it_and_breaks_it() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-reopen-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("parts")).unwrap();
        std::fs::create_dir_all(dir.join("asm")).unwrap();
        let part = dir.join("parts").join("plate.solidcraft");
        let case = dir.join("asm").join("case.solidcraft");
        save_box(&part, 30.0);
        // Given an assembly holding the part, saved in a folder beside the part's.
        let mut a = Session::default();
        let inserted = run(&mut a, "component.insert_design", json!({"path": part}));
        assert_eq!(inserted["name"], "plate");
        run(&mut a, "file.save", json!({"path": case}));
        assert!((volume(&mut a) - 6000.0).abs() < 1e-6);
        // When it is opened again, the link is kept relative to it and finds the part.
        let mut b = Session::default();
        run(&mut b, "doc.open", json!({"path": case}));
        let links = run(&mut b, "component.links", json!({}));
        assert_eq!(links["links"][0]["path"], "../parts/plate.solidcraft", "{links}");
        assert_eq!(links["links"][0]["found"], true, "{links}");
        assert!((volume(&mut b) - 6000.0).abs() < 1e-6);
        // An unchanged part leaves the assembly as it is; an edited one comes in on update.
        assert_eq!(run(&mut b, "component.update_links", json!({}))["unchanged"], json!(["plate"]));
        save_box(&part, 45.0);
        assert_eq!(run(&mut b, "component.update_links", json!({}))["updated"], json!(["plate"]));
        assert!((volume(&mut b) - 9000.0).abs() < 1e-6, "{}", volume(&mut b));
        // A part file that has gone is reported, and the assembly keeps the bodies it had.
        std::fs::remove_file(&part).unwrap();
        let err = b.execute("component.update_links", &json!({})).unwrap_err().to_string();
        assert!(err.contains("plate"), "{err}");
        let links = run(&mut b, "component.links", json!({}));
        assert_eq!((&links["links"][0]["found"], &links["links"][0]["state"]), (&json!(false), &json!("missing")), "{links}");
        assert!((volume(&mut b) - 9000.0).abs() < 1e-6);
        // Break Link keeps the bodies and forgets the file.
        run(&mut b, "component.break_link", json!({"component": "plate"}));
        assert_eq!(run(&mut b, "component.links", json!({}))["links"], json!([]));
        assert!((volume(&mut b) - 9000.0).abs() < 1e-6);
        assert!(b.execute("component.update_links", &json!({"component": "plate"})).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_links_reads_again_only_the_designs_that_changed() {
        // The evaluation counts below rest on this test's READS cache entries, which other tests clear (#37675).
        let _reads_guard = READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("solidcraft-link-reads-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (plate, block) = (dir.join("plate.solidcraft"), dir.join("block.solidcraft"));
        save_box(&plate, 30.0);
        save_box(&block, 10.0);
        let mut a = Session::default();
        run(&mut a, "component.insert_design", json!({"path": plate}));
        run(&mut a, "component.insert_design", json!({"path": block, "translate": [50, 0, 0]}));
        let evaluated = || EVALUATED.with(std::cell::Cell::get);
        // Unchanged files are not evaluated again.
        let before = evaluated();
        let r = run(&mut a, "component.update_links", json!({}));
        assert_eq!((r["updated"].clone(), r["unchanged"].clone()), (json!([]), json!(["plate", "block"])), "{r}");
        assert_eq!(evaluated(), before);
        // An edited file is, and only that one.
        save_box(&plate, 45.0);
        let r = run(&mut a, "component.update_links", json!({}));
        assert_eq!((r["updated"].clone(), r["unchanged"].clone()), (json!(["plate"]), json!(["block"])), "{r}");
        assert_eq!(evaluated(), before + 1);
        assert!((volume(&mut a) - 11000.0).abs() < 1e-6, "{}", volume(&mut a));
        // Undone, the link holds the old bodies again: the same file brings the new ones back.
        run(&mut a, "edit.undo", json!({}));
        assert!((volume(&mut a) - 8000.0).abs() < 1e-6, "{}", volume(&mut a));
        assert_eq!(run(&mut a, "component.update_links", json!({}))["updated"], json!(["plate"]));
        assert!((volume(&mut a) - 11000.0).abs() < 1e-6, "{}", volume(&mut a));
        // A file saved again without its model is evaluated, and gives the same bodies.
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": block}));
        run(&mut part, "file.save", json!({"cache": false}));
        let before = evaluated();
        assert_eq!(run(&mut a, "component.update_links", json!({}))["unchanged"], json!(["plate", "block"]));
        assert_eq!(evaluated(), before + 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A sibling link whose design did not change is not read or evaluated again when another link
    /// is updated (one refresh serves the update), while a feature of the assembly that works on the
    /// updated link's bodies is evaluated again for them (#23896).
    #[test]
    fn update_links_evaluates_only_the_changed_link_and_what_depends_on_it() {
        // The siblings stay "unchanged", with no evaluation, only while their READS entries are there (#29786).
        let _reads_guard = READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("solidcraft-link-dependents-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (plate, block, third) = (dir.join("plate.solidcraft"), dir.join("block.solidcraft"), dir.join("third.solidcraft"));
        save_box(&plate, 30.0);
        save_box(&block, 10.0);
        save_box(&third, 20.0);
        let mut a = Session::default();
        run(&mut a, "component.insert_design", json!({"path": plate}));
        run(&mut a, "component.insert_design", json!({"path": block, "translate": [50, 0, 0]}));
        run(&mut a, "component.insert_design", json!({"path": third, "translate": [100, 0, 0]}));
        // A cut of the assembly through the plate: it depends on the plate link's bodies.
        run(
            &mut a,
            "solid.cylinder",
            json!({"base": [5, 10, -1], "diameter": 4, "height": 100, "operation": "cut", "targets": ["Plate"], "name": "Bore"}),
        );
        let bore = |height: f64| std::f64::consts::PI * 4.0 * height;
        let total = |plate_height: f64| plate_height * 200.0 + 2000.0 + 4000.0 - bore(plate_height);
        assert!((volume(&mut a) - total(30.0)).abs() < 0.5, "{}", volume(&mut a));
        // Only the plate changes: it is the one design evaluated, with one refresh for the update.
        save_box(&plate, 45.0);
        EVALUATED.with(|n| n.replace(0));
        UPDATE_LINKS_REFRESHES.with(|n| n.replace(0));
        let r = run(&mut a, "component.update_links", json!({}));
        assert_eq!((r["updated"].clone(), r["unchanged"].clone()), (json!(["plate"]), json!(["block", "third"])), "{r}");
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 1, "only the plate design is evaluated");
        assert_eq!(UPDATE_LINKS_REFRESHES.with(std::cell::Cell::get), 1, "the update itself refreshes once");
        // The bore was evaluated again on the new plate, and the siblings are as they were.
        assert!((volume(&mut a) - total(45.0)).abs() < 0.5, "{}", volume(&mut a));
        // Nothing changed since: nothing is evaluated or refreshed.
        EVALUATED.with(|n| n.replace(0));
        UPDATE_LINKS_REFRESHES.with(|n| n.replace(0));
        let r = run(&mut a, "component.update_links", json!({}));
        assert_eq!(r["updated"], json!([]), "{r}");
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 0);
        assert_eq!(UPDATE_LINKS_REFRESHES.with(std::cell::Cell::get), 0);
        assert!((volume(&mut a) - total(45.0)).abs() < 0.5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #9739: a link keeps what it read of its file, so an assembly opened again says which
    /// linked designs changed while it was closed; Update Links takes the change and the record.
    #[test]
    fn a_link_says_its_file_changed_while_the_design_was_closed() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-changed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (part, assembly) = (dir.join("p.sc"), dir.join("a.sc"));
        save_box(&part, 10.0);
        let mut a = Session::default();
        run(&mut a, "component.insert_design", json!({"path": part}));
        run(&mut a, "file.save", json!({"path": assembly}));
        let changed = |s: &mut Session| run(s, "component.links", json!({}))["links"][0]["changed"].clone();
        assert_eq!(changed(&mut a), json!(false));
        // The part is edited while the assembly is closed.
        save_box(&part, 30.0);
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": assembly}));
        assert_eq!(changed(&mut opened), json!(true));
        assert!((volume(&mut opened) - 2000.0).abs() < 1e-6, "{}", volume(&mut opened));
        assert_eq!(run(&mut opened, "component.update_links", json!({}))["updated"], json!(["p"]));
        assert_eq!(changed(&mut opened), json!(false));
        assert!((volume(&mut opened) - 6000.0).abs() < 1e-6, "{}", volume(&mut opened));
        // Saved, it opens up to date.
        run(&mut opened, "file.save", json!({}));
        let mut again = Session::default();
        run(&mut again, "doc.open", json!({"path": assembly}));
        assert_eq!(changed(&mut again), json!(false));
        // A link made before the record says nothing; Update Links gives it one.
        again.doc_mut().links.values_mut().for_each(|l| l.file_sha256 = None);
        assert_eq!(changed(&mut again), Value::Null);
        assert_eq!(run(&mut again, "component.update_links", json!({}))["unchanged"], json!(["p"]));
        assert_eq!(changed(&mut again), json!(false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #9743: a list of links is read in one step that goes on past a design it can't read.
    #[test]
    fn update_links_given_a_list_reads_them_in_one_step_past_a_design_it_cannot_read() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (plate, block) = (dir.join("plate.solidcraft"), dir.join("block.solidcraft"));
        save_box(&plate, 30.0);
        save_box(&block, 10.0);
        let mut a = Session::default();
        let first = run(&mut a, "component.insert_design", json!({"path": plate}))["component"].clone();
        let second = run(&mut a, "component.insert_design", json!({"path": plate, "translate": [50, 0, 0]}))["component"].clone();
        let third = run(&mut a, "component.insert_design", json!({"path": block, "translate": [100, 0, 0]}))["component"].clone();
        assert!((volume(&mut a) - 14000.0).abs() < 1e-6, "{}", volume(&mut a));
        // Two links to the same changed file come in together, and one Undo takes both back.
        save_box(&plate, 45.0);
        let r = run(&mut a, "component.update_links", json!({"components": [first, second]}));
        assert_eq!((r["updated"].as_array().map(Vec::len), r["failed"].clone()), (Some(2), json!([])), "{r}");
        assert!((volume(&mut a) - 20000.0).abs() < 1e-6, "{}", volume(&mut a));
        run(&mut a, "edit.undo", json!({}));
        assert!((volume(&mut a) - 14000.0).abs() < 1e-6, "{}", volume(&mut a));
        // A design it can't read keeps its bodies and is named; the others still come in.
        std::fs::write(&block, b"not a design").unwrap();
        let r = run(&mut a, "component.update_links", json!({"components": [first, third]}));
        assert_eq!(r["updated"].as_array().map(Vec::len), Some(1), "{r}");
        assert_eq!((r["failed"][0]["component"].clone(), r["failed"][0]["name"].clone()), (third.clone(), json!("block")), "{r}");
        assert!(r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.starts_with("block")))), "{r}");
        assert!((volume(&mut a) - 17000.0).abs() < 1e-6, "{}", volume(&mut a));
        // Not taken in, it still says its file changed (#9739).
        let links = run(&mut a, "component.links", json!({}));
        let block_link = links["links"].as_array().and_then(|l| l.iter().find(|l| l["component"] == third)).cloned();
        assert_eq!(block_link.map(|l| l["changed"].clone()), Some(json!(true)), "{links}");
        // None it can read: an error, and nothing to undo.
        let err = a.execute("component.update_links", &json!({"components": [third]})).unwrap_err().to_string();
        assert!(err.contains("block") && err.contains("not a SolidCraft design") && !err.contains("HDR"), "{err}");
        // Malformed lists are refused.
        for bad in
            [json!({"components": []}), json!({"components": 3}), json!({"components": [first], "component": first}), json!({"components": ["nope"]})]
        {
            assert!(a.execute("component.update_links", &bad).is_err(), "{bad}");
        }
        // With none of several readable, the error names each (#37785).
        std::fs::write(&plate, b"not a design").unwrap();
        let err = a.execute("component.update_links", &json!({"components": [first, third]})).unwrap_err().to_string();
        assert!(err.contains("plate: ") && err.contains("; block: "), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn inserting_a_missing_file_or_bad_parameters_changes_nothing() {
        let mut s = Session::default();
        let missing = std::env::temp_dir().join(format!("solidcraft-no-such-part-{}.solidcraft", std::process::id()));
        assert!(s.execute("component.insert_design", &json!({"path": missing})).is_err());
        assert!(s.execute("component.insert_design", &json!({})).is_err());
        assert!(s.execute("component.insert_design", &json!({"path": "x.solidcraft", "translate": [1, "a", 2]})).is_err());
        assert!(s.doc.components.is_empty() && s.doc.links.is_empty() && s.doc.features.is_empty());
    }

    /// #3330's part: a plate 60 × 40 × 5 with a Ø 6 hole at x = `hx` (10 mm), saved at `path`. The
    /// session stays open to edit the part as a user would.
    fn plate(path: &Path) -> Session {
        let mut part = Session::default();
        run(&mut part, "parameters.add", json!({"name": "hx", "expression": "10 mm"}));
        run(&mut part, "solid.box", json!({"length": 60, "width": 40, "height": 5, "corner": [-30, -20, 0], "body_name": "Plate"}));
        run(&mut part, "solid.cylinder", json!({"diameter": 6, "height": 7, "base": ["hx", 0, -1], "operation": "cut", "name": "Hole"}));
        run(&mut part, "file.save", json!({"path": path}));
        part
    }

    /// Another Ø 6 hole through the plate at `x`.
    fn hole(part: &mut Session, x: f64, name: &str) {
        run(part, "solid.cylinder", json!({"diameter": 6, "height": 7, "base": [x, 0, -1], "operation": "cut", "name": name}));
    }

    /// #3330's assembly: the plate linked in and grounded, and a pin rigidly jointed to the top edge
    /// of its hole. `older`: the link keeps no face names, as one made before them.
    fn pinned(path: &Path, older: bool) -> Session {
        let mut s = Session::default();
        let feature = run(&mut s, "component.insert_design", json!({"path": path, "name": "Plate"}))["feature"].as_u64().unwrap();
        if older {
            s.doc_mut().feature_mut(feature).unwrap().link_faces = Default::default();
            s.refresh();
        }
        run(&mut s, "occurrence.ground", json!({"occurrence": "Plate:1", "grounded": true}));
        run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 20, "base": [0, 50, 0], "operation": "new", "body_name": "PinBody"}));
        run(&mut s, "component.create", json!({"name": "Pin", "parent": "root", "activate": false}));
        run(&mut s, "component.move_bodies", json!({"bodies": ["PinBody"], "component": "Pin"}));
        let joint = json!({"type": "rigid", "name": "PinInHole", "flip": true,
            "a": {"occurrence": "Plate:1", "circle": [13, 0, 5]}, "b": {"occurrence": "Pin:1", "circle": [3, 50, 0]}});
        run(&mut s, "joint.create", joint);
        s
    }

    /// Asserts the pin's joint sits on the plate's top at x (world) and solves without errors.
    fn assert_joint_at(s: &mut Session, x: f64, case: &str) {
        let list = run(s, "joint.list", json!({}));
        assert_eq!(list["errors"], json!([]), "{case}: {list}");
        let o = &list["joints"][0]["frame_a"]["origin"];
        let at = [0, 1, 2].map(|i| o[i].as_f64().unwrap_or(f64::NAN));
        assert!((at[0] - x).abs() < 1e-6 && at[1].abs() < 1e-6 && (at[2] - 5.0).abs() < 1e-6, "{case}: the joint is at {at:?}, not x = {x}");
    }

    /// #3330: a joint on a linked part's hole stays on that hole when Update Links brings in an
    /// edit of the part, as it does inside one design, also when the edit adds a hole of the same
    /// size that takes the first one's place in the file.
    #[test]
    fn joints_on_a_linked_part_follow_its_faces_through_update_links() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plate.solidcraft");
        let hx = |part: &mut Session, x: &str| {
            run(part, "parameters.change", json!({"name": "hx", "expression": x}));
        };
        let edits: [(&str, &dyn Fn(&mut Session), f64); 3] = [
            ("the hole moved to x = 20", &|p: &mut Session| hx(p, "20 mm"), 20.0),
            (
                "a hole at x = -10 added before it in the timeline, and the hole moved to x = 20",
                &|p: &mut Session| {
                    run(p, "timeline.rollback", json!({"position": 1}));
                    hole(p, -10.0, "Hole0");
                    run(p, "timeline.rollback", json!({}));
                    hx(p, "20 mm");
                },
                20.0,
            ),
            (
                "the hole moved to x = 5, and a hole added at x = 15",
                &|p: &mut Session| {
                    hx(p, "5 mm");
                    hole(p, 15.0, "Hole2");
                },
                5.0,
            ),
        ];
        for (case, edit, x) in edits {
            let mut part = plate(&path);
            let mut s = pinned(&path, false);
            assert_joint_at(&mut s, 10.0, case);
            edit(&mut part);
            run(&mut part, "file.save", json!({}));
            let update = run(&mut s, "component.update_links", json!({}));
            assert_eq!(update["updated"], json!(["Plate"]), "{case}: {update}");
            assert_eq!(update["warnings"], json!([]), "{case}: {update}");
            assert_joint_at(&mut s, x, case);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #22047: an unmoved planar face on a linked part (qualified by its neighbouring faces,
    /// `F<id>:link:<digest>#[…]`) keeps resolving its planar mate joint and leaves the mated
    /// occurrence in place with zero drift when an adjacent corner cut shortens and drops off its
    /// boundary.
    #[test]
    fn mate_joint_on_a_linked_planar_face_survives_adjacent_cut_shortening() {
        use solidcraft_doc::joints::{Snap, occurrence_world};

        let dir = std::env::temp_dir().join(format!("solidcraft-link-neighbour-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("side_plate.solidcraft");

        // Linked part: a block whose +x face (x = 100) is split by a lower slot into two pieces so
        // the upper mating piece carries a neighbour qualifier including its two pin holes and an
        // adjacent top corner cut.
        let mut part = Session::default();
        run(&mut part, "parameters.add", json!({"name": "cut_len", "expression": "52 mm"}));
        run(&mut part, "solid.box", json!({"length": 100, "width": 40, "height": 60, "corner": [0, 0, 0], "body_name": "SidePlate"}));
        run(&mut part, "solid.hole", json!({"position": [100, 12, 35], "direction": [-1, 0, 0], "diameter": 6, "depth": 20, "name": "PinHoleA"}));
        run(&mut part, "solid.hole", json!({"position": [100, 28, 35], "direction": [-1, 0, 0], "diameter": 6, "depth": 20, "name": "PinHoleB"}));
        run(
            &mut part,
            "solid.box",
            json!({"length": "cut_len", "width": 44, "height": 14, "corner": [50, -2, 50], "operation": "cut", "name": "TopCut"}),
        );
        run(
            &mut part,
            "solid.box",
            json!({"length": 20, "width": 44, "height": 10, "corner": [85, -2, 10], "operation": "cut", "name": "LowerSlot"}),
        );
        run(&mut part, "file.save", json!({"path": path}));

        // Assembly: link and ground SidePlate, build a Bracket with matching pin holes, and constrain
        // it with a planar mate on the +x face plus two cylindrical pin joints.
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": path, "name": "SidePlate"}));
        run(&mut s, "occurrence.ground", json!({"occurrence": "SidePlate:1", "grounded": true}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 10, "width": 40, "height": 30, "corner": [100, 0, 20], "operation": "new", "body_name": "BracketBody"}),
        );
        run(&mut s, "solid.hole", json!({"position": [100, 12, 35], "direction": [1, 0, 0], "diameter": 6, "depth": 10, "name": "BracketHoleA"}));
        run(&mut s, "solid.hole", json!({"position": [100, 28, 35], "direction": [1, 0, 0], "diameter": 6, "depth": 10, "name": "BracketHoleB"}));
        run(&mut s, "component.create", json!({"name": "Bracket", "parent": "root", "activate": false}));
        run(&mut s, "component.move_bodies", json!({"bodies": ["BracketBody"], "component": "Bracket"}));

        run(
            &mut s,
            "joint.create",
            json!({
                "type": "planar",
                "name": "SideMate",
                "a": {"occurrence": "SidePlate:1", "face": [100, 20, 35]},
                "b": {"occurrence": "Bracket:1", "face": [100, 20, 35]},
            }),
        );
        run(
            &mut s,
            "joint.create",
            json!({
                "type": "cylindrical",
                "name": "PinA",
                "a": {"occurrence": "SidePlate:1", "circle": [100, 15, 35]},
                "b": {"occurrence": "Bracket:1", "circle": [100, 15, 35]},
            }),
        );
        run(
            &mut s,
            "joint.create",
            json!({
                "type": "cylindrical",
                "name": "PinB",
                "a": {"occurrence": "SidePlate:1", "circle": [100, 31, 35]},
                "b": {"occurrence": "Bracket:1", "circle": [100, 31, 35]},
            }),
        );

        let mate_face = match &s.doc.assembly.joints.iter().find(|j| j.name == "SideMate").unwrap().a.snap {
            Snap::FaceCenter { face: Some(name), .. } => name.clone(),
            other => panic!("expected named face on SideMate, got {other:?}"),
        };
        assert!(mate_face.contains(":link:") && mate_face.contains("#["), "expected linked neighbour-qualified face name, got {mate_face}");

        let list_before = run(&mut s, "joint.list", json!({}));
        assert_eq!(list_before["errors"], json!([]), "before update: {list_before}");
        assert_eq!(list_before["conflicts"], json!([]), "before update: {list_before}");
        let bracket_occ = s.doc.occurrences.iter().find(|o| o.name == "Bracket:1").unwrap().id;
        let world_before = occurrence_world(&s.doc, bracket_occ);

        // Shorten TopCut in the linked part so it stops at x = 80 and no longer borders x = 100.
        run(&mut part, "parameters.change", json!({"name": "cut_len", "expression": "30 mm"}));
        run(&mut part, "file.save", json!({}));

        let update = run(&mut s, "component.update_links", json!({}));
        assert_eq!(update["updated"], json!(["SidePlate"]), "{update}");
        assert_eq!(update["warnings"], json!([]), "{update}");

        let list_after = run(&mut s, "joint.list", json!({}));
        assert_eq!(list_after["errors"], json!([]), "after update: {list_after}");
        assert_eq!(list_after["conflicts"], json!([]), "after update: {list_after}");
        let mate_after = list_after["joints"].as_array().unwrap().iter().find(|j| j["name"] == "SideMate").unwrap();
        assert!(!mate_after["frame_a"].is_null(), "SideMate lost frame_a: {mate_after}");
        let frame_a_x = mate_after["frame_a"]["origin"][0].as_f64().unwrap();
        assert!((frame_a_x - 100.0).abs() < 1e-6, "SideMate frame_a moved off x = 100: {mate_after}");

        let world_after = occurrence_world(&s.doc, bracket_occ);
        for (a, b) in world_before.iter().flatten().zip(world_after.iter().flatten()) {
            assert!((a - b).abs() < 1e-6, "Bracket drifted after update_links: before={world_before:?}, after={world_after:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #32313: a slot cut across a linked plate's top splits the face a planar joint stands on into
    /// two pieces that keep its name; after Update Links the joint stays on that face's plane
    /// instead of failing with "the face … no longer exists", and the block on it stays put.
    #[test]
    fn a_joint_on_a_linked_face_that_a_cut_splits_stays_on_its_plane() {
        use solidcraft_doc::joints::occurrence_world;

        let dir = std::env::temp_dir().join(format!("solidcraft-link-split-joint-face-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (plate_path, block_path) = (dir.join("plate.sc"), dir.join("block.sc"));
        let mut plate = Session::default();
        run(&mut plate, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut plate, "file.save", json!({"path": plate_path}));
        let mut block = Session::default();
        run(&mut block, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
        run(&mut block, "file.save", json!({"path": block_path}));

        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": plate_path, "name": "Plate"}));
        run(&mut s, "component.insert_design", json!({"path": block_path, "name": "Block"}));
        run(
            &mut s,
            "joint.create",
            json!({
                "type": "planar",
                "name": "OnTop",
                "a": {"occurrence": "Plate:1", "face": [50, 50, 10]},
                "b": {"occurrence": "Block:1", "face": [10, 10, 0]},
                "flip": true,
            }),
        );
        // A second block on the near half of the top, which the slot leaves whole.
        run(&mut s, "component.insert_design", json!({"path": block_path, "name": "Block"}));
        run(
            &mut s,
            "joint.create",
            json!({
                "type": "planar",
                "name": "OnNearHalf",
                "a": {"occurrence": "Plate:1", "face": [50, 20, 10]},
                "b": {"occurrence": "Block:2", "face": [10, 10, 0]},
                "flip": true,
            }),
        );
        let before = run(&mut s, "joint.list", json!({}));
        assert_eq!(before["errors"], json!([]), "before the cut: {before}");
        let block_occ = s.doc.occurrences.iter().find(|o| o.name == "Block:1").unwrap().id;
        let world_before = occurrence_world(&s.doc, block_occ);

        // The slot runs across the whole top (y 45..55), under the joint's origin: two pieces.
        run(&mut plate, "solid.box", json!({"length": 100, "width": 10, "height": 5, "corner": [0, 45, 5], "operation": "cut", "name": "Slot"}));
        run(&mut plate, "file.save", json!({}));
        let update = run(&mut s, "component.update_links", json!({}));
        assert_eq!(update["updated"], json!(["Plate"]), "the cut plate was not read in: {update}");

        let after = run(&mut s, "joint.list", json!({}));
        assert_eq!(after["errors"], json!([]), "after the cut: {after}");
        let joint = after["joints"].as_array().unwrap().iter().find(|j| j["name"] == "OnTop").unwrap();
        let z = joint["frame_a"]["origin"][2].as_f64().unwrap();
        assert!((z - 10.0).abs() < 1e-6, "OnTop left the plate's top plane: {joint}");
        let world_after = occurrence_world(&s.doc, block_occ);
        for (a, b) in world_before.iter().flatten().zip(world_after.iter().flatten()) {
            assert!((a - b).abs() < 1e-6, "Block moved: before={world_before:?}, after={world_after:?}");
        }

        // A later change raises the far piece 5 mm: the joint on the near piece stays on the near
        // piece's plane, its centre not pulled up between the two pieces' heights.
        run(&mut plate, "solid.offset_face", json!({"faces": [[50, 80, 10]], "distance": 5, "name": "Raise"}));
        run(&mut plate, "file.save", json!({}));
        let update = run(&mut s, "component.update_links", json!({}));
        assert_eq!(update["updated"], json!(["Plate"]), "the raised plate was not read in: {update}");
        let raised = run(&mut s, "joint.list", json!({}));
        let joint = raised["joints"].as_array().unwrap().iter().find(|j| j["name"] == "OnNearHalf").unwrap();
        let z = joint["frame_a"]["origin"][2].as_f64().unwrap();
        assert!((z - 10.0).abs() < 1e-6, "OnNearHalf left its piece's plane: {joint}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A feature of a linked part deleted and made again as it was gives the same bodies with other
    /// face names: after Update Links the joints on its faces are on the same faces, as they are
    /// when something else in the part changed too (#40904).
    #[test]
    fn joints_stay_on_a_linked_feature_made_again_as_it_was() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-remade-joint-face-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("base.sc");
        let boss = |s: &mut Session| {
            run(s, "solid.cylinder", json!({"radius": 8, "height": 20, "base": [30, 20, 10], "operation": "join", "name": "Boss"}));
        };
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
        boss(&mut part);
        run(&mut part, "file.save", json!({"path": path}));

        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": path, "name": "Base"}));
        for (name, kind, face, x) in [("OnWall", "cylindrical", [38, 20, 20], 200), ("OnTop", "rigid", [30, 20, 30], 300)] {
            run(&mut s, "component.create", json!({"name": name, "parent": "root", "grounded": false}));
            run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 30, "base": [x, 0, 0], "operation": "new", "body_name": name}));
            let on = if kind == "rigid" { json!([x, 0, 0]) } else { json!([x + 8, 0, 15]) };
            let sides = json!({"type": kind, "name": name, "a": {"occurrence": "Base:1", "face": face}, "b": {"occurrence": format!("{name}:1"), "face": on}});
            run(&mut s, "joint.create", sides);
        }
        let frames = |list: &Value| -> Vec<Value> { list["joints"].as_array().unwrap().iter().map(|j| j["frame_a"].clone()).collect() };
        let faces = |s: &Session| -> Vec<String> {
            s.doc.assembly.joints.iter().flat_map(|j| j.a.snap.face_names().into_iter().cloned().collect::<Vec<_>>()).collect()
        };
        let before = run(&mut s, "joint.list", json!({}));
        assert_eq!(before["errors"], json!([]), "before: {before}");
        let named = faces(&s);

        run(&mut part, "timeline.delete", json!({"feature": "Boss"}));
        boss(&mut part);
        run(&mut part, "file.save", json!({}));
        let update = run(&mut s, "component.update_links", json!({}));
        assert_eq!(update["updated"], json!(["Base"]), "{update}");
        assert_eq!(update["warnings"], json!([]), "{update}");
        assert_ne!(faces(&s), named, "the boss made again has the old face names: this tests nothing");
        let after = run(&mut s, "joint.list", json!({}));
        assert_eq!(after["errors"], json!([]), "after: {after}");
        assert_eq!(frames(&after), frames(&before), "a joint moved: {after}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What becomes of a joint, and of a named joint origin, on top of a linked part's boss when the
    /// part changes (#44006). It never goes to another boss that came to the place without a word:
    /// it stays where the face is the one it was or can be no other, and where that face is not in
    /// the same place and of the same size, one line names the joint and says how to pick again.
    #[test]
    fn a_joint_on_a_linked_face_does_not_go_to_another_one_without_a_word() {
        #[derive(PartialEq, Debug)]
        enum Then {
            /// It stays, with nothing to say.
            Stays,
            /// It stays, and the line says that the face is another one.
            Said,
            /// Its face is lost, and that is said.
            Lost,
        }
        use Then::{Lost, Said, Stays};
        let dir = std::env::temp_dir().join(format!("solidcraft-link-joint-beside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A boss 10 deep and 10 high, by where it starts and how wide it is.
        let boss = |s: &mut Session, name: &str, (x, width): (f64, f64)| {
            let at = json!({"length": width, "width": 10, "height": 10, "corner": [x, 15, 10], "operation": "join", "name": name});
            run(s, "solid.box", at);
        };
        let hole = |s: &mut Session| {
            run(s, "solid.cylinder", json!({"radius": 1, "height": 40, "base": [21.5, 16.5, -5], "operation": "cut", "name": "Hole"}));
        };
        let slot = |s: &mut Session| {
            let cut = json!({"length": 1, "width": 30, "height": 5, "corner": [22, 5, 16], "operation": "cut", "name": "Slot"});
            run(s, "solid.box", cut);
        };
        let own = (20.0, 10.0);
        // The second boss as it was made, what is made again (own boss, second boss), what is cut
        // then (or, "edited", the own boss first goes elsewhere by an edit and the links are updated), and what becomes of the joint. `None` for a boss that is not touched, a width of
        // nothing for one that is deleted and not made again.
        type Made = Option<(f64, f64)>;
        let gone = Some((0.0, 0.0));
        let cases: [(&str, Made, [Made; 2], &str, Then); 23] = [
            ("as it was", None, [Some(own), None], "", Stays),
            ("as it was beside another", Some((45.0, 10.0)), [Some(own), None], "", Stays),
            ("both as they were", Some((45.0, 10.0)), [Some(own), Some((45.0, 10.0))], "", Stays),
            ("only cut in two", None, [None, None], "slot", Stays),
            ("only cut in two beside another", Some((45.0, 10.0)), [None, None], "slot", Stays),
            ("moved", None, [Some((23.0, 10.0)), None], "", Said),
            ("moved beside another", Some((45.0, 10.0)), [Some((23.0, 10.0)), None], "", Said),
            ("wider", None, [Some((18.0, 14.0)), None], "", Said),
            ("wider beside another", Some((45.0, 10.0)), [Some((18.0, 14.0)), None], "", Said),
            ("narrower beside another", Some((45.0, 10.0)), [Some((22.0, 6.0)), None], "", Said),
            ("a hole beside another", Some((45.0, 10.0)), [Some(own), None], "hole", Said),
            ("moved, the other made again as it was", Some((45.0, 10.0)), [Some((23.0, 10.0)), Some((45.0, 10.0))], "", Said),
            ("made again and cut in two", None, [Some(own), None], "slot", Lost),
            ("made again and cut in two beside another", Some((45.0, 10.0)), [Some(own), None], "slot", Lost),
            ("two equal ones both moved a little", Some((45.0, 10.0)), [Some((23.0, 10.0)), Some((48.0, 10.0))], "", Lost),
            ("two equal ones moved, the other under the pick", Some((45.0, 10.0)), [Some((0.0, 10.0)), Some((22.0, 10.0))], "", Lost),
            ("the other one under the pick", Some((45.0, 14.0)), [Some((2.0, 10.0)), Some((22.0, 14.0))], "", Lost),
            ("a narrower one inside its place", Some((45.0, 14.0)), [Some((2.0, 10.0)), Some((23.0, 6.0))], "", Lost),
            ("gone, the other one in its place", Some((45.0, 14.0)), [gone, Some((22.0, 14.0))], "", Lost),
            // No shape tells these from the boss made again wider: the line says it.
            ("gone, a new one in its place", None, [gone, Some((22.0, 14.0))], "", Said),
            // The face kept its name when it went away from the pick: it is still the joint's.
            ("edited away, then made again under the pick", None, [Some(own), None], "edited", Said),
            ("edited away, then another one under the pick", Some((0.0, 14.0)), [gone, Some((22.0, 14.0))], "edited", Lost),
            ("another part of the plate only", None, [None, Some((45.0, 10.0))], "", Stays),
        ];
        for (case, second, again, cut, then) in cases {
            let path = dir.join(format!("{}.sc", case.replace([' ', ','], "-")));
            let mut part = Session::default();
            run(&mut part, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
            boss(&mut part, "Boss", own);
            if let Some(at) = second {
                boss(&mut part, "Second", at);
            }
            run(&mut part, "file.save", json!({"path": path}));

            let mut s = Session::default();
            run(&mut s, "component.insert_design", json!({"path": path, "name": "Base"}));
            run(&mut s, "component.create", json!({"name": "Peg", "parent": "root", "grounded": false}));
            run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 5, "base": [100, 0, 0], "operation": "new", "body_name": "Peg"}));
            let sides = json!({"type": "rigid", "name": "Hold", "a": {"occurrence": "Base:1", "face": [25, 20, 20]}, "b": {"occurrence": "Peg:1", "face": [100, 0, 0]}});
            run(&mut s, "joint.create", sides);
            run(&mut s, "joint.origin", json!({"name": "Seat", "occurrence": "Base:1", "face": [25, 20, 20]}));
            // A joint placed on that origin says so itself: it doesn't leave it to the origin.
            run(&mut s, "component.create", json!({"name": "Pin", "parent": "root", "grounded": false}));
            run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 5, "base": [200, 0, 0], "operation": "new", "body_name": "Pin"}));
            let seated = json!({"type": "rigid", "name": "Seated", "a": "Seat", "b": {"occurrence": "Pin:1", "face": [200, 0, 0]}});
            run(&mut s, "joint.create", seated);

            if cut == "edited" {
                let away = json!({"length": 10, "width": 10, "height": 10, "corner": [45, 15, 10], "operation": "join", "name": "Boss"});
                run(&mut part, "timeline.redefine", json!({"feature": "Boss", "command": "solid.box", "params": away}));
                run(&mut part, "file.save", json!({}));
                let update = run(&mut s, "component.update_links", json!({}));
                assert_eq!((&update["updated"], &update["warnings"]), (&json!(["Base"]), &json!([])), "{case}: {update}");
            }
            for (name, there, at) in [("Boss", true, again[0]), ("Second", second.is_some(), again[1])] {
                let Some(at) = at else { continue };
                if there {
                    run(&mut part, "timeline.delete", json!({"feature": name}));
                }
                if at.1 > 0.0 {
                    boss(&mut part, name, at);
                }
            }
            match cut {
                "hole" => hole(&mut part),
                "slot" => slot(&mut part),
                _ => {}
            }
            run(&mut part, "file.save", json!({}));
            let update = run(&mut s, "component.update_links", json!({}));
            let said = |what: &str| -> Vec<String> {
                let lines = update["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str());
                lines.filter(|w| w.starts_with(what)).map(str::to_string).collect()
            };
            let (joint, seated, origin) = (said("joint Hold"), said("joint Seated"), said("joint origin Seat"));
            let errors = run(&mut s, "joint.list", json!({}))["errors"].as_array().unwrap().len();
            assert_eq!(errors, if then == Lost { 2 } else { 0 }, "{case}: {update}");
            let another = "is now on a face that is not in the same place and of the same size as the one it was on. If it is the wrong face,";
            match then {
                Stays => assert_eq!([joint, seated, origin].concat(), Vec::<String>::new(), "{case}"),
                Said => {
                    for (name, lines) in [("Hold", joint), ("Seated", seated)] {
                        assert_eq!(lines, [format!("joint {name} {another} pick Component 1 again in Edit Joint")], "{case}");
                    }
                    let place = "delete this joint origin and place it again with Joint Origin";
                    assert_eq!(origin, [format!("joint origin Seat {another} {place}")], "{case}");
                }
                Lost => {
                    for lines in [joint, seated] {
                        assert!(matches!(lines.as_slice(), [one] if one.contains("edit the joint to pick again")), "{case}: {lines:?}");
                    }
                    assert!(matches!(origin.as_slice(), [one] if one.contains("the face it was on is lost")), "{case}: {origin:?}");
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A joint on one of the two pieces a slot leaves of a linked plate's top (#44006): it stays on its
    /// own piece where the piece still has its name, also when the slot moved past the pick, and it
    /// never goes to the other piece without a word.
    #[test]
    fn a_joint_on_a_piece_of_a_linked_face_does_not_go_to_the_other_piece_without_a_word() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-joint-piece-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A slot 4 mm wide across the plate's whole depth, from `x` on.
        let slot = |x: f64| json!({"length": 4, "width": 60, "height": 5, "corner": [x, -10, 6], "operation": "cut", "name": "Slot"});
        // Where the slot goes, whether it is made again for that, the middle of the piece the joint is
        // on then (x), and whether that is said. The slot starts at 30: the left piece's middle is 15.
        let cases = [
            ("moved a little", 28.0, false, 14.0, false),
            ("moved past the pick", 8.0, false, 4.0, false),
            ("made again as it was", 30.0, true, 15.0, false),
            ("made again, moved a little", 28.0, true, 14.0, true),
            // The other piece now lies under the pick, and nothing tells the two apart: it is said.
            ("made again, moved past the pick", 8.0, true, 36.0, true),
        ];
        for (case, x, again, middle, told) in cases {
            let path = dir.join(format!("{}.sc", case.replace([' ', ','], "-")));
            let mut part = Session::default();
            run(&mut part, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
            run(&mut part, "solid.box", slot(30.0));
            run(&mut part, "file.save", json!({"path": path}));
            let mut s = Session::default();
            run(&mut s, "component.insert_design", json!({"path": path, "name": "Base"}));
            run(&mut s, "component.create", json!({"name": "Peg", "parent": "root", "grounded": false}));
            run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 5, "base": [100, 0, 0], "operation": "new", "body_name": "Peg"}));
            let sides = json!({"type": "rigid", "name": "Hold", "a": {"occurrence": "Base:1", "face": [15, 20, 10]}, "b": {"occurrence": "Peg:1", "face": [100, 0, 0]}});
            run(&mut s, "joint.create", sides);
            if again {
                run(&mut part, "timeline.delete", json!({"feature": "Slot"}));
                run(&mut part, "solid.box", slot(x));
            } else {
                run(&mut part, "timeline.redefine", json!({"feature": "Slot", "command": "solid.box", "params": slot(x)}));
            }
            run(&mut part, "file.save", json!({}));
            let update = run(&mut s, "component.update_links", json!({}));
            assert_eq!(update["updated"], json!(["Base"]), "{case}: {update}");
            let list = run(&mut s, "joint.list", json!({}));
            assert_eq!(list["errors"], json!([]), "{case}: {list}");
            let at = list["joints"][0]["frame_a"]["origin"][0].as_f64().unwrap();
            assert!((at - middle).abs() < 1e-6, "{case}: the joint is at x = {at}, not {middle}: {update}");
            let lines = update["warnings"].as_array().unwrap();
            let said = lines.iter().any(|w| w.as_str().is_some_and(|w| w.starts_with("joint Hold is now on a face that is not in the same place")));
            assert_eq!((said, lines.len()), (told, usize::from(told)), "{case}: {update}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A joint on a piece of a linked plate's top whose corner notch comes, goes or changes: the piece
    /// has other neighbours then, and another name, but it is still the same piece, and there is
    /// nothing to say. Where the slot is made again too, nothing tells the two pieces apart any more
    /// by name, and that is said (#44006).
    #[test]
    fn a_joint_on_a_piece_of_a_linked_face_that_only_grew_or_was_cut_has_nothing_to_say() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-joint-notch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let slot = |s: &mut Session, x: f64| {
            run(s, "solid.box", json!({"length": 4, "width": 60, "height": 5, "corner": [x, -10, 6], "operation": "cut", "name": "Slot"}));
        };
        let notch = |s: &mut Session| {
            run(s, "solid.box", json!({"length": 10, "width": 15, "height": 30, "corner": [-5, -5, -10], "operation": "cut", "name": "Notch"}));
        };
        // Whether the part has the notch at first and after, where the slot is made again, and whether
        // the joint's face is said to be another.
        let cases = [
            ("the notch goes", true, false, None, false),
            ("a notch comes", false, true, None, false),
            ("the notch goes, the slot made again 2 mm aside", true, false, Some(28.0), true),
        ];
        for (case, first, after, again, told) in cases {
            let path = dir.join(format!("{}.sc", case.replace([' ', ','], "-")));
            let mut part = Session::default();
            run(&mut part, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
            slot(&mut part, 30.0);
            if first {
                notch(&mut part);
            }
            run(&mut part, "file.save", json!({"path": path}));
            let mut s = Session::default();
            run(&mut s, "component.insert_design", json!({"path": path, "name": "Base"}));
            run(&mut s, "component.create", json!({"name": "Peg", "parent": "root", "grounded": false}));
            run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 5, "base": [100, 0, 0], "operation": "new", "body_name": "Peg"}));
            let sides = json!({"type": "rigid", "name": "Hold", "a": {"occurrence": "Base:1", "face": [15, 20, 10]}, "b": {"occurrence": "Peg:1", "face": [100, 0, 0]}});
            run(&mut s, "joint.create", sides);
            if first {
                run(&mut part, "timeline.delete", json!({"feature": "Notch"}));
            }
            if let Some(x) = again {
                run(&mut part, "timeline.delete", json!({"feature": "Slot"}));
                slot(&mut part, x);
            }
            if after {
                notch(&mut part);
            }
            run(&mut part, "file.save", json!({}));
            let update = run(&mut s, "component.update_links", json!({}));
            assert_eq!(update["updated"], json!(["Base"]), "{case}: {update}");
            let list = run(&mut s, "joint.list", json!({}));
            assert_eq!(list["errors"], json!([]), "{case}: {list}");
            let at = list["joints"][0]["frame_a"]["origin"][0].as_f64().unwrap();
            assert!(at > 0.0 && at < 30.0, "{case}: the joint left its piece, x = {at}: {update}");
            let lines = update["warnings"].as_array().unwrap();
            let said = lines.iter().any(|w| w.as_str().is_some_and(|w| w.starts_with("joint Hold is now on a face that is not in the same place")));
            assert_eq!((said, lines.len()), (told, usize::from(told)), "{case}: {update}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A feature of a linked part deleted and made again as it was: after Update Links what this
    /// design put on its faces and edges finds them where they were, as its joints do (#43702): a
    /// fillet on the boss's rim, a sketch on its top, a hole in it and an extrude up to it, its rim
    /// projected into a sketch, a drawing's dimension of its foot. Made again 5 mm taller, its top
    /// and its wall are not those faces any more: those references are lost, as before, and Undo
    /// brings them back.
    #[test]
    fn references_stay_on_a_linked_feature_made_again_as_it_was() {
        use std::f64::consts::PI;
        let dir = std::env::temp_dir().join(format!("solidcraft-link-remade-references-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("base.sc");
        let boss = |s: &mut Session, height: f64| {
            run(s, "solid.cylinder", json!({"radius": 8, "height": height, "base": [30, 20, 10], "operation": "join", "name": "Boss"}));
        };
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
        boss(&mut part, 20.0);
        run(&mut part, "file.save", json!({"path": path}));

        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": path, "name": "Base"}))["component"].as_u64().unwrap();
        let occurrence = s.doc.occurrences.iter().find(|o| o.component == comp).unwrap().id;
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 40, "name": "Rim"}));
        run(&mut s, "sketch.project", json!({"refs": {"edge": [38, 20, 30]}}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Rim", "distance": 5, "operation": "new", "body_name": "Disc"}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [30, 20, 30]}, "project_edges": true, "name": "OnTop"}));
        run(&mut s, "sketch.circle.center", json!({"center": [30, 25], "radius": 1}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "OnTop", "distance": 2, "operation": "new", "body_name": "Knob"}));
        let fillet = run(&mut s, "solid.fillet", json!({"edges": [[38, 20, 30]], "radius": 1}))["feature"].as_u64().unwrap();
        let hole = run(&mut s, "solid.hole", json!({"position": [30, 20, 30], "diameter": 6, "depth": 5}))["feature"].as_u64().unwrap();
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 50, "name": "Above"}));
        run(&mut s, "sketch.circle.center", json!({"center": [35, 20], "radius": 1}));
        run(&mut s, "sketch.finish", json!({}));
        let to = json!({"sketch": "Above", "to": [35, 20, 30], "direction": "negative", "operation": "new", "body_name": "Post"});
        run(&mut s, "solid.extrude", to);
        run(&mut s, "drawing.create", json!({"name": "Drawing"}));
        run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1"}));
        let foot = json!({"view": "Top", "kind": {"radial": {"edge": {"point": [38, 20, 10], "path": [occurrence]}, "diameter": true}}});
        run(&mut s, "drawing.dimension.add", foot);
        run(&mut s, "drawing.close", json!({}));

        // The plate and boss (24000 + 1280 pi), less the hole (pi 3 x 3 x 5) and what the fillet
        // takes from the rim: its section, a 1 mm square less a quarter disc (1 - pi / 4), turned
        // about the axis at its centroid, 2 / (3 (4 - pi)) out from the round's centre at 7 mm.
        let rounded = 2.0 * PI * (7.0 + 2.0 / (3.0 * (4.0 - PI))) * (1.0 - PI / 4.0);
        let plate = 24000.0 + 1280.0 * PI - 45.0 * PI - rounded;
        // The rim's disc, 5 mm thick, the knob of radius 1 and 2 mm on the top, and the post of
        // radius 1 from 50 down to the top at 30.
        let expected = [("Disc", 320.0 * PI), ("Knob", 2.0 * PI), ("Plate", plate), ("Post", 20.0 * PI)];
        let volumes = |s: &mut Session| -> Vec<(String, f64)> {
            let m = run(s, "inspect.measure", json!({}));
            let mut all: Vec<_> =
                m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap().to_owned(), b["volume_mm3"].as_f64().unwrap())).collect();
            all.sort_by(|a, b| a.0.cmp(&b.0));
            all
        };
        let check = |got: &[(String, f64)], case: &str| {
            assert_eq!(got.len(), expected.len(), "{case}: {got:?}");
            for ((name, v), (want, w)) in got.iter().zip(expected) {
                assert_eq!(name, want, "{case}: {got:?}");
                assert!((v - w).abs() <= 1e-6 * w, "{case}: {name} is {v}, not {w}");
            }
        };
        let lost = |s: &mut Session| {
            run(s, "drawing.open", json!({"drawing": "Drawing"}));
            let out = run(s, "drawing.check", json!({}));
            run(s, "drawing.close", json!({}));
            out["findings"].as_array().into_iter().flatten().filter(|f| f["kind"] == "lost").count()
        };
        let failing = |s: &Session| -> Vec<String> { s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.clone()).collect() };
        check(&volumes(&mut s), "before");
        assert_eq!(lost(&mut s), 0, "before");
        let rim = s.doc.feature(fillet).unwrap().edge_names.clone();
        // A label may read like a face's name without being one: the hole called after its face.
        let top = s.doc.feature(hole).unwrap().face_names[0].clone();
        run(&mut s, "timeline.rename", json!({"feature": hole, "name": top}));

        run(&mut part, "timeline.delete", json!({"feature": "Boss"}));
        boss(&mut part, 20.0);
        run(&mut part, "file.save", json!({}));
        let update = run(&mut s, "component.update_links", json!({}));
        assert_eq!(update["updated"], json!(["Base"]), "{update}");
        assert_eq!(update["warnings"], json!([]), "{update}");
        assert_ne!(s.doc.feature(fillet).unwrap().edge_names, rim, "the boss made again has the old face names: this tests nothing");
        assert_ne!(s.doc.feature(hole).unwrap().face_names[0], top, "the hole's face has its new name");
        assert_eq!(s.doc.feature(hole).unwrap().name, top, "the hole keeps the name it was given");
        assert_eq!(failing(&s), Vec::<String>::new());
        check(&volumes(&mut s), "made again as it was");
        assert_eq!(lost(&mut s), 0, "made again as it was");

        run(&mut part, "timeline.delete", json!({"feature": "Boss"}));
        boss(&mut part, 25.0);
        run(&mut part, "file.save", json!({}));
        run(&mut s, "component.update_links", json!({}));
        assert_eq!(failing(&s), ["Rim", "Extrude1", "OnTop", "Extrude2", "Fillet1", top.as_str(), "Extrude3"], "taller");
        assert_eq!(lost(&mut s), 1, "taller");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(failing(&s), Vec::<String>::new());
        check(&volumes(&mut s), "undone");
        assert_eq!(lost(&mut s), 0, "undone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A sketch on a feature of a linked part stays too when that feature is deleted and made again as
    /// it was: the outline it projected from the face takes the face's new name with its plane, so
    /// the sketch and what is extruded from it are as they were (#43684). Also when the part changed
    /// elsewhere, and once the design is saved and opened again.
    #[test]
    fn a_sketch_stays_on_a_linked_feature_made_again_as_it_was() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-remade-sketch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let boss = |s: &mut Session| {
            run(s, "solid.cylinder", json!({"radius": 8, "height": 20, "base": [30, 20, 10], "operation": "join", "name": "Boss"}));
        };
        for (case, elsewhere) in [("only the names", false), ("the part elsewhere too", true)] {
            let path = dir.join(format!("base-{elsewhere}.sc"));
            let mut part = Session::default();
            run(&mut part, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
            boss(&mut part);
            run(&mut part, "file.save", json!({"path": path}));

            let mut s = Session::default();
            run(&mut s, "component.insert_design", json!({"path": path, "name": "Base"}));
            let sketch = run(&mut s, "sketch.create", json!({"plane": {"face": [30, 20, 30]}, "name": "OnTop"}))["sketch"].as_u64().unwrap();
            run(&mut s, "sketch.circle.center", json!({"center": [2, 1], "radius": 2}));
            run(&mut s, "sketch.finish", json!({}));
            let extrude =
                run(&mut s, "solid.extrude", json!({"sketch": "OnTop", "distance": 3, "operation": "new_body"}))["feature"].as_u64().unwrap();
            let outline = |s: &Session| {
                crate::cmd::sketch_store::read(&s.doc, sketch).unwrap().links.iter().find(|l| l.auto_face).and_then(|l| l.face_name.clone())
            };
            let post = |s: &Session| {
                let state = s.model.state();
                let body = state.bodies.iter().find(|b| b.feature == extrude).unwrap_or_else(|| panic!("{case}: the extruded body is gone"));
                let bounds = body.body.exact_bounds().unwrap();
                [bounds.min, bounds.max]
            };
            let (named, before) = (outline(&s), post(&s));
            assert!(named.is_some(), "{case}: the sketch has no outline of its face: this tests nothing");

            run(&mut part, "timeline.delete", json!({"feature": "Boss"}));
            boss(&mut part);
            if elsewhere {
                run(&mut part, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "body_name": "Spacer"}));
            }
            run(&mut part, "file.save", json!({}));
            let update = run(&mut s, "component.update_links", json!({}));
            assert_eq!(update["updated"], json!(["Base"]), "{case}: {update}");
            assert_eq!(update["warnings"], json!([]), "{case}: {update}");
            assert_ne!(outline(&s), named, "{case}: the boss made again has the old face names: this tests nothing");
            let stays = |s: &Session, when: &str| {
                assert_eq!(feature_error(s, sketch), None, "{case}, {when}: the sketch lost its face");
                assert_eq!(feature_error(s, extrude), None, "{case}, {when}: the extrude failed");
                for (now, was) in post(s).into_iter().zip(before) {
                    assert!(now.dist(was) < 1e-9, "{case}, {when}: the extruded body moved: {now:?}, was {was:?}");
                }
            };
            stays(&s, "updated");
            let saved = dir.join(format!("asm-{elsewhere}.sc"));
            run(&mut s, "file.save", json!({"path": saved}));
            let mut opened = Session::default();
            run(&mut opened, "doc.open", json!({"path": saved}));
            stays(&opened, "opened again");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An outline drawn from a linked face never goes to the face beside it: where another one of the
    /// same plane has come under the place that was picked, or the face has become another size, the
    /// outline is lost and says so, as in 0.77.0, and what is extruded from it is not built (#43684).
    #[test]
    fn an_outline_does_not_go_to_the_face_that_took_the_place_of_its_own() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-outline-beside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Two bosses of one height, by where each starts and how wide it is.
        let bosses = |s: &mut Session, at: [(f64, f64); 2]| {
            for (k, (x, width)) in at.into_iter().enumerate() {
                let boss =
                    json!({"length": width, "width": 10, "height": 10, "corner": [x, 10, 10], "operation": "join", "name": format!("Boss {k}")});
                run(s, "solid.box", boss);
            }
        };
        // Beside the pick, through the boss the sketch is on.
        let hole = |s: &mut Session| {
            run(s, "solid.cylinder", json!({"radius": 1, "height": 40, "base": [22, 12, -5], "operation": "cut", "name": "Hole"}));
        };
        let made = [(20.0, 10.0), (40.0, 14.0)];
        for (case, again, [holed, holed_again], stays) in [
            ("as they were", made, [false, false], true),
            ("with its hole as it was", made, [true, true], true),
            ("the other one under the pick", [(2.0, 10.0), (18.0, 14.0)], [false, false], false),
            ("a wider one", [(18.0, 14.0), (40.0, 14.0)], [false, false], false),
            ("a narrower one inside its place", [(22.0, 6.0), (40.0, 14.0)], [false, false], false),
            ("its hole gone", made, [true, false], false),
            ("a hole added", made, [false, true], false),
        ] {
            let path = dir.join(format!("{}.sc", case.replace(' ', "-")));
            let mut part = Session::default();
            run(&mut part, "solid.box", json!({"length": 60, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
            bosses(&mut part, made);
            if holed {
                hole(&mut part);
            }
            run(&mut part, "file.save", json!({"path": path}));

            let mut s = Session::default();
            run(&mut s, "component.insert_design", json!({"path": path, "name": "Base"}));
            run(&mut s, "sketch.create", json!({"plane": {"face": [25, 15, 20]}, "name": "Outline"}));
            run(&mut s, "sketch.finish", json!({}));
            let extrude =
                run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 3, "operation": "new_body"}))["feature"].as_u64().unwrap();
            let volume = |s: &Session| {
                let state = s.model.state();
                state.bodies.iter().find(|b| b.feature == extrude).map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume)
            };
            let before = volume(&s).unwrap();
            assert!(holed || (before - 300.0).abs() < 1e-6, "{case}: 10 x 10 x 3 as it is made, not {before}");

            if holed {
                run(&mut part, "timeline.delete", json!({"feature": "Hole"}));
            }
            run(&mut part, "timeline.delete", json!({"feature": "Boss 1"}));
            run(&mut part, "timeline.delete", json!({"feature": "Boss 0"}));
            bosses(&mut part, again);
            if holed_again {
                hole(&mut part);
            }
            run(&mut part, "file.save", json!({}));
            let update = run(&mut s, "component.update_links", json!({}));
            if stays {
                assert!((volume(&s).unwrap() - before).abs() < 1e-6, "{case}: {update}");
                assert_eq!(update["warnings"], json!([]), "{case}");
            } else {
                assert_eq!(volume(&s), None, "{case}: built on another face");
                assert!(update["warnings"].to_string().contains("is lost"), "{case}: {update}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two sketches on one face of a linked feature, one with a dimension to its outline, both stay
    /// when the feature is made again as it was. When a slot also cuts the face in two in one update,
    /// neither piece is the face the outline was: it is lost and says so, as in 0.77.0 (#43684).
    #[test]
    fn sketches_keep_the_outline_of_a_linked_feature_made_again_until_it_is_cut() {
        use cad_values::Vec3;

        let dir = std::env::temp_dir().join(format!("solidcraft-link-remade-outline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("base.sc");
        let boss = |s: &mut Session| {
            run(s, "solid.box", json!({"length": 16, "width": 16, "height": 10, "corner": [22, 12, 10], "operation": "join", "name": "Boss"}));
        };
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
        boss(&mut part);
        run(&mut part, "file.save", json!({"path": path}));

        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": path, "name": "Base"}));
        let extrude = |s: &mut Session, sketch: &str| {
            run(s, "solid.extrude", json!({"sketch": sketch, "distance": 3, "operation": "new_body"}))["feature"].as_u64().unwrap()
        };
        run(&mut s, "sketch.create", json!({"plane": {"face": [30, 25, 20]}, "name": "Dimensioned"}));
        run(&mut s, "sketch.circle.center", json!({"center": [28, 21], "radius": 2}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l1", "c1.center"], "value": "6 mm"}));
        run(&mut s, "sketch.finish", json!({}));
        let dimensioned = extrude(&mut s, "Dimensioned");
        run(&mut s, "sketch.create", json!({"plane": {"face": [30, 25, 20]}, "name": "Outline"}));
        run(&mut s, "sketch.finish", json!({}));
        let outline = extrude(&mut s, "Outline");
        let bounds = |s: &Session, feature: u64, case: &str| {
            assert_eq!(feature_error(s, feature), None, "{case}");
            let state = s.model.state();
            let body = state.bodies.iter().find(|b| b.feature == feature).unwrap_or_else(|| panic!("{case}: the extruded body is gone"));
            let bounds = body.body.exact_bounds().unwrap();
            [bounds.min, bounds.max]
        };
        let same = |now: [Vec3; 2], then: [Vec3; 2], case: &str| {
            assert!(now.iter().zip(then).all(|(a, b)| a.dist(b) < 1e-9), "{case}: {now:?}, not {then:?}");
        };
        let before = bounds(&s, dimensioned, "made");
        same(bounds(&s, outline, "made"), [Vec3::new(22.0, 12.0, 20.0), Vec3::new(38.0, 28.0, 23.0)], "made");

        run(&mut part, "timeline.delete", json!({"feature": "Boss"}));
        boss(&mut part);
        run(&mut part, "file.save", json!({}));
        let update = run(&mut s, "component.update_links", json!({}));
        assert_eq!(update["warnings"], json!([]), "{update}");
        same(bounds(&s, dimensioned, "made again"), before, "made again");
        same(bounds(&s, outline, "made again"), [Vec3::new(22.0, 12.0, 20.0), Vec3::new(38.0, 28.0, 23.0)], "made again");

        run(&mut part, "timeline.delete", json!({"feature": "Boss"}));
        boss(&mut part);
        let slot = json!({"length": 30, "width": 4, "height": 5, "corner": [15, 18, 16], "operation": "cut", "name": "Slot"});
        run(&mut part, "solid.box", slot);
        run(&mut part, "file.save", json!({}));
        let update = run(&mut s, "component.update_links", json!({}));
        assert!(update["warnings"].to_string().contains("is lost"), "cut in two: {update}");
        assert!(feature_error(&s, outline).is_some(), "cut in two: {update}");
        assert!(!s.model.state().bodies.iter().any(|b| b.feature == outline), "cut in two: built on a piece");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The plate linked in, with a sketch on its top face (away from the hole) extruded 3 mm.
    /// Returns the sketch's and the extrude's feature ids.
    fn sketched_on_plate(s: &mut Session, path: &Path) -> (u64, u64) {
        run(s, "component.insert_design", json!({"path": path, "name": "Plate"}));
        let sketch = run(s, "sketch.create", json!({"plane": {"face": [-20, 10, 5]}, "name": "OnPlate"}))["sketch"].as_u64().unwrap();
        run(s, "sketch.rectangle.two_point", json!({"p0": [-25, 5], "p1": [-15, 15]}));
        run(s, "sketch.finish", json!({}));
        let extrude = run(s, "solid.extrude", json!({"sketch": "OnPlate", "distance": 3}))["feature"].as_u64().unwrap();
        (sketch, extrude)
    }

    /// The error of feature `id`, if it failed.
    fn feature_error(s: &Session, id: u64) -> Option<String> {
        s.model.result(id).and_then(|r| r.error.clone())
    }

    /// A sketch on a linked part's face stays on that face when Update Links brings in an edit
    /// that leaves the face as it was, as joints do (#3330): the face is found by the name the
    /// part gives it, not by the imported file's digest, which any edit of the part changes.
    #[test]
    fn a_sketch_on_a_linked_face_follows_it_through_update_links() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-sketch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plate.solidcraft");
        let edits: [(&str, &dyn Fn(&mut Session)); 3] = [
            ("a body added far from the plate", &|p: &mut Session| {
                run(p, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "body_name": "Spacer"}));
            }),
            ("the hole moved to x = 20", &|p: &mut Session| {
                run(p, "parameters.change", json!({"name": "hx", "expression": "20 mm"}));
            }),
            ("a second hole added", &|p: &mut Session| hole(p, 15.0, "Hole2")),
        ];
        for (case, edit) in edits {
            let mut part = plate(&path);
            let mut s = Session::default();
            let (sketch, extrude) = sketched_on_plate(&mut s, &path);
            edit(&mut part);
            run(&mut part, "file.save", json!({}));
            let update = run(&mut s, "component.update_links", json!({}));
            assert_eq!(update["updated"], json!(["Plate"]), "{case}: {update}");
            assert_eq!(feature_error(&s, sketch), None, "{case}: the sketch lost its face");
            assert_eq!(feature_error(&s, extrude), None, "{case}: the extrude failed");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// When the face a sketch is on is gone from the linked part, the sketch still fails: it is
    /// not moved to another face.
    #[test]
    fn a_sketch_whose_linked_face_is_gone_still_fails() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-sketch-gone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plate.solidcraft");
        let mut part = plate(&path);
        let mut s = Session::default();
        let (sketch, _) = sketched_on_plate(&mut s, &path);
        run(&mut part, "timeline.delete", json!({"feature": "Hole"}));
        let plate_box = part.doc.features.first().map(|f| f.id).unwrap();
        run(&mut part, "timeline.delete", json!({"feature": plate_box}));
        run(&mut part, "solid.box", json!({"length": 60, "width": 40, "height": 8, "corner": [-30, -20, 0], "body_name": "Plate"}));
        run(&mut part, "file.save", json!({}));
        run(&mut s, "component.update_links", json!({}));
        assert!(feature_error(&s, sketch).is_some(), "a sketch on a face the part no longer has must fail");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #3330: when the part no longer has the face a joint is on, Update Links and the joint list
    /// say so instead of moving the joint to another hole of the same size.
    #[test]
    fn a_joint_whose_linked_face_is_gone_is_reported_not_moved() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-gone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plate.solidcraft");
        let mut part = plate(&path);
        let mut s = pinned(&path, false);
        hole(&mut part, -10.0, "Hole0");
        run(&mut part, "timeline.delete", json!({"feature": "Hole"}));
        run(&mut part, "file.save", json!({}));
        let update = run(&mut s, "component.update_links", json!({}));
        let warnings = update["warnings"].to_string();
        assert!(warnings.contains("joint PinInHole") && warnings.contains("no longer exists"), "{update}");
        let list = run(&mut s, "joint.list", json!({}));
        assert_eq!(list["errors"][0]["name"], "PinInHole", "{list}");
        assert!(list["joints"][0]["frame_a"].is_null(), "{list}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn step_links_keep_resolving_joint_faces_and_report_a_removed_hole() {
        let dir = std::env::temp_dir().join(format!("solidcraft-step-link-joints-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut part = plate(&dir.join("plate.sc"));
        let path = dir.join("plate.step");
        run(&mut part, "file.export", json!({"path": path}));
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path, "name": "Plate"}));
        run(&mut s, "occurrence.ground", json!({"occurrence": "Plate:1", "grounded": true}));
        run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 20, "base": [0, 50, 0], "operation": "new", "body_name": "PinBody"}));
        run(&mut s, "component.create", json!({"name": "Pin", "parent": "root", "activate": false}));
        run(&mut s, "component.move_bodies", json!({"bodies": ["PinBody"], "component": "Pin"}));
        run(
            &mut s,
            "joint.create",
            json!({"type": "rigid", "name": "PinInHole", "flip": true,
            "a": {"occurrence": "Plate:1", "circle": [13, 0, 5]}, "b": {"occurrence": "Pin:1", "circle": [3, 50, 0]}}),
        );
        let joint = s.doc.assembly.joints.iter().find(|j| j.name == "PinInHole").unwrap().id;
        assert_joint_at(&mut s, 10.0, "inserted STEP");
        run(&mut part, "parameters.change", json!({"name": "hx", "expression": "20 mm"}));
        run(&mut part, "file.export", json!({"path": path}));
        let reply = run(&mut s, "component.update_links", json!({}));
        assert!(reply["warnings"].to_string().contains("PinInHole"), "positional STEP faces need a reminder: {reply}");
        assert_joint_at(&mut s, 20.0, "updated STEP");
        assert!(s.doc.assembly.joints.iter().any(|j| j.id == joint));
        run(&mut part, "timeline.delete", json!({"feature": "Hole"}));
        run(&mut part, "file.export", json!({"path": path}));
        let reply = run(&mut s, "component.update_links", json!({}));
        let list = run(&mut s, "joint.list", json!({}));
        assert!(reply["warnings"].to_string().contains("PinInHole"), "{reply}");
        assert_eq!(list["errors"][0]["name"], "PinInHole", "{list}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A folder of its own for a test, and the path of the supplier's STEP file in it.
    fn step_dir(what: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("solidcraft-step-faces-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let step = dir.join("part.step");
        (dir, step)
    }

    /// Write the part `build` makes to `step`, over the version before.
    fn write_step(step: &Path, build: &dyn Fn(&mut Session)) {
        let mut part = Session::default();
        build(&mut part);
        run(&mut part, "file.export", json!({"path": step}));
    }

    fn step_box(s: &mut Session, length: f64) {
        run(s, "solid.box", json!({"length": length, "width": 24, "height": 10, "corner": [0, 0, 0], "body_name": "Part"}));
    }

    /// `text` with its one shell's faces listed in the order `order` gives.
    fn faces_in_order(text: &str, order: &[usize]) -> String {
        let shell = text.find("CLOSED_SHELL").unwrap();
        let open = shell + text[shell..].find('(').unwrap() + 1;
        let open = open + text[open..].find('(').unwrap() + 1;
        let close = open + text[open..].find(')').unwrap();
        let faces: Vec<&str> = text[open..close].split(',').map(str::trim).collect();
        assert_eq!(faces.len(), order.len(), "{faces:?}");
        let listed: Vec<&str> = order.iter().map(|k| faces[*k]).collect();
        format!("{}{}{}", &text[..open], listed.join(","), &text[close..])
    }

    fn total_volume(s: &mut Session) -> f64 {
        run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
    }

    /// Whether each of `points` is in the material of a body.
    fn in_material(s: &mut Session, points: &[[f64; 3]]) -> Vec<bool> {
        let st = s.model.state();
        let inside = |p: &[f64; 3]| st.bodies.iter().any(|b| matches!(b.body.classify_point((*p).into()), Ok(solidcraft_kernel::PointClass::Inside)));
        points.iter().map(inside).collect()
    }

    /// #39268: the supplier's new STEP file has the same box with its faces in another order. The
    /// round stays on the edge it was picked on and the sketch on its face, whatever the order is,
    /// through one update after another, and nothing is said.
    #[test]
    fn features_on_a_linked_step_file_stay_put_when_its_faces_come_in_another_order() {
        let (dir, step) = step_dir("order");
        write_step(&step, &|p| step_box(p, 40.0));
        let text = std::fs::read_to_string(&step).unwrap();
        let mut s = Session::default();
        let feature = run(&mut s, "file.insert_step", json!({"path": step}))["feature"].as_u64().unwrap();
        run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 5]], "radius": 4}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [10, 12, 10]}, "name": "OnTop"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "OnTop", "distance": 3}));
        let before = total_volume(&mut s);
        let round = 9600.0 - 16.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 10.0;
        assert!((before - round - 300.0).abs() < 1e-3, "{before}");
        let mut orders: Vec<Vec<usize>> = (1..6).map(|by| (0..6).map(|k| (k + by) % 6).collect()).collect();
        orders.extend([vec![5, 4, 3, 2, 1, 0], vec![1, 0, 3, 2, 5, 4], vec![2, 0, 1, 5, 3, 4], vec![0, 1, 2, 3, 4, 5]]);
        let mut renumbered = 0;
        for order in &orders {
            std::fs::write(&step, faces_in_order(&text, order)).unwrap();
            let update = run(&mut s, "component.update_links", json!({}));
            assert_eq!(update["updated"].as_array().unwrap().len(), 1, "{order:?}: {update}");
            assert_eq!(update["warnings"], json!([]), "{order:?}: {update}");
            assert!((total_volume(&mut s) - before).abs() < 1e-3, "{order:?}: {}", total_volume(&mut s));
            // Outside by the rounded corner, inside at the sharp one and in the block on top.
            assert_eq!(in_material(&mut s, &[[39.5, 0.5, 5.0], [0.5, 0.5, 5.0], [10.0, 10.0, 12.0]]), [false, true, true], "{order:?}");
            renumbered += usize::from(!s.doc.feature(feature).unwrap().link_face_numbers.is_empty());
        }
        assert!(renumbered >= 5, "the files must bring the faces in other orders: {renumbered}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #39268, the reporter's first case: the same box from other features, saved and opened in
    /// between. Undo brings the design back as it was before the update.
    #[test]
    fn a_round_on_a_linked_step_box_stays_through_save_open_update_and_undo() {
        let (dir, step) = step_dir("saved");
        write_step(&step, &|p| step_box(p, 40.0));
        let design = dir.join("link.sc");
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": step}));
        run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 5]], "radius": 4}));
        let before = total_volume(&mut s);
        run(&mut s, "file.save", json!({"path": design}));
        write_step(&step, &|p| {
            step_box(p, 60.0);
            run(p, "solid.box", json!({"length": 20, "width": 24, "height": 10, "corner": [40, 0, 0], "operation": "cut"}));
        });
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": design}));
        let opened = s.doc.clone();
        let update = run(&mut s, "component.update_links", json!({}));
        assert_eq!(update["warnings"], json!([]), "{update}");
        assert!((total_volume(&mut s) - before).abs() < 1e-3, "{}", total_volume(&mut s));
        assert_eq!(in_material(&mut s, &[[39.5, 0.5, 5.0]]), [false]);
        // The numbers are saved: opened again the design builds the same.
        run(&mut s, "file.save", json!({"cache": false}));
        let mut again = Session::default();
        run(&mut again, "doc.open", json!({"path": design}));
        assert!((total_volume(&mut again) - before).abs() < 1e-3, "{}", total_volume(&mut again));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.features, opened.features);
        assert!((total_volume(&mut s) - before).abs() < 1e-3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #39268, the reporter's second case: one more rounded corner far from the picks. The shell
    /// still opens the bottom, and a round stays at x = 60, y = 0.
    #[test]
    fn a_shell_and_a_round_stay_when_a_linked_step_part_gets_another_rounded_corner() {
        let bracket = |p: &mut Session| {
            run(p, "solid.box", json!({"length": 60, "width": 40, "height": 20, "body_name": "Bracket"}));
            run(p, "solid.hole", json!({"position": [30, 20, 20], "diameter": 10}));
        };
        for (what, command, params, points, inside) in [
            ("shell", "solid.shell", json!({"faces": [[10, 10, 0]], "thickness": 2}), [[30.0, 5.0, 0.5], [59.5, 20.0, 10.0]], [false, true]),
            ("round", "solid.fillet", json!({"edges": [[60, 0, 10]], "radius": 3}), [[59.8, 0.2, 10.0], [59.8, 39.8, 19.8]], [false, true]),
        ] {
            let (dir, step) = step_dir(what);
            write_step(&step, &bracket);
            let mut s = Session::default();
            run(&mut s, "file.insert_step", json!({"path": step}));
            run(&mut s, command, params);
            assert_eq!(in_material(&mut s, &points), inside, "{what} before");
            write_step(&step, &|p| {
                bracket(p);
                run(p, "solid.fillet", json!({"edges": [[0, 0, 10]], "radius": 6}));
            });
            let update = run(&mut s, "component.update_links", json!({}));
            assert_eq!(update["warnings"], json!([]), "{what}: {update}");
            assert_eq!(in_material(&mut s, &points), inside, "{what} after");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// #39268: a longer box still takes the round at its end along, and the reply names the
    /// feature, whose wall is not the one it was. A round on walls that stayed is not named.
    #[test]
    fn a_round_follows_a_linked_step_box_that_got_longer_and_is_named() {
        let (dir, step) = step_dir("longer");
        write_step(&step, &|p| step_box(p, 60.0));
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": step}));
        run(&mut s, "solid.fillet", json!({"edges": [[60, 0, 5]], "radius": 4, "name": "AtTheEnd"}));
        run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 5]], "radius": 4, "name": "AtTheStart"}));
        write_step(&step, &|p| step_box(p, 80.0));
        let update = run(&mut s, "component.update_links", json!({}));
        let said = update["warnings"].to_string();
        assert!(said.contains("AtTheEnd uses a face of") && !said.contains("AtTheStart"), "{update}");
        assert_eq!(in_material(&mut s, &[[79.5, 0.5, 5.0], [0.5, 0.5, 5.0], [79.5, 23.5, 5.0]]), [false, false, true]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #39268: the new file has no more face where the round was. The round fails and the reply
    /// names it. It does not move to another edge, also not when a later file has a face there.
    #[test]
    fn a_round_whose_linked_step_face_is_gone_fails_and_is_named() {
        let (dir, step) = step_dir("gone");
        let slotted = |p: &mut Session| {
            step_box(p, 40.0);
            run(p, "solid.box", json!({"length": 10, "width": 24, "height": 4, "corner": [15, 0, 6], "operation": "cut"}));
        };
        write_step(&step, &slotted);
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": step}));
        let round = run(&mut s, "solid.fillet", json!({"edges": [[15, 12, 6]], "radius": 1, "name": "InTheSlot"}))["feature"].as_u64().unwrap();
        assert_eq!(feature_error(&s, round), None);
        write_step(&step, &|p| step_box(p, 40.0));
        let update = run(&mut s, "component.update_links", json!({}));
        assert!(feature_error(&s, round).is_some(), "the round found another edge: {update}");
        assert!(update["warnings"].to_string().contains("InTheSlot"), "{update}");
        write_step(&step, &|p| {
            step_box(p, 40.0);
            run(p, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [2, 2, 10], "operation": "join"}));
        });
        run(&mut s, "component.update_links", json!({}));
        assert!(feature_error(&s, round).is_some(), "a new face took the number of the one that went");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #39268: the block got longer and a step is cut into it whose wall stands where the block
    /// ended. That wall lies on the old end, but it is not the end: the reply names what is on it.
    /// The Chamfer's edge, the end's lowest, is gone, and the foot of the step is no place for it
    /// without a word.
    #[test]
    fn features_on_an_end_that_is_a_step_wall_in_the_new_linked_step_file_are_named() {
        let chamfer = ("solid.chamfer", json!({"edges": [[40, 12, 0]], "distance": 2, "name": "OnTheEnd"}));
        let draft = ("solid.draft", json!({"faces": [[40, 12, 5]], "neutral": "XY", "angle": "3 deg", "name": "OnTheEnd"}));
        // The upright edge of the end is an edge of the step's wall too, so a round stays there.
        let fillet = ("solid.fillet", json!({"edges": [[40, 0, 5]], "radius": 2, "name": "OnTheEnd"}));
        let offset = ("solid.offset_face", json!({"faces": [[40, 12, 5]], "distance": 1, "name": "OnTheEnd"}));
        for (command, params) in [chamfer, draft, fillet, offset] {
            let (dir, step) = step_dir("step");
            write_step(&step, &|p| step_box(p, 40.0));
            let mut s = Session::default();
            run(&mut s, "file.insert_step", json!({"path": step}));
            run(&mut s, command, params);
            write_step(&step, &|p| {
                step_box(p, 54.0);
                run(p, "solid.box", json!({"length": 14, "width": 24, "height": 6, "corner": [40, 0, 4], "operation": "cut"}));
            });
            let update = run(&mut s, "component.update_links", json!({}));
            assert!(update["warnings"].to_string().contains("OnTheEnd"), "{command}: {update}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// #39268: the new file rounds an edge. A shell open at one of its two faces stays and nothing is
    /// said. A round picked on that very edge has lost it, and the reply names it: whatever edge it
    /// finds instead is not the one it was put on.
    #[test]
    fn a_round_on_an_edge_the_new_linked_step_file_rounds_itself_is_named_and_a_shell_beside_it_is_not() {
        for (command, params, named) in [
            ("solid.shell", json!({"faces": [[20, 12, 10]], "thickness": 1, "name": "Own"}), false),
            ("solid.fillet", json!({"edges": [[40, 12, 10]], "radius": 1, "name": "Own"}), true),
        ] {
            let (dir, step) = step_dir("own-round");
            write_step(&step, &|p| step_box(p, 40.0));
            let mut s = Session::default();
            run(&mut s, "file.insert_step", json!({"path": step}));
            run(&mut s, command, params);
            write_step(&step, &|p| {
                step_box(p, 40.0);
                run(p, "solid.fillet", json!({"edges": [[40, 12, 10]], "radius": 3}));
            });
            let update = run(&mut s, "component.update_links", json!({}));
            let said = update["warnings"].to_string();
            assert_eq!(said.contains("Own"), named, "{command}: {update}");
            if !named {
                assert_eq!(update["warnings"], json!([]), "{command}: {update}");
                assert_eq!(in_material(&mut s, &[[20.0, 12.0, 9.5], [20.0, 12.0, 0.5]]), [false, true]);
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// #39268: a hole is gone and another one, of another size and elsewhere, is the only new face of
    /// the file. The hole's number may go to it, but never without a word: the reply names the round
    /// on the rim of the one that is gone.
    #[test]
    fn a_round_on_a_hole_that_is_gone_is_named_when_another_hole_is_the_only_new_linked_step_face() {
        let drilled = |x: f64, y: f64, diameter: f64| {
            move |p: &mut Session| {
                run(p, "solid.box", json!({"length": 60, "width": 40, "height": 20, "corner": [0, 0, 0], "body_name": "Part"}));
                run(p, "solid.hole", json!({"position": [x, y, 20], "diameter": diameter}));
            }
        };
        let (dir, step) = step_dir("other-hole");
        let text = |step: &Path| std::fs::read_to_string(step).unwrap();
        for order in [[0, 1, 2, 3, 4, 5, 6], [6, 5, 4, 3, 2, 1, 0]] {
            write_step(&step, &drilled(15.0, 12.0, 10.0));
            let mut s = Session::default();
            run(&mut s, "file.insert_step", json!({"path": step}));
            run(&mut s, "solid.fillet", json!({"edges": [[20, 12, 20]], "radius": 1, "name": "OnTheRim"}));
            write_step(&step, &drilled(45.0, 28.0, 6.0));
            std::fs::write(&step, faces_in_order(&text(&step), &order)).unwrap();
            let update = run(&mut s, "component.update_links", json!({}));
            assert!(update["warnings"].to_string().contains("OnTheRim"), "{order:?}: {update}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #39268: a hole that moved and a new slot take no edge from the faces they are in: a shell and
    /// a round there stay and nothing is said.
    #[test]
    fn a_moved_hole_and_a_new_slot_in_a_linked_step_file_leave_the_features_beside_them_unnamed() {
        let part = |hole: f64, slot: bool| {
            move |p: &mut Session| {
                run(p, "solid.box", json!({"length": 60, "width": 40, "height": 20, "corner": [0, 0, 0], "body_name": "Part"}));
                run(p, "solid.hole", json!({"position": [hole, 20, 20], "diameter": 10}));
                if slot {
                    run(p, "solid.box", json!({"length": 6, "width": 20, "height": 4, "corner": [45, 10, 16], "operation": "cut"}));
                }
            }
        };
        let (dir, step) = step_dir("quiet");
        write_step(&step, &part(20.0, false));
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": step}));
        run(&mut s, "solid.fillet", json!({"edges": [[60, 0, 10]], "radius": 3}));
        run(&mut s, "solid.shell", json!({"faces": [[5, 5, 0]], "thickness": 2}));
        for (hole, slot) in [(28.0, false), (28.0, true)] {
            write_step(&step, &part(hole, slot));
            let update = run(&mut s, "component.update_links", json!({}));
            assert_eq!(update["warnings"], json!([]), "hole at {hole}, slot {slot}: {update}");
            assert_eq!(in_material(&mut s, &[[59.8, 0.2, 10.0], [10.0, 20.0, 0.5], [10.0, 20.0, 19.5]]), [false, false, true]);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #39268: the new file has the same part under another name, its faces in another order. The
    /// shell still opens the bottom and nothing is said.
    #[test]
    fn a_shell_stays_when_the_linked_step_body_is_renamed_too() {
        let (dir, step) = step_dir("renamed");
        let part = |name: &'static str| {
            move |p: &mut Session| {
                run(p, "solid.box", json!({"length": 60, "width": 40, "height": 20, "corner": [0, 0, 0], "body_name": name}));
                run(p, "solid.hole", json!({"position": [30, 20, 20], "diameter": 10}));
            }
        };
        write_step(&step, &part("Part"));
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": step}));
        run(&mut s, "solid.shell", json!({"faces": [[10, 10, 0]], "thickness": 2}));
        let points = [[30.0, 5.0, 0.5], [30.0, 5.0, 19.5], [59.5, 20.0, 10.0], [0.5, 20.0, 10.0], [30.0, 0.5, 10.0], [30.0, 39.5, 10.0]];
        let open_below = [false, true, true, true, true, true];
        assert_eq!(in_material(&mut s, &points), open_below);
        let before = total_volume(&mut s);
        write_step(&step, &part("Part rev B"));
        let text = std::fs::read_to_string(&step).unwrap();
        for order in [[6, 5, 4, 3, 2, 1, 0], [3, 4, 5, 6, 0, 1, 2]] {
            std::fs::write(&step, faces_in_order(&text, &order)).unwrap();
            let update = run(&mut s, "component.update_links", json!({}));
            assert_eq!(update["warnings"], json!([]), "{order:?}: {update}");
            assert_eq!(in_material(&mut s, &points), open_below, "{order:?}");
            assert!((total_volume(&mut s) - before).abs() < 1e-3, "{order:?}: {}", total_volume(&mut s));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #39268: two bodies, both renamed and listed the other way round. Each is known by where its
    /// faces are. Bodies somewhere else get numbers no face had.
    #[test]
    fn renamed_linked_step_bodies_are_told_apart_by_their_faces() {
        let (dir, step) = step_dir("two-renamed");
        let blocks = |names: [&'static str; 2], corners: [[f64; 3]; 2]| {
            move |p: &mut Session| {
                for (name, corner) in names.iter().zip(corners) {
                    run(p, "solid.box", json!({"length": 40, "width": 24, "height": 10, "corner": corner, "operation": "new", "body_name": name}));
                }
            }
        };
        // The name of the face at `at` of a body as the file has it.
        let named = |s: &Session, at: [f64; 3]| -> String {
            let feature = s.doc.links.values().next().unwrap().feature;
            let st = s.model.result(feature).unwrap().state.clone();
            st.bodies.iter().find_map(|b| Some(solidcraft_doc::naming::face_names(b)[b.body.face_at_point(at.into()).ok()??].clone())).unwrap()
        };
        let (left, right) = ([0.0, 0.0, 0.0], [0.0, 60.0, 0.0]);
        let on = [[40.0, 12.0, 5.0], [20.0, 12.0, 10.0], [40.0, 72.0, 5.0], [20.0, 60.0, 5.0], [20.0, 72.0, 0.0]];
        write_step(&step, &blocks(["Left", "Right"], [left, right]));
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": step}));
        run(&mut s, "solid.fillet", json!({"edges": [[40, 60, 5]], "radius": 4, "name": "OnRight"}));
        let before = on.map(|at| named(&s, at));
        write_step(&step, &blocks(["Right B", "Left B"], [right, left]));
        let text = std::fs::read_to_string(&step).unwrap();
        std::fs::write(&step, faces_in_order(&text, &[5, 4, 3, 2, 1, 0])).unwrap();
        let update = run(&mut s, "component.update_links", json!({}));
        assert_eq!(on.map(|at| named(&s, at)), before);
        // The round names its body, which is gone by that name: it fails and is named.
        assert!(update["warnings"].to_string().contains("OnRight"), "{update}");
        write_step(&step, &blocks(["Left C", "Right C"], [[500.0, 0.0, 0.0], [500.0, 60.0, 0.0]]));
        run(&mut s, "component.update_links", json!({}));
        for at in on {
            let now = named(&s, [at[0] + 500.0, at[1], at[2]]);
            assert!(!before.contains(&now), "{now}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The numbers saved beside another version of the file, as 0.71.0 leaves them, are not used:
    /// each face goes by its place in the file the design holds.
    #[test]
    fn linked_face_numbers_of_another_file_version_are_ignored() {
        let (dir, step) = step_dir("other-version");
        write_step(&step, &|p| step_box(p, 40.0));
        let text = std::fs::read_to_string(&step).unwrap();
        let mut s = Session::default();
        let feature = run(&mut s, "file.insert_step", json!({"path": step}))["feature"].as_u64().unwrap();
        std::fs::write(&step, faces_in_order(&text, &[5, 4, 3, 2, 1, 0])).unwrap();
        run(&mut s, "component.update_links", json!({}));
        let names = |s: &Session| solidcraft_doc::naming::face_names(&s.model.state().bodies[0]).to_vec();
        let by_place: Vec<String> = (0..6).map(|k| format!("F{feature}:face:{k}")).collect();
        assert_ne!(names(&s), by_place);
        assert!(!s.doc.feature(feature).unwrap().link_face_numbers.is_empty());
        let newer = faces_in_order(&text, &[1, 2, 3, 4, 5, 0]);
        if let Some(FeatureKind::Import { step, .. }) = s.doc_mut().feature_mut(feature).map(|f| &mut f.kind) {
            *step = newer.into();
        }
        s.refresh();
        assert_eq!(names(&s), by_place);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Remove History puts the finished body in the import's place, with its own faces in its own
    /// order: the numbers of the linked file go.
    #[test]
    fn remove_history_drops_the_linked_face_numbers() {
        let (dir, step) = step_dir("no-history");
        write_step(&step, &|p| step_box(p, 40.0));
        let text = std::fs::read_to_string(&step).unwrap();
        let mut s = Session::default();
        let inserted = run(&mut s, "file.insert_step", json!({"path": step}));
        let feature = inserted["feature"].as_u64().unwrap();
        run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 5]], "radius": 4}));
        std::fs::write(&step, faces_in_order(&text, &[5, 4, 3, 2, 1, 0])).unwrap();
        run(&mut s, "component.update_links", json!({}));
        assert!(!s.doc.feature(feature).unwrap().link_face_numbers.is_empty());
        let comp = s.doc.links.iter().find(|(_, l)| l.feature == feature).map(|(c, _)| *c).unwrap();
        run(&mut s, "component.break_link", json!({"component": comp}));
        let before = total_volume(&mut s);
        let body = s.model.state().bodies[0].name.clone();
        run(&mut s, "body.remove_history", json!({"body": body}));
        assert!((total_volume(&mut s) - before).abs() < 1e-3);
        assert!(s.doc.features.iter().all(|f| f.link_face_numbers.is_empty()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A sketch on a linked design's face known only by its number (an older design): nothing
    /// matches those faces, so the update asks to check it, also when the face is where it was.
    #[test]
    fn a_sketch_on_a_numbered_face_of_a_linked_design_is_still_named() {
        let (dir, step) = step_dir("named-design");
        let path = step.with_file_name("plate.solidcraft");
        let mut part = plate(&path);
        let mut s = pinned(&path, true);
        run(&mut s, "sketch.create", json!({"plane": {"face": [-20, 10, 5]}, "name": "OnPlate"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-25, 5], "p1": [-15, 15]}));
        run(&mut s, "sketch.finish", json!({}));
        // The names come in with an unchanged part; the sketch keeps the number.
        run(&mut s, "component.update_links", json!({}));
        run(&mut part, "parameters.change", json!({"name": "hx", "expression": "20 mm"}));
        run(&mut part, "file.save", json!({}));
        let update = run(&mut s, "component.update_links", json!({}));
        assert!(update["warnings"].to_string().contains("OnPlate refers to a linked face by its place in the file"), "{update}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two arms jointed top face to bottom face, both occurrences of one linked arm design: when
    /// the arm is made thicker, its holes moved or it is made longer, Update Links brings the
    /// change in and every joint type re-solves onto the moved faces, edges and corners, as it
    /// does inside one design (`jointed_arms_stay_together_as_the_arm_changes`).
    #[test]
    fn jointed_linked_arms_stay_together_through_update_links() {
        use crate::cmd::joints::face_tests::{ARM_EDITS, ARM_FORMS, arm_pairs, arm_part, arm_size, arms_apart, joint_arms};
        let dir = std::env::temp_dir().join(format!("solidcraft-link-arms-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("arm.solidcraft");
        let mut apart = Vec::new();
        for form in ARM_FORMS {
            let mut part = Session::default();
            arm_part(&mut part);
            run(&mut part, "file.save", json!({"path": path}));
            let mut s = Session::default();
            let first = run(&mut s, "component.insert_design", json!({"path": path, "name": "Arm"}))["occurrence"].as_u64().unwrap();
            let pairs = arm_pairs(&mut s, first);
            joint_arms(&mut s, form, &pairs);
            apart.extend(arms_apart(&mut s, "as made", form, &pairs, arm_size(&[])));
            for (i, (name, value)) in ARM_EDITS.into_iter().enumerate() {
                run(&mut part, "parameters.change", json!({"name": name, "expression": format!("{value} mm")}));
                run(&mut part, "file.save", json!({}));
                let update = run(&mut s, "component.update_links", json!({}));
                assert_eq!(update["updated"], json!(["Arm"]), "{form} {name}: {update}");
                assert_eq!(update["warnings"], json!([]), "{form} {name}: {update}");
                apart.extend(arms_apart(&mut s, &format!("{name} = {value}"), form, &pairs, arm_size(&ARM_EDITS[..=i])));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(apart.is_empty(), "{} joints apart:\n{}", apart.len(), apart.join("\n"));
    }

    /// A joint made on a link that kept no face names (an older design) names the faces by their
    /// place in the file: Update Links says it can't vouch for it, and keeps the names from then on.
    #[test]
    fn update_links_warns_about_joints_on_faces_named_by_their_place() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-numbered-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plate.solidcraft");
        let mut part = plate(&path);
        let mut s = pinned(&path, true);
        let feature = s.doc.links.values().next().unwrap().feature;
        assert!(s.doc.feature(feature).unwrap().link_faces.is_empty());
        // An unchanged part keeps the bodies; the names come in quietly.
        assert_eq!(run(&mut s, "component.update_links", json!({}))["unchanged"], json!(["Plate"]));
        assert!(!s.doc.feature(feature).unwrap().link_faces.is_empty());
        run(&mut part, "parameters.change", json!({"name": "hx", "expression": "20 mm"}));
        run(&mut part, "file.save", json!({}));
        let update = run(&mut s, "component.update_links", json!({}));
        assert!(update["warnings"].to_string().contains("joint PinInHole refers to faces of Plate by their place"), "{update}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A design someone sends may name a linked file on another computer (`\\host\share\…`) or a
    /// device. On Windows, reading it or only asking whether it exists connects to that computer
    /// and may send it the user's sign-in. Update Links and List Links judge the stored path from
    /// its text and touch nothing: List Links reports it unknown with a reason, Update Links
    /// refuses with the server's name, and nothing in the design changes.
    #[test]
    fn links_to_network_locations_or_devices_touch_nothing_until_allowed() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-network-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("parts")).unwrap();
        let part = dir.join("parts").join("plate.solidcraft");
        save_box(&part, 30.0);
        let case = dir.join("case.solidcraft");
        let mut a = Session::default();
        let comp = run(&mut a, "component.insert_design", json!({"path": part}))["component"].as_u64().unwrap();
        run(&mut a, "file.save", json!({"path": case}));
        let feature = a.doc.links[&comp].feature;
        // On Unix these names are plain files beside the design, so a check that was skipped would
        // find them: the refusal below comes from the text alone.
        let crafted = [r"\\evil.example\share\plate.solidcraft", "//evil.example/share/plate.solidcraft", r"\\?\UNC\evil.example\share\p.solidcraft"];
        if cfg!(unix) {
            std::fs::copy(&part, dir.join(crafted[0])).unwrap();
        }
        let devices = [r"\\.\pipe\plate.solidcraft", r"\\.\COM1", "parts/NUL.solidcraft", "parts/com1.solidcraft", r"parts\CON.part.solidcraft"];
        std::fs::copy(&part, dir.join("parts").join("NUL.solidcraft")).unwrap();
        let before = volume(&mut a);
        for link in crafted.iter().chain(&devices) {
            a.doc_mut().links.insert(comp, DesignLink { path: link.to_string(), feature, ..Default::default() });
            let calls = solidcraft_io::vfs::file_calls();
            let listed = run(&mut a, "component.links", json!({}));
            let entry = &listed["links"][0];
            assert!(entry["found"].is_null() && entry["reason"].is_string(), "{link}: {listed}");
            let err = a.execute("component.update_links", &json!({})).unwrap_err().to_string();
            assert_eq!(solidcraft_io::vfs::file_calls(), calls, "{link}: a file call was made");
            if devices.contains(link) {
                assert!(entry["host"].is_null() && err.contains("names a device"), "{link}: {listed} {err}");
            } else {
                assert_eq!(entry["host"], "evil.example", "{link}: {listed}");
                assert!(err.contains(r"network location \\evil.example"), "{link}: {err}");
            }
            assert_eq!(volume(&mut a), before, "{link}: the design changed");
        }
        // Allowed (Allow once, a preference, …), the same link is read as any other.
        #[cfg(unix)]
        {
            a.doc_mut().links.insert(comp, DesignLink { path: crafted[0].to_string(), feature, ..Default::default() });
            solidcraft_io::vfs::allowing_hosts(&["EVIL.example".to_string()], || {
                let listed = run(&mut a, "component.links", json!({}));
                assert_eq!(listed["links"][0]["found"], true, "{listed}");
                assert_eq!(run(&mut a, "component.update_links", json!({}))["unchanged"], json!(["plate"]));
            });
            assert!(run(&mut a, "component.links", json!({}))["links"][0]["found"].is_null(), "allowed for that action only");
        }
        // A local link, relative or absolute, is found and read as before.
        for local in ["parts/plate.solidcraft".to_string(), part.to_string_lossy().to_string()] {
            a.doc_mut().links.insert(comp, DesignLink { path: local.clone(), feature, ..Default::default() });
            assert_eq!(run(&mut a, "component.links", json!({}))["links"][0]["found"], true, "{local}");
            assert_eq!(run(&mut a, "component.update_links", json!({}))["unchanged"], json!(["plate"]), "{local}");
        }
        // Changing a link to a network path is refused before normalization or file access.
        for command in ["component.relink", "component.replace_with_link"] {
            for path in crafted {
                let calls = solidcraft_io::vfs::file_calls();
                let err = a.execute(command, &json!({"component": comp, "path": path})).unwrap_err().to_string();
                assert!(err.contains("network location"), "{command} {path}: {err}");
                assert_eq!(solidcraft_io::vfs::file_calls(), calls);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every place that reaches a file through a link path goes through the design-path rule
    /// (`vfs::check_design_path` / `read_design_path` / `design_path_is_file` / `link_refusal`):
    /// no plain file call on a link's path in the link commands, a drawing's source path judged by the
    /// rule before `same_file` canonicalises it, and the font file a design's text names is checked
    /// before it is read.
    #[test]
    fn every_link_path_goes_through_the_design_path_rule() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let code = |file: &str| {
            // Windows Git checkouts can use CRLF. Locate the test module in either
            // representation, rather than mistaking its fixture file calls for product code.
            let text = std::fs::read_to_string(root.join(file)).unwrap().replace("\r\n", "\n");
            // The code before its test module.
            text.split("\n#[cfg(test)]\n#[allow(clippy::unwrap_used").next().unwrap_or("").to_string()
        };
        for file in ["src/cmd/component_link.rs", "src/cmd/component_extract.rs", "src/cmd/component_link_tree.rs"] {
            let text = code(file);
            for raw in [
                "vfs::read(",
                "vfs::read_to_string(",
                "vfs::is_file(",
                "vfs::exists(",
                "vfs::len(",
                "std::fs::read",
                "std::fs::metadata",
                ".is_file()",
                ".exists()",
                ".metadata()",
            ] {
                assert!(!text.contains(raw), "{file}: `{raw}` on a link's path must go through vfs::check_design_path");
            }
            // Relink canonicalises the path it is given, after the rule.
            if let Some(at) = text.find("canonicalize") {
                let rule = text[..at].rfind("link_refused(s.path.as_deref(), given)").unwrap_or(usize::MAX);
                assert!(rule < at, "{file}: canonicalize before check_design_path");
            }
        }
        // A drawing's source path: the rule judges its text before `same_file` canonicalises it (a network touch).
        let drawing = code("src/cmd/drawing.rs");
        let source = &drawing[drawing.find("fn linked_source(").unwrap()..];
        let rule = source.find("check_design_path(given").expect("linked_source goes through the design-path rule");
        assert!(rule < source.find("same_file(").unwrap(), "src/cmd/drawing.rs: same_file before check_design_path");
        let fonts = std::fs::read_to_string(root.join("../sketch/src/fonts.rs")).unwrap();
        let (check, read) = (fonts.find("FILE_CHECK.get()").unwrap(), fonts.find("read_font(&path)").unwrap());
        assert!(check < read, "a font file named by a design is checked before it is read");
        let io = std::fs::read_to_string(root.join("../io/src/vfs.rs")).unwrap();
        assert!(io.contains("set_font_file_check(|p| check_font_path("), "the font check is the design-path rule");
    }

    /// A one-face sheet at z = 0.15 bounded by spline edges lying on the plane z = 0, written
    /// without pcurves: its edges are 0.15 mm off their face and read with tolerances of 0.45 mm.
    /// An importer plugin's design carries its geometry as an Import feature labelled with the file it
    /// came from (`part.FCStd`) holding STEP. Linking it must read that STEP as STEP, as File > Open
    /// does, not hand it to the FreeCAD reader because of the label.
    #[test]
    fn a_design_an_importer_wrote_from_a_freecad_file_links_its_step_geometry() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-importer-fcstd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 5, "body_name": "Block"}));
        let step_file = dir.join("block.step");
        run(&mut part, "file.export", json!({"path": step_file}));
        let step = std::fs::read(&step_file).unwrap();
        let mut kind = solidcraft_io::step_import_feature(&step, "block.step").unwrap().kind;
        if let FeatureKind::Import { file, .. } = &mut kind {
            *file = "part.FCStd".into();
        }
        let mut doc = Document::default();
        doc.add_feature(kind, None).unwrap();
        let bytes = solidcraft_io::write_design(&doc).unwrap();
        for name in ["part.FCStd", "part.fcstd", "part.3dm"] {
            let source = Source::File(dir.join(name));
            let ((_, feature, ..), _, _) =
                design_bodies(&source, &bytes, None, Default::default(), false, false).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(feature.body_names.len(), 1, "{name}");
        }
        assert_eq!(step_label("/a/part.FCStd"), "/a/part.step");
        assert_eq!(step_label("/a/part.sc"), "/a/part.sc");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn loose_sheet_step() -> String {
        let mut t = String::from(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','hand','');\n\
             FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n\
             #10=PLANE('',#13);\n#11=CARTESIAN_POINT('',(0.,0.,0.));\n#12=DIRECTION('',(0.,0.,1.));\n\
             #14=DIRECTION('',(1.,0.,0.));\n#13=AXIS2_PLACEMENT_3D('',#11,#12,#14);\n",
        );
        let corners = [(0, 0), (30, 0), (30, 30), (0, 30)];
        for (k, &(x, y)) in corners.iter().enumerate() {
            let (nx, ny) = corners[(k + 1) % 4];
            t += &format!("#{}=CARTESIAN_POINT('',({x}.,{y}.,0.15));\n#{}=VERTEX_POINT('',#{});\n", 200 + k, 210 + k, 200 + k);
            for m in 0..4 {
                let f = m as f64 / 3.0;
                let (px, py) = (x as f64 + (nx - x) as f64 * f, y as f64 + (ny - y) as f64 * f);
                t += &format!("#{}=CARTESIAN_POINT('',({px:?},{py:?},0.15));\n", 300 + k * 4 + m);
            }
            let points: Vec<String> = (0..4).map(|m| format!("#{}", 300 + k * 4 + m)).collect();
            t += &format!("#{}=B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);\n", 400 + k, points.join(","));
            t += &format!(
                "#{}=EDGE_CURVE('',#{},#{},#{},.T.);\n#{}=ORIENTED_EDGE('',*,*,#{},.T.);\n",
                500 + k,
                210 + k,
                210 + (k + 1) % 4,
                400 + k,
                510 + k,
                500 + k
            );
        }
        t += "#520=EDGE_LOOP('',(#510,#511,#512,#513));\n#521=FACE_OUTER_BOUND('',#520,.T.);\n#522=ADVANCED_FACE('',(#521),#10,.T.);\n\
              #530=OPEN_SHELL('',(#522));\n#531=SHELL_BASED_SURFACE_MODEL('Sheet',(#530));\n\
              #532=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#531),#540);\n\
              #540=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#541))GLOBAL_UNIT_ASSIGNED_CONTEXT((#542,#543))REPRESENTATION_CONTEXT('',''));\n\
              #541=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),#542,'','');\n#542=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n\
              #543=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\nENDSEC;\nEND-ISO-10303-21;\n";
        t
    }

    /// A 30 × 25 × 20 block with a blind Ø10 bore running diagonally in plan at z = 6, and an
    /// obround slot (8 mm half-length, 4 wide) cut 16 mm towards the bore from a plane beside it
    /// whose axes are tilted 45° about the bore's axis: closed, 15 faces.
    fn bored_and_slotted_block(s: &mut Session) {
        let k = std::f64::consts::FRAC_1_SQRT_2;
        run(s, "solid.box", json!({"length": 30, "width": 25, "height": 20, "name": "Block", "body_name": "Block"}));
        let base = [15.0 - 40.0 * k, 12.5 + 40.0 * k, 6.0];
        run(s, "solid.cylinder", json!({"diameter": 10, "height": 41, "base": base, "axis": [k, -k, 0.0], "operation": "cut", "name": "Bore"}));
        let point = |id: &str, x: f64, y: f64| json!({"fixed": true, "id": id, "pos": [x, y]});
        let plane =
            json!({"type": "custom", "plane": {"origin": [15.0 + 12.0 * k, 12.5 + 8.0 * k, 7.5], "x_dir": [0.5, -0.5, -k], "y_dir": [0.5, -0.5, k]}});
        let feature = json!({
            "id": 100, "name": "SlotSketch", "type": "sketch", "suppressed": false, "plane": plane,
            "sketch": {
                "constraints": [], "counters": {"a": 2, "l": 2, "p": 5},
                "points": [point("origin", 0.0, 0.0), point("p1", -8.0, -2.0), point("p2", 8.0, -2.0), point("p3", 8.0, 2.0), point("a1.center", 8.0, 0.0), point("p5", -8.0, 2.0), point("a2.center", -8.0, 0.0)],
                "curves": [
                    {"a": 1, "b": 2, "construction": false, "id": "l1", "type": "line"},
                    {"a": 2, "b": 3, "c": 4, "construction": false, "id": "a1", "type": "arc"},
                    {"a": 3, "b": 5, "construction": false, "id": "l2", "type": "line"},
                    {"a": 5, "b": 1, "c": 6, "construction": false, "id": "a2", "type": "arc"}
                ]
            }
        });
        run(s, "timeline.add", json!({"feature": feature}));
        let cut = json!({
            "id": 101, "name": "Slot", "type": "extrude", "suppressed": false, "sketch": 100, "operation": "cut", "profiles": {"type": "all"},
            "extent": {"convention": "total_distance", "direction": "positive", "distance": "16 mm"}
        });
        run(s, "timeline.add", json!({"feature": cut}));
    }

    /// Each body of a design measured: (name, kernel faces, closed, volume).
    fn bodies(s: &mut Session) -> Vec<(String, u64, bool, Option<f64>)> {
        let m = run(s, "inspect.measure", json!({}));
        m["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| (b["name"].as_str().unwrap().to_string(), b["kernel"]["faces"].as_u64().unwrap(), b["closed"] == true, b["volume_mm3"].as_f64()))
            .collect()
    }

    /// Insert Design brings a design's bodies in through STEP, and a STEP file stated one
    /// accuracy for all its bodies: the loosest. A closed block beside a sheet whose edges carry
    /// 0.45 mm tolerances was read back at 0.45 mm, and at that tolerance a face of its bore
    /// failed, so the block came back open (14 faces, no volume). Each body is now written with
    /// its own accuracy, and the block comes back as the design holds it.
    #[test]
    fn insert_design_reads_each_body_at_its_own_accuracy_beside_a_loose_sheet() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-accuracy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (sheet, part) = (dir.join("sheet.step"), dir.join("part.solidcraft"));
        std::fs::write(&sheet, loose_sheet_step()).unwrap();
        let mut own = Session::default();
        bored_and_slotted_block(&mut own);
        run(&mut own, "file.insert_step", json!({"path": sheet}));
        run(&mut own, "file.save", json!({"path": part}));
        let held = bodies(&mut own);
        let block = held.iter().find(|b| b.0 == "Block").cloned().unwrap();
        assert!(block.2 && block.1 == 15, "the block the design holds: {held:?}");
        assert!(held.iter().any(|b| b.0 == "Sheet" && !b.2), "the sheet is open: {held:?}");
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": part}));
        let linked = bodies(&mut s);
        let closed: Vec<_> = linked.iter().filter(|b| b.2).collect();
        assert_eq!(closed.len(), 1, "{linked:?}");
        assert_eq!(closed[0].1, block.1, "{linked:?}");
        let (a, b) = (closed[0].3.unwrap(), block.3.unwrap());
        assert!((a - b).abs() < 1e-6 * b, "volume {a} vs {b}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An ASCII STL of a closed tetrahedron, 10 mm along each axis.
    pub(super) fn tetra_stl() -> &'static str {
        "solid t\n\
         facet normal 0 0 0\nouter loop\nvertex 0 0 0\nvertex 0 10 0\nvertex 10 0 0\nendloop\nendfacet\n\
         facet normal 0 0 0\nouter loop\nvertex 0 0 0\nvertex 10 0 0\nvertex 0 0 10\nendloop\nendfacet\n\
         facet normal 0 0 0\nouter loop\nvertex 0 0 0\nvertex 0 0 10\nvertex 0 10 0\nendloop\nendfacet\n\
         facet normal 0 0 0\nouter loop\nvertex 10 0 0\nvertex 0 10 0\nvertex 0 0 10\nendloop\nendfacet\n\
         endsolid t\n"
    }

    /// #20050: Insert Design brings a design's mesh bodies (a KiCad board's parts) with its
    /// solids, in the linked component, and Update Links follows them when the design gains or
    /// loses them, also for a link that holds none yet with the file unchanged.
    #[test]
    fn a_linked_design_brings_its_mesh_bodies_and_update_links_follows_them() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-meshes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (part, stl) = (dir.join("board.solidcraft"), dir.join("Chip.stl"));
        std::fs::write(&stl, tetra_stl()).unwrap();
        let meshes = |s: &Session| -> Vec<String> { s.model.state().bodies.iter().filter(|b| b.body.is_mesh()).map(|b| b.name.clone()).collect() };
        let save_board = |with_mesh: bool| {
            let mut board = Session::default();
            run(&mut board, "solid.box", json!({"length": 10, "width": 20, "height": 2, "body_name": "Board"}));
            if with_mesh {
                run(&mut board, "file.insert_mesh", json!({"path": stl}));
            }
            run(&mut board, "file.save", json!({"path": part}));
            meshes(&board)
        };
        let chip = save_board(true);
        assert_eq!(chip.len(), 1, "{chip:?}");
        // Inserted, the design's mesh body comes in with its solid, in the linked component.
        let mut a = Session::default();
        let inserted = run(&mut a, "component.insert_design", json!({"path": part}));
        assert_eq!(meshes(&a), chip, "{inserted}");
        assert!(inserted["bodies"].as_array().unwrap().contains(&json!(chip[0])), "{inserted}");
        assert!(!inserted["warnings"].to_string().contains("not linked"), "{inserted}");
        let comp = inserted["component"].as_u64().unwrap();
        let st = a.model.state();
        assert!(st.bodies.iter().all(|b| a.doc.model_body_component(b) == comp), "every body is in the linked component");
        assert_eq!(run(&mut a, "component.update_links", json!({}))["unchanged"], json!(["board"]));
        // The design loses its mesh body, then gets it back: Update Links follows both.
        save_board(false);
        assert_eq!(run(&mut a, "component.update_links", json!({}))["updated"], json!(["board"]));
        assert!(meshes(&a).is_empty(), "{:?}", meshes(&a));
        save_board(true);
        assert_eq!(run(&mut a, "component.update_links", json!({}))["updated"], json!(["board"]));
        assert_eq!(meshes(&a), chip);
        // A link that holds no meshes yet (made before they were linked) gets them from the
        // unchanged file: what was read before is no answer for it.
        let held = link_mesh_feature(&a, comp, &a.doc.links[&comp]).map(|(id, _)| id).unwrap();
        a.doc_mut().delete_feature(held).unwrap();
        a.refresh();
        assert!(meshes(&a).is_empty());
        assert_eq!(run(&mut a, "component.update_links", json!({}))["updated"], json!(["board"]));
        assert_eq!(meshes(&a), chip);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn linked_meshes_keep_their_indexed_vertices_and_placement() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("part.sc");
        let stl = dir.path().join("Chip.stl");
        std::fs::write(&stl, tetra_stl()).unwrap();

        let mut source = Session::default();
        run(&mut source, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
        run(&mut source, "file.insert_mesh", json!({"path": stl}));
        run(&mut source, "occurrence.copy", json!({"component": "Chip", "translate": [30, 0, 0]}));
        run(&mut source, "file.save", json!({"path": part}));

        let mut assembly = Session::default();
        let inserted = run(&mut assembly, "component.insert_design", json!({"path": part}));
        let comp = inserted["component"].as_u64().unwrap();
        let held = link_meshes(&assembly, comp, &assembly.doc.links[&comp]);
        assert_eq!(held.len(), 2);
        for mesh in held {
            assert_eq!(mesh.positions.len(), 12, "a tetrahedron has four indexed vertices");
            assert_eq!(mesh.triangles.len(), 12, "a tetrahedron has four triangles");
            assert!(mesh.corner_normals.is_empty(), "the STL has no authored corner normals");
        }
        let mut starts: Vec<_> = held.iter().map(|mesh| mesh.positions.iter().step_by(3).copied().fold(f64::INFINITY, f64::min)).collect();
        starts.sort_by(f64::total_cmp);
        assert_eq!(starts, [0., 30.]);
    }

    /// A mesh the user moved into a linked component is the user's, not the link's: Update Links
    /// leaves it as it was, both when the design still has no mesh bodies and when it gains or
    /// later drops one (#31094).
    #[test]
    fn update_links_keeps_a_mesh_the_user_moved_into_a_linked_component() {
        let dir = tempfile::tempdir().unwrap();
        let (part, handle_stl, chip_stl) = (dir.path().join("door.sc"), dir.path().join("Handle.stl"), dir.path().join("Chip.stl"));
        std::fs::write(&handle_stl, tetra_stl()).unwrap();
        std::fs::write(&chip_stl, tetra_stl().replace("10", "20")).unwrap();
        let save_door = |length: f64, with_mesh: bool| {
            let mut door = Session::default();
            run(&mut door, "solid.box", json!({"length": length, "width": 20, "height": 2, "body_name": "Door"}));
            if with_mesh {
                run(&mut door, "file.insert_mesh", json!({"path": chip_stl}));
            }
            run(&mut door, "file.save", json!({"path": part}));
        };
        let held = |s: &Session, id: u64| s.doc.feature(id).map(|f| (f.component, serde_json::to_value(&f.kind).unwrap()));

        save_door(10.0, false);
        let mut a = Session::default();
        let comp = run(&mut a, "component.insert_design", json!({"path": part}))["component"].as_u64().unwrap();
        let handle = run(&mut a, "file.insert_mesh", json!({"path": handle_stl}))["feature"].as_u64().unwrap();
        run(&mut a, "component.move_features", json!({"features": [handle], "component": comp}));
        let before = held(&a, handle);
        assert_eq!(before.as_ref().map(|(c, _)| *c), Some(comp), "the handle is in the linked component");

        // Case 1: linked design still has no mesh bodies -> user's Handle stays untouched.
        save_door(12.0, false);
        let r = run(&mut a, "component.update_links", json!({}));
        assert_eq!(r["updated"], json!(["door"]), "{r}");
        assert_eq!(held(&a, handle), before, "user mesh must survive update when design has no meshes");

        // Case 2: linked design gains Chip.stl -> Handle stays untouched AND Chip arrives in its own feature.
        save_door(12.0, true);
        let r = run(&mut a, "component.update_links", json!({}));
        assert_eq!(r["updated"], json!(["door"]), "{r}");
        assert_eq!(held(&a, handle), before, "user mesh must not be overwritten when design gains a mesh");
        let comp_meshes: Vec<_> =
            a.doc.features.iter().filter(|f| f.component == comp && matches!(f.kind, FeatureKind::MeshImport { .. })).map(|f| f.id).collect();
        assert_eq!(comp_meshes.len(), 2, "expected user mesh and link mesh in component: {comp_meshes:?}");
        assert_eq!(a.model.state().bodies.iter().filter(|b| b.body.is_mesh()).count(), 2);

        // Case 3: linked design drops Chip.stl -> only the link's MeshImport is deleted; Handle stays.
        save_door(14.0, false);
        let r = run(&mut a, "component.update_links", json!({}));
        assert_eq!(r["updated"], json!(["door"]), "{r}");
        assert_eq!(held(&a, handle), before, "user mesh must survive when design drops its own mesh");
        assert_eq!(a.model.state().bodies.iter().filter(|b| b.body.is_mesh()).count(), 1);
    }

    /// Relinking to a renamed design updates the link's MeshImport file name so save/open and
    /// subsequent updates still recognize it without touching a user-moved mesh (#31094).
    #[test]
    fn relink_and_save_keep_user_mesh_and_follow_renamed_source_meshes() {
        let dir = tempfile::tempdir().unwrap();
        let (v1, v2, handle_stl, chip_stl) =
            (dir.path().join("door_v1.sc"), dir.path().join("door_v2.sc"), dir.path().join("Handle.stl"), dir.path().join("Chip.stl"));
        std::fs::write(&handle_stl, tetra_stl()).unwrap();
        std::fs::write(&chip_stl, tetra_stl().replace("10", "20")).unwrap();
        let save_door = |path: &std::path::Path, length: f64, with_mesh: bool| {
            let mut door = Session::default();
            run(&mut door, "solid.box", json!({"length": length, "width": 20, "height": 2, "body_name": "Door"}));
            if with_mesh {
                run(&mut door, "file.insert_mesh", json!({"path": chip_stl}));
            }
            run(&mut door, "file.save", json!({"path": path}));
        };
        save_door(&v1, 10.0, true);
        save_door(&v2, 15.0, true);

        let mut a = Session::default();
        let inserted = run(&mut a, "component.insert_design", json!({"path": v1}));
        let comp = inserted["component"].as_u64().unwrap();
        let handle = run(&mut a, "file.insert_mesh", json!({"path": handle_stl}))["feature"].as_u64().unwrap();
        run(&mut a, "component.move_features", json!({"features": [handle], "component": comp}));
        let before_handle = a.doc.feature(handle).map(|f| (f.component, serde_json::to_value(&f.kind).unwrap()));

        run(&mut a, "component.relink", json!({"component": comp, "path": v2}));
        assert_eq!(a.doc.feature(handle).map(|f| (f.component, serde_json::to_value(&f.kind).unwrap())), before_handle);
        let link_mesh_id = mesh_feature_of(&a.doc, comp, &a.doc.links[&comp]).expect("link mesh should follow renamed v2 file");
        assert_ne!(link_mesh_id, handle);

        let mut stripped = std::borrow::Cow::Borrowed(a.doc.as_ref());
        leave_out_linked_bodies(&mut stripped, &a.doc, None);
        let FeatureKind::MeshImport { meshes: stripped_handle, .. } = &stripped.feature(handle).unwrap().kind else { panic!() };
        assert!(!stripped_handle.is_empty(), "user mesh must not be stripped on save");
        let FeatureKind::MeshImport { meshes: stripped_link, .. } = &stripped.feature(link_mesh_id).unwrap().kind else { panic!() };
        assert!(stripped_link.is_empty(), "link mesh should be stripped on save");

        save_door(&v2, 16.0, false);
        let r = run(&mut a, "component.update_links", json!({}));
        assert_eq!(r["updated"], json!(["door_v1"]), "{r}");
        assert!(a.doc.feature(link_mesh_id).is_none(), "link mesh should be deleted when v2 drops its mesh");
        assert_eq!(a.doc.feature(handle).map(|f| (f.component, serde_json::to_value(&f.kind).unwrap())), before_handle);

        // Legacy relinked file: `link.path` points to v2, while `MeshImport.file` still holds v1.
        save_door(&v2, 17.0, true);
        run(&mut a, "component.update_links", json!({}));
        let repaired_id = mesh_feature_of(&a.doc, comp, &a.doc.links[&comp]).unwrap();
        if let Some(FeatureKind::MeshImport { file, .. }) = a.doc_mut().feature_mut(repaired_id).map(|f| &mut f.kind) {
            *file = v1.display().to_string();
        }
        save_door(&v2, 18.0, false);
        run(&mut a, "component.update_links", json!({}));
        assert!(a.doc.feature(repaired_id).is_none(), "legacy stale-named link mesh should be found and deleted");
        assert_eq!(a.doc.feature(handle).map(|f| (f.component, serde_json::to_value(&f.kind).unwrap())), before_handle);

        // Session-only `insert_design` (empty `link.path`) followed by `component.relink` replaces
        // the session link's own MeshImport while keeping a user-moved mesh untouched.
        let mut src = Session::default();
        run(&mut src, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Part"}));
        run(&mut src, "file.insert_mesh", json!({"path": chip_stl}));
        let mut host = Session::default();
        let ins = run(&mut host, "component.insert_design", json!({"document": serde_json::to_string(&*src.doc).unwrap(), "name": "Inline"}));
        let inline_comp = ins["component"].as_u64().unwrap();
        let inline_mesh = mesh_feature_of(&host.doc, inline_comp, &host.doc.links[&inline_comp]).expect("session link mesh should be found");
        let host_handle = run(&mut host, "file.insert_mesh", json!({"path": handle_stl}))["feature"].as_u64().unwrap();
        run(&mut host, "component.move_features", json!({"features": [host_handle], "component": inline_comp}));
        let before_host_handle = host.doc.feature(host_handle).map(|f| (f.component, serde_json::to_value(&f.kind).unwrap()));

        save_door(&v2, 19.0, false);
        run(&mut host, "component.relink", json!({"component": inline_comp, "path": v2}));
        assert!(host.doc.feature(inline_mesh).is_none(), "session link mesh should be removed on relink to meshless file");
        assert_eq!(host.doc.feature(host_handle).map(|f| (f.component, serde_json::to_value(&f.kind).unwrap())), before_host_handle);
    }

    /// A design saved by 0.62.0 after relinking `a.sc` -> `b.sc` with identical meshes kept
    /// `MeshImport.file` as `a.sc`. Update Links must still find and reuse/repair or remove that
    /// feature so `b.sc` never gains a duplicate MeshImport (#31094).
    #[test]
    fn update_links_keeps_one_mesh_import_for_0_62_relinked_design() {
        let dir = tempfile::tempdir().unwrap();
        let (a_sc, b_sc, chip_stl, chip2_stl, handle_stl) = (
            dir.path().join("a.sc"),
            dir.path().join("b.sc"),
            dir.path().join("Chip.stl"),
            dir.path().join("Chip2.stl"),
            dir.path().join("Handle.stl"),
        );
        std::fs::write(&chip_stl, tetra_stl().replace("10", "20")).unwrap();
        std::fs::write(&chip2_stl, tetra_stl().replace("10", "30")).unwrap();
        std::fs::write(&handle_stl, tetra_stl()).unwrap();
        let save_design = |path: &std::path::Path, length: f64, mesh: Option<&std::path::Path>| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": length, "width": 20, "height": 2, "body_name": "Door"}));
            if let Some(mesh) = mesh {
                run(&mut s, "file.insert_mesh", json!({"path": mesh}));
            }
            run(&mut s, "file.save", json!({"path": path}));
        };
        let comp_mesh_ids = |s: &Session, comp: u64| -> Vec<u64> {
            s.doc.features.iter().filter(|f| f.component == comp && matches!(f.kind, FeatureKind::MeshImport { .. })).map(|f| f.id).collect()
        };

        save_design(&a_sc, 10.0, Some(&chip_stl));
        save_design(&b_sc, 12.0, Some(&chip_stl));

        let mut assembly = Session::default();
        let comp = run(&mut assembly, "component.insert_design", json!({"path": a_sc}))["component"].as_u64().unwrap();
        run(&mut assembly, "component.relink", json!({"component": comp, "path": b_sc}));
        let link_mesh_id = mesh_feature_of(&assembly.doc, comp, &assembly.doc.links[&comp]).unwrap();

        // Simulate a 0.62.0 save: `link.path` is `b.sc`, while `MeshImport.file` stayed `a.sc`.
        let set_stale_file = |s: &mut Session| {
            if let Some(FeatureKind::MeshImport { file, .. }) = s.doc_mut().feature_mut(link_mesh_id).map(|f| &mut f.kind) {
                *file = a_sc.display().to_string();
            }
        };
        set_stale_file(&mut assembly);

        // 1. Update with unchanged meshes repairs `file` to `b.sc` and keeps a single MeshImport.
        save_design(&b_sc, 14.0, Some(&chip_stl));
        run(&mut assembly, "component.update_links", json!({}));
        assert_eq!(comp_mesh_ids(&assembly, comp), vec![link_mesh_id]);
        let FeatureKind::MeshImport { file, .. } = &assembly.doc.feature(link_mesh_id).unwrap().kind else { panic!() };
        assert_eq!(file_name_str(file), Some("b.sc"));

        // 2. Update with changed meshes replaces the same MeshImport without duplicating it.
        set_stale_file(&mut assembly);
        save_design(&b_sc, 16.0, Some(&chip2_stl));
        run(&mut assembly, "component.update_links", json!({}));
        assert_eq!(comp_mesh_ids(&assembly, comp), vec![link_mesh_id]);
        let FeatureKind::MeshImport { file, .. } = &assembly.doc.feature(link_mesh_id).unwrap().kind else { panic!() };
        assert_eq!(file_name_str(file), Some("b.sc"));

        // 3. Update when `b.sc` drops its mesh deletes the legacy link MeshImport while keeping a user mesh.
        set_stale_file(&mut assembly);
        let handle = run(&mut assembly, "file.insert_mesh", json!({"path": handle_stl}))["feature"].as_u64().unwrap();
        run(&mut assembly, "component.move_features", json!({"features": [handle], "component": comp}));
        save_design(&b_sc, 18.0, None);
        run(&mut assembly, "component.update_links", json!({}));
        assert_eq!(comp_mesh_ids(&assembly, comp), vec![handle]);
    }

    /// A link's Mesh Import names the design's file alone, as every other mesh import does, not
    /// the whole path it was read from: a design saved on one computer names no folder of it.
    /// Relinking and Update Links keep it so, and a feature saved with a whole path takes the name
    /// at the next Update Links (#35923).
    #[test]
    fn a_link_mesh_import_names_the_design_file_alone() {
        let dir = tempfile::tempdir().unwrap();
        let parts = dir.path().join("parts");
        std::fs::create_dir(&parts).unwrap();
        let (a_sc, a2_sc, chip_stl, assembly_sc) =
            (parts.join("a.sc"), parts.join("a2.sc"), dir.path().join("Chip.stl"), dir.path().join("assembly.sc"));
        std::fs::write(&chip_stl, tetra_stl()).unwrap();
        let save_design = |path: &std::path::Path, length: f64| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": length, "width": 20, "height": 2, "body_name": "Door"}));
            run(&mut s, "file.insert_mesh", json!({"path": chip_stl}));
            run(&mut s, "file.save", json!({"path": path}));
        };
        let mesh_file = |s: &Session, comp: u64| -> String {
            let id = mesh_feature_of(&s.doc, comp, &s.doc.links[&comp]).expect("the link keeps its meshes");
            let FeatureKind::MeshImport { file, .. } = &s.doc.feature(id).unwrap().kind else { panic!() };
            file.clone()
        };
        save_design(&a_sc, 10.0);
        save_design(&a2_sc, 12.0);

        let mut assembly = Session::default();
        let comp = run(&mut assembly, "component.insert_design", json!({"path": a_sc}))["component"].as_u64().unwrap();
        assert_eq!(mesh_file(&assembly, comp), "a.sc");
        run(&mut assembly, "component.relink", json!({"component": comp, "path": a2_sc}));
        assert_eq!(mesh_file(&assembly, comp), "a2.sc");

        // As a design saved before kept it: the whole path. Update Links gives it the name.
        let id = mesh_feature_of(&assembly.doc, comp, &assembly.doc.links[&comp]).unwrap();
        if let Some(FeatureKind::MeshImport { file, .. }) = assembly.doc_mut().feature_mut(id).map(|f| &mut f.kind) {
            *file = a2_sc.display().to_string();
        }
        save_design(&a2_sc, 14.0);
        run(&mut assembly, "component.update_links", json!({}));
        assert_eq!(mesh_file(&assembly, comp), "a2.sc");

        // The design unchanged: Update Links keeps the bodies and meshes it holds, and still the name.
        if let Some(FeatureKind::MeshImport { file, .. }) = assembly.doc_mut().feature_mut(id).map(|f| &mut f.kind) {
            *file = a2_sc.display().to_string();
        }
        let r = run(&mut assembly, "component.update_links", json!({}));
        assert_eq!(r["updated"], json!([]), "{r}");
        assert_eq!(mesh_file(&assembly, comp), "a2.sc");

        // Saved and opened again, it still names the file alone, and the link still finds it.
        run(&mut assembly, "file.save", json!({"path": assembly_sc}));
        let mut reopened = Session::default();
        run(&mut reopened, "doc.open", json!({"path": assembly_sc}));
        let comp = reopened.doc.links.keys().copied().next().unwrap();
        assert_eq!(mesh_file(&reopened, comp), "a2.sc");
    }

    /// Unnamed session-only `component.insert_design` (`document` without `name`) stores
    /// `"the design"` as `Import.file` and `MeshImport.file`. Relinking it to a source with or
    /// without meshes replaces or removes the link's own MeshImport while leaving a user-moved
    /// mesh untouched (#31094).
    #[test]
    fn relink_unnamed_session_link_replaces_or_removes_own_mesh_and_keeps_user_mesh() {
        let dir = tempfile::tempdir().unwrap();
        let (b_sc, chip_stl, chip2_stl, handle_stl) =
            (dir.path().join("b.sc"), dir.path().join("Chip.stl"), dir.path().join("Chip2.stl"), dir.path().join("Handle.stl"));
        std::fs::write(&chip_stl, tetra_stl().replace("10", "20")).unwrap();
        std::fs::write(&chip2_stl, tetra_stl().replace("10", "30")).unwrap();
        std::fs::write(&handle_stl, tetra_stl()).unwrap();
        let save_b = |mesh: Option<&std::path::Path>| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 2, "body_name": "Door"}));
            if let Some(mesh) = mesh {
                run(&mut s, "file.insert_mesh", json!({"path": mesh}));
            }
            run(&mut s, "file.save", json!({"path": b_sc}));
        };

        let mut src = Session::default();
        run(&mut src, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Part"}));
        run(&mut src, "file.insert_mesh", json!({"path": chip_stl}));
        let src_json = serde_json::to_string(&*src.doc).unwrap();

        // Case 1: relink unnamed session link to a file WITH meshes.
        save_b(Some(&chip2_stl));
        let mut host = Session::default();
        let comp = run(&mut host, "component.insert_design", json!({"document": &src_json}))["component"].as_u64().unwrap();
        let session_mesh = mesh_feature_of(&host.doc, comp, &host.doc.links[&comp]).expect("unnamed session link mesh should be found");
        let handle = run(&mut host, "file.insert_mesh", json!({"path": handle_stl}))["feature"].as_u64().unwrap();
        run(&mut host, "component.move_features", json!({"features": [handle], "component": comp}));
        let before_handle = host.doc.feature(handle).map(|f| (f.component, serde_json::to_value(&f.kind).unwrap()));

        run(&mut host, "component.relink", json!({"component": comp, "path": b_sc}));
        let comp_meshes: Vec<_> =
            host.doc.features.iter().filter(|f| f.component == comp && matches!(f.kind, FeatureKind::MeshImport { .. })).map(|f| f.id).collect();
        assert_eq!(comp_meshes, vec![session_mesh, handle]);
        let FeatureKind::MeshImport { file, .. } = &host.doc.feature(session_mesh).unwrap().kind else { panic!() };
        assert_eq!(file_name_str(file), Some("b.sc"));
        assert_eq!(host.doc.feature(handle).map(|f| (f.component, serde_json::to_value(&f.kind).unwrap())), before_handle);

        // Case 2: relink unnamed session link to a file WITHOUT meshes.
        save_b(None);
        let mut host2 = Session::default();
        let comp2 = run(&mut host2, "component.insert_design", json!({"document": &src_json}))["component"].as_u64().unwrap();
        let session_mesh2 = mesh_feature_of(&host2.doc, comp2, &host2.doc.links[&comp2]).expect("unnamed session link mesh should be found");
        let handle2 = run(&mut host2, "file.insert_mesh", json!({"path": handle_stl}))["feature"].as_u64().unwrap();
        run(&mut host2, "component.move_features", json!({"features": [handle2], "component": comp2}));
        let before_handle2 = host2.doc.feature(handle2).map(|f| (f.component, serde_json::to_value(&f.kind).unwrap()));

        run(&mut host2, "component.relink", json!({"component": comp2, "path": b_sc}));
        assert!(host2.doc.feature(session_mesh2).is_none(), "unnamed session link mesh should be removed on relink to meshless file");
        assert_eq!(host2.doc.feature(handle2).map(|f| (f.component, serde_json::to_value(&f.kind).unwrap())), before_handle2);
    }

    /// A joint referencing a positional tie-numbered linked face (`F<id>:link:<hash>#<k>`) must
    /// warn with the shift distance when `component.update_links` moves that face, never silently
    /// sliding onto another location.
    #[test]
    fn tie_numbered_linked_face_shift_emits_warning_with_distance() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-tie-warn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plate.solidcraft");
        let mut part = plate(&path);
        let mut s = pinned(&path, false);
        let (&comp, link) = s.doc.links.iter().next().unwrap();
        let feature = link.feature;

        // Simulate a positional tie-numbered carried face (`#2`) on the linked plate's bore wall.
        let mut carried = s.doc.feature(feature).unwrap().link_faces.to_vec();
        for body in &mut carried {
            for face in body {
                if face.contains(":side") && !face.contains('#') {
                    face.push_str("#2");
                }
            }
        }
        s.doc_mut().feature_mut(feature).unwrap().link_faces = carried.into();
        s.refresh();
        let tie_name = {
            let st = s.model.state();
            let b = st.bodies.iter().find(|b| b.feature == feature).unwrap();
            solidcraft_doc::naming::face_names(b)
                .iter()
                .find(|n| solidcraft_doc::naming::is_tie_numbered_link_face(n.as_str(), feature))
                .cloned()
                .unwrap()
        };
        if let solidcraft_doc::joints::Snap::CircleCenter { face, .. } = &mut s.doc_mut().assembly.joints[0].a.snap {
            *face = Some(tie_name);
        }
        s.refresh();

        let before = snapshot_tie_numbered_joints(&s, comp, feature);
        assert_eq!(before.len(), 1);
        assert!(before[0].before.is_some());

        // Move the hole by 30 mm (`hx: 10 mm -> -20 mm`) while keeping the same tie-numbered name.
        run(&mut part, "parameters.change", json!({"name": "hx", "expression": "-20 mm"}));
        run(&mut part, "file.save", json!({"path": path}));
        let update = run(&mut s, "component.update_links", json!({}));
        assert_eq!(update["updated"], json!(["Plate"]), "{update}");
        // Re-apply the tie-numbered carried name on the updated import and check the shift warning.
        let mut after_carried = s.doc.feature(feature).unwrap().link_faces.to_vec();
        for body in &mut after_carried {
            for face in body {
                if face.contains(":side") && !face.contains('#') {
                    face.push_str("#2");
                }
            }
        }
        s.doc_mut().feature_mut(feature).unwrap().link_faces = after_carried.into();
        s.refresh();
        let warnings = tie_numbered_joint_warnings(&s, "Plate", &before);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("joint PinInHole") && warnings[0].contains("shifted by 30.00 mm"), "{warnings:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A joint on a hashed linked face whose name the linked design now gives to a face that is
    /// not round (the joint then takes a cylinder beside that face) is warned about, not followed
    /// in silence.
    #[test]
    fn hashed_linked_face_that_is_no_longer_round_emits_warning() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-not-round-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plate.solidcraft");
        let _part = plate(&path);
        let mut s = pinned(&path, false);
        let (&comp, link) = s.doc.links.iter().next().unwrap();
        let feature = link.feature;
        let before = snapshot_linked_joints_in(&s, None, comp, feature, true);
        assert_eq!(before.len(), 1);
        assert!(!before[0].tie_numbered && before[0].before_radius.is_some_and(|r| (r - 3.0).abs() < 1e-6), "{:?}", before[0].before_radius);

        // The hole's name now on the plate's top face, as a linked design that gave it there would.
        let top = {
            let st = s.model.state();
            solidcraft_doc::joints::face_name_at(&s.doc, &st, comp, cad_values::Vec3::new(-20.0, 10.0, 5.0), false).unwrap()
        };
        if let solidcraft_doc::joints::Snap::CircleCenter { face, .. } = &mut s.doc_mut().assembly.joints[0].a.snap {
            *face = Some(top);
        }
        s.refresh();
        let warnings = tie_numbered_joint_warnings(&s, "Plate", &before);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("joint PinInHole") && warnings[0].contains("no longer round"), "{warnings:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A part holding one pin, a cylinder beside the Z axis, saved as `path`.
    fn save_pin(path: &Path) {
        let mut part = Session::default();
        run(&mut part, "solid.cylinder", json!({"base": [20, 0, 0], "radius": 2, "height": 10, "body_name": "Pin"}));
        run(&mut part, "file.save", json!({"path": path}));
    }

    /// Every body the world shows (each placement's), by name, with its volume.
    fn shown_bodies(s: &Session) -> std::collections::BTreeMap<String, f64> {
        let world = s.world_state().unwrap();
        let shown: std::collections::BTreeMap<String, f64> = world.bodies.iter().map(|b| (b.name.clone(), b.volume().unwrap_or(f64::NAN))).collect();
        assert_eq!(shown.len(), world.bodies.len(), "one body per name: {shown:?}");
        shown
    }

    /// Every feature evaluates, and no pattern leaves a body out (which it says in a warning).
    fn assert_every_copy_made(s: &Session, when: &str) {
        for f in &s.doc.features {
            let r = s.model.result(f.id).unwrap_or_else(|| panic!("{when}: `{}` has no result", f.name));
            assert!(r.error.is_none(), "{when}: `{}` failed: {:?}", f.name, r.error);
            if matches!(f.kind, FeatureKind::Pattern { .. }) {
                assert!(r.warning.is_none(), "{when}: `{}` warns: {:?}", f.name, r.warning);
            }
        }
    }

    /// The bodies `shown` holds sum to `count` pins of `pin` each.
    fn assert_pins(shown: &std::collections::BTreeMap<String, f64>, count: usize, pin: f64, when: &str) {
        assert_eq!(shown.len(), count, "{when}: {shown:?}");
        let total: f64 = shown.values().sum();
        let want = count as f64 * pin;
        assert!((total - want).abs() < 1e-5 * want, "{when}: volume {total}, want {count} x {pin}: {shown:?}");
    }

    /// Five pins about Z, then those five twice: the issue's ten pins.
    fn chained_patterns() -> [Value; 2] {
        [json!({"axis": "Z", "count": 5, "angle": "360 deg"}), json!({"axis": "Z", "count": 2, "angle": "36 deg"})]
    }

    /// The pin part linked into a new assembly with `reuse` (placed once, at the origin), then
    /// patterned there by each circular pattern of `patterns` in turn, each copying every body the
    /// world shows: the session, the linked component, the part's file, its folder and one pin's
    /// volume.
    fn patterned_pin(case: &str, patterns: &[Value]) -> (Session, u64, PathBuf, PathBuf, f64) {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-reuse-{case}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("pin.solidcraft");
        save_pin(&part);
        let mut s = Session::default();
        let inserted = run(&mut s, "component.insert_design", json!({"path": part, "reuse": true}));
        let component = inserted["component"].as_u64().unwrap();
        let pin = shown_bodies(&s).get("Pin").copied().unwrap_or_else(|| panic!("no pin: {inserted}"));
        assert!(pin > 0.0, "{pin}");
        for pattern in patterns {
            let mut p = pattern.clone();
            p["bodies"] = json!(shown_bodies(&s).into_keys().collect::<Vec<_>>());
            run(&mut s, "solid.pattern.circular", p);
        }
        assert_every_copy_made(&s, case);
        (s, component, part, dir, pin)
    }

    /// `component.insert_design` of the pin part again with `reuse`, `x` mm along X: the new
    /// placement, of the component the part is already linked to.
    fn place_pin_again(s: &mut Session, part: &Path, component: u64, x: f64) -> u64 {
        let p = json!({"path": part, "reuse": true, "parent": 0, "matrix": [1, 0, 0, x, 0, 1, 0, 0, 0, 0, 1, 0]});
        let placed = run(s, "component.insert_design", p);
        assert_eq!(placed["component"].as_u64(), Some(component), "the link is reused: {placed}");
        placed["occurrence"].as_u64().unwrap()
    }

    /// A pattern of a linked part's body keeps its copies when the part is placed again with
    /// `reuse`, and the new placement shows the part's own body only.
    #[test]
    fn reusing_a_linked_part_keeps_its_pattern_copies() {
        let (mut s, component, part, dir, pin) = patterned_pin("single", &chained_patterns()[..1]);
        let before = shown_bodies(&s);
        assert_pins(&before, 5, pin, "patterned");
        place_pin_again(&mut s, &part, component, 100.0);
        let after = shown_bodies(&s);
        assert_pins(&after, 6, pin, "placed again");
        assert!(before.keys().all(|name| after.contains_key(name)), "{before:?} -> {after:?}");
        assert_every_copy_made(&s, "placed again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The issue: a linked pin patterned five times about Z, then the five pins twice, ten pins.
    /// Placing the part again with `reuse` moves the first pattern's copies out of the part (else
    /// every placement would show them), and the second pattern, which picked them at the part's
    /// placement, no longer found them there: it left four pins out, and their copies, keeping 7
    /// bodies of 11. Now every pin stays, with no error or warning, and the new placement shows
    /// the one pin.
    #[test]
    fn reusing_a_linked_part_keeps_chained_pattern_copies() {
        let (mut s, component, part, dir, pin) = patterned_pin("chained", &chained_patterns());
        let before = shown_bodies(&s);
        assert_pins(&before, 10, pin, "patterned");
        place_pin_again(&mut s, &part, component, 100.0);
        let after = shown_bodies(&s);
        assert_pins(&after, 11, pin, "placed again");
        assert!(before.keys().all(|name| after.contains_key(name)), "{before:?} -> {after:?}");
        assert_every_copy_made(&s, "placed again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Later changes keep the chained copies too: a third placement, moving it, and undoing back
    /// to the part placed once, which shows the ten pins it showed before.
    #[test]
    fn chained_pattern_copies_stay_through_further_placements_and_undo() {
        let (mut s, component, part, dir, pin) = patterned_pin("further", &chained_patterns());
        let once = shown_bodies(&s);
        assert_pins(&once, 10, pin, "patterned");
        place_pin_again(&mut s, &part, component, 100.0);
        let third = place_pin_again(&mut s, &part, component, -100.0);
        assert_pins(&shown_bodies(&s), 12, pin, "placed a third time");
        assert_every_copy_made(&s, "placed a third time");
        run(&mut s, "occurrence.move", json!({"occurrence": third, "translate": [0, 50, 0]}));
        assert_pins(&shown_bodies(&s), 12, pin, "moved");
        assert_every_copy_made(&s, "moved");
        for _ in 0..10 {
            if s.doc.occurrences.len() == 1 {
                break;
            }
            run(&mut s, "edit.undo", json!({}));
        }
        assert_eq!(s.doc.occurrences.len(), 1, "undone back to one placement");
        let undone = shown_bodies(&s);
        assert_pins(&undone, 10, pin, "undone");
        assert!(once.keys().eq(undone.keys()), "{once:?} -> {undone:?}");
        assert_every_copy_made(&s, "undone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Deleting or updating an early linked component must not re-evaluate later independent
    /// linked components, either in-session or on the first edit after opening a saved assembly.
    #[test]
    fn deleting_or_updating_early_linked_component_keeps_later_links_cached() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let save_part = |path: &Path, body_name: &str, height: f64| {
            let mut part = Session::default();
            run(&mut part, "solid.box", json!({"length": 10, "width": 20, "height": height, "body_name": body_name}));
            run(&mut part, "file.save", json!({"path": path}));
        };
        let (p_a, p_b, p_c, p_d, asm) =
            (dir.join("PartA.sc"), dir.join("PartB.sc"), dir.join("PartC.sc"), dir.join("PartD.sc"), dir.join("Assembly.sc"));
        save_part(&p_a, "BlockA", 10.0);
        save_part(&p_b, "BlockB", 10.0);
        save_part(&p_c, "BlockC", 10.0);
        save_part(&p_d, "BlockD", 10.0);

        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": p_a}));
        let comp_b = run(&mut s, "component.insert_design", json!({"path": p_b}))["component"].as_u64().unwrap();
        run(&mut s, "component.insert_design", json!({"path": p_c}));
        run(&mut s, "component.insert_design", json!({"path": p_d}));
        run(&mut s, "file.save", json!({"path": asm}));

        // First edit after opening: deleting PartB recomputes zero later linked components.
        let mut opened_del = Session::default();
        run(&mut opened_del, "doc.open", json!({"path": asm}));
        let before = opened_del.model.recomputed;
        run(&mut opened_del, "component.delete", json!({"component": comp_b}));
        assert_eq!(opened_del.model.recomputed - before, 0, "opened delete must not recompute later linked imports");
        assert!((volume(&mut opened_del) - 6000.0).abs() < 1e-6, "{}", volume(&mut opened_del));

        // In-session delete of PartB also recomputes zero later linked components.
        let before = s.model.recomputed;
        run(&mut s, "component.delete", json!({"component": comp_b}));
        assert_eq!(s.model.recomputed - before, 0, "in-session delete must not recompute later linked imports");
        assert!((volume(&mut s) - 6000.0).abs() < 1e-6, "{}", volume(&mut s));

        // Save the 3-part assembly, update PartA on disk, and verify Update Links recomputes only
        // PartA (never PartC or PartD) both in-session and right after opening.
        run(&mut s, "file.save", json!({"path": asm}));
        save_part(&p_a, "BlockA", 25.0);

        let mut opened_upd = Session::default();
        run(&mut opened_upd, "doc.open", json!({"path": asm}));
        let before = opened_upd.model.recomputed;
        assert_eq!(run(&mut opened_upd, "component.update_links", json!({}))["updated"], json!(["PartA"]));
        assert_eq!(opened_upd.model.recomputed - before, 1, "opened update_links must recompute only PartA");
        assert!((volume(&mut opened_upd) - 9000.0).abs() < 1e-6, "{}", volume(&mut opened_upd));

        let before = s.model.recomputed;
        assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"], json!(["PartA"]));
        assert_eq!(s.model.recomputed - before, 1, "in-session update_links must recompute only PartA");
        assert!((volume(&mut s) - 9000.0).abs() < 1e-6, "{}", volume(&mut s));

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn save_material_boxes(path: &Path, items: &[(&str, f64, &str)]) {
        let mut part = Session::default();
        for &(name, x, material) in items {
            run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": name}));
            if material != solidcraft_doc::DEFAULT_MATERIAL {
                run(&mut part, "material.assign", json!({"bodies": [name], "material": material}));
            }
        }
        run(&mut part, "file.save", json!({"path": path}));
    }

    fn component_materials(s: &Session, component: u64) -> std::collections::BTreeMap<String, String> {
        let state = s.model.state();
        state.bodies.iter().filter(|b| b.component == component).map(|b| (b.name.clone(), s.doc.body_material(&b.name))).collect()
    }

    #[test]
    fn update_links_and_relink_inherit_materials_after_body_count_and_name_rewrite() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-rewrite-mat-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("part.sc");

        // Update Links: grow from 3 bodies to 5 with new names at early slots while keeping local overrides.
        save_material_boxes(&part, &[("Plate", 0.0, "Aluminum"), ("Block", 30.0, "Steel"), ("Pin", 60.0, "Brass")]);
        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": part}))["component"].as_u64().unwrap();
        run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Copper"}));
        run(&mut s, "material.assign", json!({"bodies": ["Pin"], "material": "Default"}));

        save_material_boxes(
            &part,
            &[
                ("Bracket", 0.0, "Titanium"),
                ("Block", 30.0, "Oak"),
                ("Spacer", 60.0, "Glass"),
                ("Pin", 90.0, "Aluminum"),
                ("Sleeve", 120.0, "ABS Plastic"),
            ],
        );
        let updated = run(&mut s, "component.update_links", json!({}));
        assert_eq!(updated["updated"], json!(["part"]), "{updated}");
        assert_eq!(
            component_materials(&s, comp),
            std::collections::BTreeMap::from([
                ("Block".into(), "Copper".into()),
                ("Bracket".into(), "Titanium".into()),
                ("Pin".into(), "Default".into()),
                ("Sleeve".into(), "ABS Plastic".into()),
                ("Spacer".into(), "Glass".into()),
            ])
        );
        assert!(!s.doc.materials.contains_key("Plate"), "removed body material entry must be cleaned up");

        // Shrink to 2 brand-new bodies: both inherit their materials instead of staying Default.
        save_material_boxes(&part, &[("Flange", 0.0, "Steel"), ("Collar", 30.0, "Brass")]);
        let updated = run(&mut s, "component.update_links", json!({}));
        assert_eq!(updated["updated"], json!(["part"]), "{updated}");
        assert_eq!(
            component_materials(&s, comp),
            std::collections::BTreeMap::from([("Collar".into(), "Brass".into()), ("Flange".into(), "Steel".into())])
        );

        // Relink to the rewritten file with different body count and new names.
        save_material_boxes(&part, &[("Plate", 0.0, "Aluminum"), ("Block", 30.0, "Steel"), ("Pin", 60.0, "Brass")]);
        let mut relinked = Session::default();
        let comp = run(&mut relinked, "component.insert_design", json!({"path": part}))["component"].as_u64().unwrap();
        run(&mut relinked, "material.assign", json!({"bodies": ["Block"], "material": "Copper"}));
        save_material_boxes(&part, &[("Bracket", 0.0, "Titanium"), ("Block", 30.0, "Oak"), ("Spacer", 60.0, "Glass"), ("Sleeve", 90.0, "Steel")]);
        run(&mut relinked, "component.relink", json!({"component": comp, "path": part}));
        assert_eq!(
            component_materials(&relinked, comp),
            std::collections::BTreeMap::from([
                ("Block".into(), "Copper".into()),
                ("Bracket".into(), "Titanium".into()),
                ("Sleeve".into(), "Steel".into()),
                ("Spacer".into(), "Glass".into()),
            ])
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_without_linked_bodies_then_update_links_inherits_new_body_materials() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-leftout-mat-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (part, assembly) = (dir.join("part.sc"), dir.join("assembly.sc"));

        save_material_boxes(&part, &[("Plate", 0.0, "Aluminum"), ("Block", 30.0, "Steel")]);
        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": part}))["component"].as_u64().unwrap();
        run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Copper"}));
        run(&mut s, "file.save", json!({"path": assembly, "linked_bodies": false}));

        save_material_boxes(&part, &[("Bracket", 0.0, "Titanium"), ("Block", 30.0, "Oak"), ("Spacer", 60.0, "Brass")]);
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": assembly}));
        assert_eq!(run(&mut opened, "component.links", json!({}))["links"][0]["changed"], json!(true));

        let updated = run(&mut opened, "component.update_links", json!({}));
        assert_eq!(updated["updated"], json!(["part"]), "{updated}");
        assert_eq!(
            component_materials(&opened, comp),
            std::collections::BTreeMap::from([
                ("Block".into(), "Copper".into()),
                ("Bracket".into(), "Titanium".into()),
                ("Spacer".into(), "Brass".into()),
            ])
        );
        assert_eq!(run(&mut opened, "component.links", json!({}))["links"][0]["changed"], json!(false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn material_only_change_from_default_to_custom_material_updates_linked_component() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-mat-only-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("part.sc");

        for assign_default_locally in [false, true] {
            save_material_boxes(&part, &[("Block", 0.0, "Default")]);
            let mut s = Session::default();
            let comp = run(&mut s, "component.insert_design", json!({"path": part}))["component"].as_u64().unwrap();
            if assign_default_locally {
                // `material.assign` with Default removes the map key; it is still Default, not a divergence.
                run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Default"}));
                assert!(!s.doc.materials.contains_key("Block"));
            }
            assert_eq!(s.doc.body_material("Block"), "Default");
            assert_eq!(run(&mut s, "component.links", json!({}))["links"][0]["changed"], json!(false));

            let mut edited = Session::default();
            run(&mut edited, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
            edited.doc_mut().user_materials.push(UserMaterial {
                name: "CustomMat".into(),
                origin: None,
                density: 3.4,
                appearance: None,
                physical_card: None,
            });
            run(&mut edited, "material.assign", json!({"bodies": ["Block"], "material": "CustomMat"}));
            run(&mut edited, "file.save", json!({"path": part}));

            assert_eq!(run(&mut s, "component.links", json!({}))["links"][0]["changed"], json!(true));
            let updated = run(&mut s, "component.update_links", json!({}));
            assert_eq!(updated["updated"], json!(["part"]), "assign_default_locally={assign_default_locally}: {updated}");
            assert_eq!(s.doc.body_material("Block"), "CustomMat");
            let props = run(&mut s, "component.properties", json!({"component": comp}));
            assert_eq!(props["bodies"][0]["material"], "CustomMat", "{props}");
            assert!((props["total"]["mass_g"].as_f64().unwrap() - 3.4).abs() < 1e-6, "{props}");
            assert_eq!(run(&mut s, "component.links", json!({}))["links"][0]["changed"], json!(false));
            assert_eq!(run(&mut s, "component.update_links", json!({}))["unchanged"], json!(["part"]));
        }

        // Same-length built-in material swap immediately after `component.links` must invalidate DIGESTS.
        save_material_boxes(&part, &[("Block", 0.0, "Steel")]);
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": part}));
        assert_eq!(run(&mut s, "component.links", json!({}))["links"][0]["changed"], json!(false));
        save_material_boxes(&part, &[("Block", 0.0, "Brass")]);
        assert_eq!(run(&mut s, "component.links", json!({}))["links"][0]["changed"], json!(true));
        let updated = run(&mut s, "component.update_links", json!({}));
        assert_eq!(updated["updated"], json!(["part"]), "{updated}");
        assert_eq!(s.doc.body_material("Block"), "Brass");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn component_delete_clears_body_materials_so_reinsert_inherits_updated_material() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-delete-reinsert-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("part.sc");

        save_material_boxes(&part, &[("Block", 0.0, "Default")]);
        let mut s = Session::default();
        let first = run(&mut s, "component.insert_design", json!({"path": part}))["component"].as_u64().unwrap();
        assert_eq!(s.doc.materials.get("Block").map(String::as_str), Some("Default"));
        s.doc_mut().appearances.bodies.insert("Block".into(), solidcraft_doc::appearance::Look::custom([10, 20, 30], 1.0));

        // Rewrite the child with a custom material and a new appearance.
        let mut updated = Session::default();
        run(&mut updated, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
        updated.doc_mut().user_materials.push(UserMaterial {
            name: "CustomMat".into(),
            origin: None,
            density: 3.4,
            appearance: None,
            physical_card: None,
        });
        run(&mut updated, "material.assign", json!({"bodies": ["Block"], "material": "CustomMat"}));
        updated.doc_mut().appearances.bodies.insert("Block".into(), solidcraft_doc::appearance::Look::custom([20, 40, 60], 1.0));
        run(&mut updated, "file.save", json!({"path": part}));

        // Delete the linked component, verify cleanup and undo/redo, then re-insert in the same session.
        run(&mut s, "component.delete", json!({"component": first}));
        assert!(!s.doc.materials.contains_key("Block"));
        assert!(!s.doc.appearances.bodies.contains_key("Block"));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.materials.get("Block").map(String::as_str), Some("Default"));
        assert!(s.doc.appearances.bodies.contains_key("Block"));
        run(&mut s, "edit.redo", json!({}));
        assert!(!s.doc.materials.contains_key("Block"));
        assert!(!s.doc.appearances.bodies.contains_key("Block"));

        let second = run(&mut s, "component.insert_design", json!({"path": part}))["component"].as_u64().unwrap();
        assert_eq!(s.doc.body_material("Block"), "CustomMat");
        let props = run(&mut s, "component.properties", json!({"component": second}));
        assert_eq!(props["bodies"][0]["material"], "CustomMat", "{props}");
        assert!((props["total"]["mass_g"].as_f64().unwrap() - 3.4).abs() < 1e-6, "{props}");
        let state = s.model.state();
        let body = state.bodies.iter().find(|b| b.component == second).unwrap();
        assert_eq!(s.doc.model_body_look(body).unwrap().color, [20, 40, 60]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn realign_changed_body_count_preserves_survivor_name_when_new_body_collides() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-survivor-collision-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("part.sc");

        save_material_boxes(&part, &[("Plate", 0.0, "Steel")]);
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": part}));
        run(&mut s, "body.rename", json!({"body": "Plate", "name": "Cover"}));
        run(&mut s, "material.assign", json!({"bodies": ["Cover"], "material": "Copper"}));

        // Child now adds a brand-new body literally named "Cover" (colliding with the survivor's
        // stored assembly name) ahead of surviving "Plate".
        save_material_boxes(&part, &[("Cover", 0.0, "Brass"), ("Plate", 30.0, "Steel")]);
        let updated = run(&mut s, "component.update_links", json!({}));
        assert_eq!(updated["updated"], json!(["part"]), "{updated}");
        // The surviving body keeps its stored assembly name and local Copper override; the new
        // body is disambiguated and inherits Brass.
        assert_eq!(s.doc.body_material("Cover"), "Copper");
        assert_eq!(s.doc.body_material("Cover (2)"), "Brass");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn component_delete_keeps_material_for_surviving_feature_body() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Shared"}));
        run(&mut s, "material.assign", json!({"bodies": ["Shared"], "material": "Brass"}));
        let comp = run(&mut s, "component.create", json!({"name": "Extra", "activate": false}))["component"].as_u64().unwrap();
        // Legacy assignment pointing a surviving root feature's body at the deleted component.
        s.doc_mut().body_components.insert("Shared".into(), comp);
        run(&mut s, "component.delete", json!({"component": comp}));
        assert_eq!(s.doc.body_material("Shared"), "Brass");
    }

    fn save_step_box(path: &Path, height: f64, corner: [f64; 3]) {
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": height, "corner": corner, "body_name": "StepBox"}));
        run(&mut part, "file.export", json!({"path": path}));
    }

    #[test]
    fn update_links_batches_refreshes_and_deduplicates_duplicate_sources() {
        // The evaluation counts below rest on this test's READS cache entries, which other tests clear (#37675).
        let _reads_guard = READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for with_sketch in [false, true] {
            let dir = std::env::temp_dir().join(format!("solidcraft-link-batch-par-{with_sketch}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let plate_path = dir.join("plate.sc");
            let block_path = dir.join("block.sc");
            let step_path = dir.join("bracket.step");

            let mut plate_part = plate(&plate_path);
            save_material_boxes(&block_path, &[("Block", 0.0, "Steel")]);
            save_step_box(&step_path, 10.0, [0.0, 200.0, 0.0]);

            let build_assembly = || -> (Session, Vec<u64>, Option<(u64, u64)>) {
                let mut s = Session::default();
                let mut comps = vec![
                    run(&mut s, "component.insert_design", json!({"path": plate_path, "name": "PlateA"}))["component"].as_u64().unwrap(),
                    run(&mut s, "component.insert_design", json!({"path": plate_path, "name": "PlateB", "translate": [100, 0, 0]}))["component"]
                        .as_u64()
                        .unwrap(),
                    run(&mut s, "component.insert_design", json!({"path": plate_path, "name": "PlateC", "translate": [200, 0, 0]}))["component"]
                        .as_u64()
                        .unwrap(),
                ];
                run(&mut s, "occurrence.ground", json!({"occurrence": "PlateA:1", "grounded": true}));
                run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 20, "base": [0, 50, 0], "operation": "new", "body_name": "PinBody"}));
                run(&mut s, "component.create", json!({"name": "Pin", "parent": "root", "activate": false}));
                run(&mut s, "component.move_bodies", json!({"bodies": ["PinBody"], "component": "Pin"}));
                run(
                    &mut s,
                    "joint.create",
                    json!({
                        "type": "rigid",
                        "name": "PinInHole",
                        "flip": true,
                        "a": {"occurrence": "PlateA:1", "circle": [13, 0, 5]},
                        "b": {"occurrence": "Pin:1", "circle": [3, 50, 0]},
                    }),
                );
                let attached = if with_sketch {
                    let sketch =
                        run(&mut s, "sketch.create", json!({"plane": {"face": [-20, 10, 5]}, "name": "OnPlate"}))["sketch"].as_u64().unwrap();
                    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-25, 5], "p1": [-15, 15]}));
                    run(&mut s, "sketch.finish", json!({}));
                    let extrude = run(&mut s, "solid.extrude", json!({"sketch": "OnPlate", "distance": 3}))["feature"].as_u64().unwrap();
                    Some((sketch, extrude))
                } else {
                    None
                };
                comps.push(
                    run(&mut s, "component.insert_design", json!({"path": block_path, "name": "BlockA", "translate": [0, 100, 0]}))["component"]
                        .as_u64()
                        .unwrap(),
                );
                comps.push(
                    run(&mut s, "component.insert_design", json!({"path": block_path, "name": "BlockB", "translate": [100, 100, 0]}))["component"]
                        .as_u64()
                        .unwrap(),
                );
                comps.push(run(&mut s, "file.insert_step", json!({"path": step_path, "name": "StepA"}))["component"].as_u64().unwrap());
                comps.push(run(&mut s, "file.insert_step", json!({"path": step_path, "name": "StepB"}))["component"].as_u64().unwrap());
                (s, comps, attached)
            };

            let (mut batched, comps, attached) = build_assembly();
            let (mut reference, ref_comps, _) = build_assembly();

            // Mutate all 3 distinct sources on disk (linked into 7 components total).
            run(&mut plate_part, "parameters.change", json!({"name": "hx", "expression": "20 mm"}));
            run(&mut plate_part, "file.save", json!({}));
            save_material_boxes(&block_path, &[("Block", 0.0, "Brass"), ("Cap", 25.0, "Aluminum")]);
            save_step_box(&step_path, 25.0, [0.0, 200.0, 0.0]);

            // Update batched assembly in one command and verify refresh count & deduplication.
            EVALUATED.with(|n| n.replace(0));
            STEP_READS.with(|n| n.replace(0));
            UPDATE_LINKS_REFRESHES.with(|n| n.replace(0));
            let batch_reply = run(&mut batched, "component.update_links", json!({}));
            let refresh_runs = UPDATE_LINKS_REFRESHES.with(std::cell::Cell::get);
            assert_eq!(EVALUATED.with(std::cell::Cell::get), 2, "2 unique designs across 5 links (with_sketch={with_sketch})");
            assert_eq!(STEP_READS.with(std::cell::Cell::get), 1, "1 unique STEP file across 2 links (with_sketch={with_sketch})");
            if with_sketch {
                assert!((1..=2).contains(&refresh_runs), "expected 1-2 refreshes with face rebind, got {refresh_runs}");
            } else {
                assert_eq!(refresh_runs, 1, "expected exactly 1 refresh without face rebind, got {refresh_runs}");
            }

            // Update reference assembly sequentially one component at a time and compare bit-for-bit.
            let mut ref_updated = Vec::new();
            let mut ref_warnings = Vec::new();
            for comp in &ref_comps {
                let r = run(&mut reference, "component.update_links", json!({"component": comp}));
                ref_updated.extend(r["updated"].as_array().unwrap().iter().cloned());
                ref_warnings.extend(r["warnings"].as_array().unwrap().iter().cloned());
            }

            assert_eq!(batch_reply["updated"], Value::Array(ref_updated), "with_sketch={with_sketch}: {batch_reply}");
            assert_eq!(batch_reply["unchanged"], json!([]), "with_sketch={with_sketch}: {batch_reply}");
            assert_eq!(batch_reply["failed"], json!([]), "with_sketch={with_sketch}: {batch_reply}");
            assert_eq!(batch_reply["warnings"], Value::Array(ref_warnings), "with_sketch={with_sketch}: {batch_reply}");
            assert_joint_at(&mut batched, 20.0, "batched updated joint");
            assert_joint_at(&mut reference, 20.0, "reference updated joint");
            if let Some((sketch, extrude)) = attached {
                assert_eq!(feature_error(&batched, sketch), None, "rebound sketch must succeed");
                assert_eq!(feature_error(&batched, extrude), None, "extrude on rebound sketch must succeed");
            }

            let batched_bodies = bodies(&mut batched);
            let ref_bodies = bodies(&mut reference);
            assert_eq!(batched_bodies.len(), ref_bodies.len());
            for (b, r) in batched_bodies.iter().zip(&ref_bodies) {
                assert_eq!((&b.0, b.1, b.2), (&r.0, r.1, r.2), "body mismatch: {b:?} vs {r:?}");
                match (b.3, r.3) {
                    (Some(bv), Some(rv)) => assert!((bv - rv).abs() < 1e-6, "volume mismatch for {}: {bv} vs {rv}", b.0),
                    (None, None) => {}
                    other => panic!("volume presence mismatch for {}: {other:?}", b.0),
                }
            }
            for (&bc, &rc) in comps.iter().zip(&ref_comps) {
                assert_eq!(component_materials(&batched, bc), component_materials(&reference, rc));
            }

            // Re-running with no further changes performs zero evaluations, zero STEP parses, and zero refreshes.
            EVALUATED.with(|n| n.replace(0));
            STEP_READS.with(|n| n.replace(0));
            UPDATE_LINKS_REFRESHES.with(|n| n.replace(0));
            let evals_before = batched.evaluation_count();
            let noop = run(&mut batched, "component.update_links", json!({}));
            assert_eq!(noop["updated"], json!([]), "{noop}");
            assert_eq!(noop["unchanged"].as_array().map(Vec::len), Some(7), "{noop}");
            assert_eq!(EVALUATED.with(std::cell::Cell::get), 0);
            assert_eq!(STEP_READS.with(std::cell::Cell::get), 0);
            assert_eq!(UPDATE_LINKS_REFRESHES.with(std::cell::Cell::get), 0);
            assert_eq!(batched.evaluation_count(), evals_before);

            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn read_left_out_bodies_deduplicates_duplicate_step_and_design_links() {
        let dir = std::env::temp_dir().join(format!("solidcraft-left-out-dedup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part_a = dir.join("part_a.json");
        let part_b = dir.join("part_b.json");
        let step = dir.join("gear.step");
        let asm = dir.join("assembly.json");

        save_box(&part_a, 30.0);
        save_box(&part_b, 15.0);
        save_step_box(&step, 10.0, [200.0, 0.0, 0.0]);

        let mut s = Session::default();
        for (idx, x) in [0, 50, 100].into_iter().enumerate() {
            run(&mut s, "component.insert_design", json!({"path": part_a, "name": format!("PartA{idx}"), "translate": [x, 0, 0]}));
        }
        for (idx, x) in [0, 50].into_iter().enumerate() {
            run(&mut s, "component.insert_design", json!({"path": part_b, "name": format!("PartB{idx}"), "translate": [x, 60, 0]}));
        }
        for idx in 0..3 {
            run(&mut s, "file.insert_step", json!({"path": step, "name": format!("Gear{idx}")}));
        }
        run(&mut s, "file.save", json!({"path": asm, "linked_bodies": false}));

        EVALUATED.with(|n| n.replace(0));
        STEP_READS.with(|n| n.replace(0));
        let mut opened = Session::default();
        let reply = run(&mut opened, "doc.open", json!({"path": asm}));
        assert_eq!(reply["errors"], 0, "{reply}");
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 2, "5 design links share 2 unique files");
        assert_eq!(STEP_READS.with(std::cell::Cell::get), 1, "3 STEP links share 1 unique file");
        assert_eq!(opened.model.state().bodies.len(), 8);
        // 3 * (10*20*30) + 2 * (10*20*15) + 3 * (10*10*10) = 18_000 + 6_000 + 3_000 = 27_000.
        assert!((volume(&mut opened) - 27_000.0).abs() < 1e-5, "{}", volume(&mut opened));

        // Modify 1 shared design and the shared STEP file while closed: each is still read once.
        save_box(&part_a, 40.0);
        save_step_box(&step, 20.0, [200.0, 0.0, 0.0]);
        EVALUATED.with(|n| n.replace(0));
        STEP_READS.with(|n| n.replace(0));
        let mut reopened = Session::default();
        let reply = run(&mut reopened, "doc.open", json!({"path": asm}));
        assert_eq!(reply["errors"], 0, "{reply}");
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 2);
        assert_eq!(STEP_READS.with(std::cell::Cell::get), 1);
        // 3 * 8_000 + 2 * 3_000 + 3 * 2_000 = 36_000.
        assert!((volume(&mut reopened) - 36_000.0).abs() < 1e-5, "{}", volume(&mut reopened));
        let changed_warnings = reply["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w.as_str().is_some_and(|text| text.contains("changed since this design was saved")))
            .count();
        assert_eq!(changed_warnings, 6, "{reply}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_links_deduplicates_and_matches_exact_status_for_shared_and_distinct_files() {
        let dir = std::env::temp_dir().join(format!("solidcraft-list-links-dedup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part_a = dir.join("part_a.sc");
        let part_b = dir.join("part_b.sc");
        let step = dir.join("gear.step");
        let gone = dir.join("gone.sc");

        save_box(&part_a, 10.0);
        save_box(&part_b, 20.0);
        save_step_box(&step, 10.0, [200.0, 0.0, 0.0]);
        save_box(&gone, 15.0);

        let mut s = Session::default();
        for name in ["A1", "A2", "A3"] {
            run(&mut s, "component.insert_design", json!({"path": part_a, "name": name}));
        }
        for name in ["B1", "B2"] {
            run(&mut s, "component.insert_design", json!({"path": part_b, "name": name}));
        }
        for name in ["S1", "S2"] {
            run(&mut s, "file.insert_step", json!({"path": step, "name": name}));
        }
        for name in ["G1", "G2"] {
            run(&mut s, "component.insert_design", json!({"path": gone, "name": name}));
        }

        // Modify part_a and gear.step, remove gone.sc, and clear digest cache so hashing actually runs.
        save_box(&part_a, 45.0);
        save_step_box(&step, 20.0, [200.0, 0.0, 0.0]);
        std::fs::remove_file(&gone).unwrap();
        // Hold the digest-cache test lock across the cold + warm listings so parallel `file.save`
        // tests calling `forget_file_digests()` cannot wipe `DIGESTS` between the two calls.
        let _digest_guard = FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_file_digests();

        FILE_HASH_COMPUTED.with(|n| n.replace(0));
        let listed = run(&mut s, "component.links", json!({}));
        assert_eq!(FILE_HASH_COMPUTED.with(std::cell::Cell::get), 3, "only 3 unique existing files should be hashed: {listed}");
        let rows = listed["links"].as_array().unwrap();
        assert_eq!(rows.len(), 9, "{listed}");
        let expected = [
            ("A1", json!(true), json!(true), Value::Null),
            ("A2", json!(true), json!(true), Value::Null),
            ("A3", json!(true), json!(true), Value::Null),
            ("B1", json!(true), json!(false), Value::Null),
            ("B2", json!(true), json!(false), Value::Null),
            ("S1", json!(true), json!(true), Value::Null),
            ("S2", json!(true), json!(true), Value::Null),
            ("G1", json!(false), Value::Null, json!("missing")),
            ("G2", json!(false), Value::Null, json!("missing")),
        ];
        for (row, (name, found, changed, state)) in rows.iter().zip(expected) {
            assert_eq!(
                (row["name"].as_str(), &row["found"], &row["changed"], &row["state"]),
                (Some(name), &found, &changed, &state),
                "link row mismatch for {name}: {row}"
            );
        }

        // Second listing with warm cache performs zero uncached hashes and matches identically.
        FILE_HASH_COMPUTED.with(|n| n.replace(0));
        let cached = run(&mut s, "component.links", json!({}));
        assert_eq!(FILE_HASH_COMPUTED.with(std::cell::Cell::get), 0);
        assert_eq!(cached, listed);
        drop(_digest_guard);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parallel_left_out_open_and_update_links_are_deterministic_and_deduplicate_shared_parts() {
        // Leaf3 stays "unchanged", with no evaluation, only while its READS entry is there (#29786).
        let _reads_guard = READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("solidcraft-par-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let shared = dir.join("shared.sc");
        save_box(&shared, 10.0);

        // Create 4 distinct sub-assemblies saved without linked bodies, each linking `shared.sc`
        // plus its own unique box, forming a 4-way diamond dependency tree.
        let mut subs = Vec::new();
        for k in 0..4 {
            let sub_path = dir.join(format!("sub_{k}.sc"));
            let mut sub = Session::default();
            run(&mut sub, "solid.box", json!({"length": 10 + k * 2, "width": 10, "height": 10, "body_name": format!("SubBox{k}")}));
            run(&mut sub, "component.insert_design", json!({"path": shared, "name": "Shared", "translate": [30, 0, 0]}));
            run(&mut sub, "file.save", json!({"path": sub_path, "linked_bodies": false}));
            subs.push(sub_path);
        }

        // Top-level assembly linking all 4 sub-assemblies (plus a duplicate link to sub_0), saved
        // with `linked_bodies: false`.
        let top_path = dir.join("top.sc");
        let mut top = Session::default();
        for (k, sub) in subs.iter().enumerate() {
            run(&mut top, "component.insert_design", json!({"path": sub, "name": format!("Sub{k}"), "translate": [0, k * 60, 0]}));
        }
        run(&mut top, "component.insert_design", json!({"path": &subs[0], "name": "Sub0Dup", "translate": [0, 300, 0]}));
        run(&mut top, "file.save", json!({"path": top_path, "linked_bodies": false}));

        // Opening the top assembly in parallel must evaluate each distinct sub-assembly once and
        // the shared diamond part once (4 subs + 1 shared = 5), matching an inline reference build.
        let reset_evals = || EVALUATED.with(|n| n.replace(0));
        reset_evals();
        let mut opened = Session::default();
        let open_reply = run(&mut opened, "doc.open", json!({"path": top_path}));
        assert_eq!(open_reply["errors"], 0, "{open_reply}");
        assert_eq!(reset_evals(), 5, "4 distinct sub-assemblies + 1 shared diamond part must be evaluated exactly once");

        let snapshot = |s: &Session| -> Vec<(String, u64, u64, Vec<String>)> {
            s.model
                .state()
                .bodies
                .iter()
                .map(|b| {
                    let m = solidcraft_kernel::measure(&b.body).unwrap();
                    (b.name.clone(), m.volume.to_bits(), m.area.to_bits(), (*solidcraft_doc::naming::face_names(b)).clone())
                })
                .collect()
        };
        assert_eq!(snapshot(&opened), snapshot(&top), "parallel left-out open must match reference bit-for-bit");

        // Now modify 3 of the 4 leaf part designs in a direct multi-link assembly and verify
        // parallel `component.update_links` updates them deterministically, deduplicates shared
        // links, and reports failures in exact link order.
        let mut leaves = Vec::new();
        for k in 0..4 {
            let p = dir.join(format!("leaf_{k}.sc"));
            save_box(&p, 10.0 + k as f64 * 5.0);
            leaves.push(p);
        }
        let mut multi = Session::default();
        for (k, leaf) in leaves.iter().enumerate() {
            run(&mut multi, "component.insert_design", json!({"path": leaf, "name": format!("Leaf{k}"), "translate": [k * 50, 0, 0]}));
        }
        // Second component pointing at leaf_0 (must be deduplicated during update_links).
        run(&mut multi, "component.insert_design", json!({"path": &leaves[0], "name": "Leaf0Copy", "translate": [250, 0, 0]}));

        // Edit leaf_0, leaf_1, and leaf_2; leave leaf_3 unchanged.
        save_box(&leaves[0], 20.0);
        save_box(&leaves[1], 25.0);
        save_box(&leaves[2], 30.0);

        reset_evals();
        let upd = run(&mut multi, "component.update_links", json!({}));
        assert_eq!(upd["updated"], json!(["Leaf0", "Leaf1", "Leaf2", "Leaf0Copy"]), "{upd}");
        assert_eq!(upd["unchanged"], json!(["Leaf3"]), "{upd}");
        assert_eq!(reset_evals(), 3, "3 distinct edited leaves must be evaluated once each (Leaf0Copy deduplicated)");

        // Expected total volume: 20*20*10 + 25*20*10 + 30*20*10 + 25*20*10 + 20*20*10 (wait: save_box is L x 20 x 10).
        let mut seq = Session::default();
        for (k, leaf) in leaves.iter().enumerate() {
            run(&mut seq, "component.insert_design", json!({"path": leaf, "name": format!("Leaf{k}"), "translate": [k * 50, 0, 0]}));
        }
        run(&mut seq, "component.insert_design", json!({"path": &leaves[0], "name": "Leaf0Copy", "translate": [250, 0, 0]}));
        assert!((volume(&mut multi) - volume(&mut seq)).abs() < 1e-6, "multi={} seq={}", volume(&mut multi), volume(&mut seq));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two sub-assemblies in `dir/subs`, saved without linked bodies, each linking its own part
    /// in `dir/leaves` (`length` sizes the sub-assembly's own box).
    fn save_scoped_subs(dir: &Path, length: f64) -> Vec<std::path::PathBuf> {
        std::fs::create_dir_all(dir.join("subs")).unwrap();
        std::fs::create_dir_all(dir.join("leaves")).unwrap();
        (0..2)
            .map(|k| {
                let leaf = dir.join(format!("leaves/leaf_{k}.sc"));
                if !leaf.exists() {
                    save_box(&leaf, 10.0);
                }
                let mut sub = Session::default();
                run(&mut sub, "solid.box", json!({"length": length, "width": 10, "height": 10, "body_name": format!("SubBox{k}")}));
                run(&mut sub, "component.insert_design", json!({"path": leaf, "name": "Leaf", "translate": [30, 0, 0]}));
                let path = dir.join(format!("subs/sub_{k}.sc"));
                run(&mut sub, "file.save", json!({"path": path, "linked_bodies": false}));
                path
            })
            .collect()
    }

    #[test]
    fn opening_without_linked_bodies_in_a_scope_reads_no_nested_link_outside_it() {
        let dir = std::env::temp_dir().join(format!("solidcraft-par-links-scope-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let subs = save_scoped_subs(&dir, 10.0);
        let mut top = Session::default();
        for (k, sub) in subs.iter().enumerate() {
            run(&mut top, "component.insert_design", json!({"path": sub, "name": format!("Sub{k}"), "translate": [0, k * 60, 0]}));
        }
        let top_path = dir.join("top.sc");
        run(&mut top, "file.save", json!({"path": top_path, "linked_bodies": false}));
        let bytes = std::fs::read(&top_path).unwrap();
        let path = top_path.to_string_lossy().into_owned();
        let open = || {
            let doc = solidcraft_io::read_design(&bytes).unwrap();
            Session::opened_at_validating(doc, None, Some(&path), Session::default().validation())
        };
        // The two sub-assemblies are read on worker threads, each reading its part there.
        assert_eq!(open().model.state().bodies.len(), 4);
        let scope = solidcraft_io::vfs::PathScope::new([dir.join("subs")]);
        let names: Vec<String> = solidcraft_io::vfs::scoped(Some(scope), open).model.state().bodies.iter().map(|b| b.name.clone()).collect();
        assert!(!names.iter().any(|n| n.starts_with("Plate")), "the parts outside the scope must not be read: {names:?}");
        // An empty scope refuses both sub-assemblies.
        assert_eq!(solidcraft_io::vfs::scoped(Some(Default::default()), open).model.state().bodies.len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_links_in_a_scope_reads_no_nested_link_outside_it() {
        let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-par-links-scope-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let subs = save_scoped_subs(&dir, 10.0);
        let assembly = || {
            let mut s = Session::default();
            for (k, sub) in subs.iter().enumerate() {
                run(&mut s, "component.insert_design", json!({"path": sub, "name": format!("Sub{k}"), "translate": [0, k * 60, 0]}));
            }
            s
        };
        let (mut free, mut confined) = (assembly(), assembly());
        assert_eq!(free.model.state().bodies.len(), 4);
        save_scoped_subs(&dir, 20.0);
        // Both changed sub-assemblies are read again on worker threads, each reading its part.
        assert_eq!(run(&mut free, "component.update_links", json!({}))["updated"], json!(["Sub0", "Sub1"]));
        assert_eq!(free.model.state().bodies.len(), 4);
        let scope = solidcraft_io::vfs::PathScope::new([dir.join("subs")]);
        let refused = solidcraft_io::vfs::scoped(Some(scope), || confined.execute("component.update_links", &json!({})));
        let err = refused.expect_err("the parts outside the scope must not be read").to_string();
        assert!(err.contains("leaf_0.sc"), "{err}");
        assert_eq!(confined.model.state().bodies.len(), 4, "a refused update keeps what the design had");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relink_nested_subassembly_preserves_materials_across_two_levels() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-nested-relink-mat-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let p1 = dir.join("p1.sc");
        let p2 = dir.join("p2.sc");
        let sa1 = dir.join("sa1.sc");
        let sa1_v2 = dir.join("sa1_v2.sc");
        let sa0 = dir.join("sa0.sc");
        let sa0_v2 = dir.join("sa0_v2.sc");

        save_material_boxes(&p1, &[("InnerPart", 0.0, "Aluminum")]);
        save_material_boxes(&p2, &[("InnerA", 0.0, "Steel"), ("InnerB", 20.0, "Copper")]);

        let mut sa1_doc = Session::default();
        let p1_comp = run(&mut sa1_doc, "component.insert_design", json!({"path": p1}))["component"].as_u64().unwrap();
        run(&mut sa1_doc, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "SubFrame"}));
        run(&mut sa1_doc, "material.assign", json!({"bodies": ["SubFrame"], "material": "Brass"}));
        run(&mut sa1_doc, "file.save", json!({"path": sa1}));

        run(&mut sa1_doc, "component.relink", json!({"component": p1_comp, "path": p2}));
        run(&mut sa1_doc, "file.save_as", json!({"path": sa1_v2}));
        assert!(
            sa1_doc.model.state().bodies.iter().all(|b| sa1_doc.doc.body_material(&b.name) != solidcraft_doc::DEFAULT_MATERIAL),
            "sa1_v2 must have no Default materials"
        );

        let mut sa0_doc = Session::default();
        let sa1_comp = run(&mut sa0_doc, "component.insert_design", json!({"path": sa1}))["component"].as_u64().unwrap();
        run(&mut sa0_doc, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "body_name": "Housing"}));
        run(&mut sa0_doc, "material.assign", json!({"bodies": ["Housing"], "material": "Titanium"}));
        run(&mut sa0_doc, "file.save", json!({"path": sa0}));

        run(&mut sa0_doc, "component.relink", json!({"component": sa1_comp, "path": sa1_v2}));
        run(&mut sa0_doc, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [80, 0, 0], "body_name": "AddedPart"}));
        run(&mut sa0_doc, "material.assign", json!({"bodies": ["AddedPart"], "material": "Oak"}));
        run(&mut sa0_doc, "file.save_as", json!({"path": sa0_v2}));
        assert!(
            sa0_doc.model.state().bodies.iter().all(|b| sa0_doc.doc.body_material(&b.name) != solidcraft_doc::DEFAULT_MATERIAL),
            "sa0_v2 must have no Default materials"
        );

        let mut top = Session::default();
        let sa0_comp = run(&mut top, "component.insert_design", json!({"path": sa0}))["component"].as_u64().unwrap();
        // Local override on a surviving body must survive the nested relink.
        run(&mut top, "material.assign", json!({"bodies": ["Housing"], "material": "Glass"}));

        run(&mut top, "component.relink", json!({"component": sa0_comp, "path": sa0_v2}));
        let expected = std::collections::BTreeMap::from([
            ("AddedPart".into(), "Oak".into()),
            ("Housing".into(), "Glass".into()),
            ("InnerA".into(), "Steel".into()),
            ("InnerB".into(), "Copper".into()),
            ("SubFrame".into(), "Brass".into()),
        ]);
        assert_eq!(component_materials(&top, sa0_comp), expected);
        assert!(!top.doc.materials.contains_key("InnerPart"), "removed grandchild body material must be pruned");

        let props = run(&mut top, "component.properties", json!({"component": sa0_comp}));
        let expected_mass: f64 = expected.values().map(|m| solidcraft_doc::material_density(m).unwrap()).sum();
        assert!(
            props["bodies"].as_array().unwrap().iter().all(|b| b["material"] != solidcraft_doc::DEFAULT_MATERIAL),
            "top assembly must have zero Default materials after nested relink: {props}"
        );
        assert!((props["total"]["mass_g"].as_f64().unwrap() - expected_mass).abs() < 1e-6, "mass mismatch: {props}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relink_nested_subassembly_preserves_materials_with_disambiguated_and_duplicate_names() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-nested-disambig-mat-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("v1")).unwrap();
        std::fs::create_dir_all(dir.join("v2")).unwrap();

        // Case 1: 2-level nested relink where a surviving body was disambiguated in Top ("Plate (2)")
        // because Top already owns "Plate", and the new grandchild introduces a body named "Plate (2)"
        // ahead of surviving "Plate".
        let p1 = dir.join("p1.sc");
        let p2 = dir.join("p2.sc");
        let sa1 = dir.join("sa1.sc");
        let sa1_v2 = dir.join("sa1_v2.sc");
        let sa0 = dir.join("sa0.sc");
        let sa0_v2 = dir.join("sa0_v2.sc");

        save_material_boxes(&p1, &[("Plate", 0.0, "Aluminum")]);
        save_material_boxes(&p2, &[("Plate (2)", 0.0, "Copper"), ("Plate", 20.0, "Aluminum")]);

        let mut sa1_doc = Session::default();
        let p1_comp = run(&mut sa1_doc, "component.insert_design", json!({"path": p1}))["component"].as_u64().unwrap();
        run(&mut sa1_doc, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Base"}));
        run(&mut sa1_doc, "material.assign", json!({"bodies": ["Base"], "material": "Steel"}));
        run(&mut sa1_doc, "file.save", json!({"path": sa1}));

        run(&mut sa1_doc, "component.relink", json!({"component": p1_comp, "path": p2}));
        run(&mut sa1_doc, "file.save_as", json!({"path": sa1_v2}));

        let mut sa0_doc = Session::default();
        let sa1_comp = run(&mut sa0_doc, "component.insert_design", json!({"path": sa1}))["component"].as_u64().unwrap();
        run(&mut sa0_doc, "file.save", json!({"path": sa0}));

        run(&mut sa0_doc, "component.relink", json!({"component": sa1_comp, "path": sa1_v2}));
        run(&mut sa0_doc, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "body_name": "Extra"}));
        run(&mut sa0_doc, "material.assign", json!({"bodies": ["Extra"], "material": "Titanium"}));
        run(&mut sa0_doc, "file.save_as", json!({"path": sa0_v2}));

        let mut top = Session::default();
        run(&mut top, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-40, 0, 0], "body_name": "Plate"}));
        run(&mut top, "material.assign", json!({"bodies": ["Plate"], "material": "Brass"}));
        let sa0_comp = run(&mut top, "component.insert_design", json!({"path": sa0}))["component"].as_u64().unwrap();
        assert_eq!(
            component_materials(&top, sa0_comp),
            std::collections::BTreeMap::from([("Base".into(), "Steel".into()), ("Plate (2)".into(), "Aluminum".into())])
        );

        run(&mut top, "component.relink", json!({"component": sa0_comp, "path": sa0_v2}));
        assert_eq!(top.doc.body_material("Plate"), "Brass");
        let mats = component_materials(&top, sa0_comp);
        assert_eq!(
            mats,
            std::collections::BTreeMap::from([
                ("Base".into(), "Steel".into()),
                ("Extra".into(), "Titanium".into()),
                ("Plate (2)".into(), "Aluminum".into()),
                ("Plate (2) (2)".into(), "Copper".into()),
            ])
        );
        let props = run(&mut top, "component.properties", json!({"component": sa0_comp}));
        let expected_mass: f64 = mats.values().map(|m| solidcraft_doc::material_density(m).unwrap()).sum();
        assert!((props["total"]["mass_g"].as_f64().unwrap() - expected_mass).abs() < 1e-6, "{props}");

        // Case 2: duplicate generic body names ("Body1", "Body2" -> "dup", "dup (2)") relinked to a
        // new revision of the same design name with 3 generic bodies in a new material.
        let dup_v1 = dir.join("v1/dup.sc");
        let dup_v2 = dir.join("v2/dup.sc");
        let mut d1 = Session::default();
        run(&mut d1, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0]}));
        run(&mut d1, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]}));
        run(&mut d1, "material.assign", json!({"bodies": ["Body1", "Body2"], "material": "Aluminum"}));
        run(&mut d1, "file.save", json!({"path": dup_v1}));

        let mut d2 = Session::default();
        run(&mut d2, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0]}));
        run(&mut d2, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]}));
        run(&mut d2, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0]}));
        run(&mut d2, "material.assign", json!({"bodies": ["Body1", "Body2", "Body3"], "material": "Steel"}));
        run(&mut d2, "file.save", json!({"path": dup_v2}));

        let mut asm = Session::default();
        let dup_comp = run(&mut asm, "component.insert_design", json!({"path": dup_v1}))["component"].as_u64().unwrap();
        assert_eq!(
            component_materials(&asm, dup_comp),
            std::collections::BTreeMap::from([("dup".into(), "Aluminum".into()), ("dup (2)".into(), "Aluminum".into())])
        );
        run(&mut asm, "component.relink", json!({"component": dup_comp, "path": dup_v2}));
        assert_eq!(
            component_materials(&asm, dup_comp),
            std::collections::BTreeMap::from([
                ("dup".into(), "Steel".into()),
                ("dup (2)".into(), "Steel".into()),
                ("dup (3)".into(), "Steel".into()),
            ])
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_stored_body_names_keep_inherited_baseline_on_open_update_and_relink() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-empty-names-baseline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("inside")).unwrap();
        std::fs::create_dir_all(dir.join("outside")).unwrap();

        let part = dir.join("outside/part.sc");
        let part_v2 = dir.join("outside/part_v2.sc");
        let assembly = dir.join("inside/assembly.json");

        save_material_boxes(&part, &[("Plate", 0.0, "Aluminum"), ("Block", 30.0, "Steel")]);
        save_material_boxes(&part_v2, &[("Plate", 0.0, "Titanium"), ("Block", 30.0, "Brass")]);

        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": part}))["component"].as_u64().unwrap();
        let feat = s.doc.links[&comp].feature;
        run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Copper"}));
        run(&mut s, "file.save", json!({"path": assembly, "linked_bodies": false}));

        // Simulate a saved document whose link kept its inherited baseline but has empty stored `body_names`.
        let mut disk = solidcraft_io::read_design(&std::fs::read(&assembly).unwrap()).unwrap();
        disk.feature_mut(feat).unwrap().body_names.clear();
        std::fs::write(&assembly, solidcraft_io::write_design(&disk).unwrap()).unwrap();

        // Update source material Aluminum -> Steel while Block is locally overridden to Copper.
        save_material_boxes(&part, &[("Plate", 0.0, "Steel"), ("Block", 30.0, "Oak")]);

        // 1. Opening with `linked_bodies: "all"` runs `read_left_out_bodies` with empty stored `body_names`.
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": assembly}));
        let updated = run(&mut opened, "component.update_links", json!({}));
        assert_eq!(updated["updated"], json!(["part"]), "{updated}");
        assert_eq!(
            component_materials(&opened, comp),
            std::collections::BTreeMap::from([("Block".into(), "Copper".into()), ("Plate".into(), "Steel".into())])
        );

        // 2. Opening with `linked_bodies: "folder"` leaves the outside link unevaluated with empty `body_names`;
        //    `update_links` still preserves the baseline so Plate follows Aluminum -> Steel and Block keeps Copper.
        let mut deferred_update = Session::default();
        run(&mut deferred_update, "doc.open", json!({"path": assembly, "linked_bodies": "folder"}));
        let updated = run(&mut deferred_update, "component.update_links", json!({}));
        assert_eq!(updated["updated"], json!(["part"]), "{updated}");
        assert_eq!(
            component_materials(&deferred_update, comp),
            std::collections::BTreeMap::from([("Block".into(), "Copper".into()), ("Plate".into(), "Steel".into())])
        );

        // 3. Relinking from the same unevaluated empty-`body_names` state also preserves the baseline.
        let mut deferred_relink = Session::default();
        run(&mut deferred_relink, "doc.open", json!({"path": assembly, "linked_bodies": "folder"}));
        run(&mut deferred_relink, "component.relink", json!({"component": comp, "path": part_v2}));
        assert_eq!(
            component_materials(&deferred_relink, comp),
            std::collections::BTreeMap::from([("Block".into(), "Copper".into()), ("Plate".into(), "Titanium".into())])
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "solidcore")]
    /// #21375: `component.insert_design` of a saved `.sc` part built on a STEP import keeps its
    /// evaluated bodies as native B-rep records directly — no STEP export/re-import round-trip
    /// and no serial reference meshing in `carried_face_names` — while preserving exact geometry,
    /// face names, materials, appearances, placement transforms, cold reload and Update Links.
    #[test]
    fn insert_design_of_step_backed_part_uses_native_records_without_step_roundtrip_or_meshing() {
        // The "unchanged" verdicts below rest on this test's READS cache entries (#29786).
        let _reads_guard = READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("solidcraft-link-native-records-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let step_file = dir.join("base.step");
        let part_file = dir.join("part.sc");
        let asm_file = dir.join("assembly.sc");

        // Build a multi-body STEP source, import it into a part, add a parametric hole cut,
        // assign material + appearance, and save with a trusted model cache.
        {
            let mut seed = Session::default();
            run(&mut seed, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Chassis"}));
            run(&mut seed, "solid.cylinder", json!({"base": [60, 15, 0], "radius": 5, "height": 12, "body_name": "Boss"}));
            run(&mut seed, "file.export", json!({"path": step_file}));
        }
        let mut part = Session::default();
        run(&mut part, "file.insert_step", json!({"path": step_file}));
        run(
            &mut part,
            "solid.cylinder",
            json!({"base": [20, 15, -1], "diameter": 8, "height": 12, "operation": "cut", "targets": ["Chassis"], "name": "MountHole"}),
        );
        run(&mut part, "material.assign", json!({"bodies": ["Chassis"], "material": "Aluminum"}));
        part.doc_mut().appearances.bodies.insert("Chassis".into(), solidcraft_doc::appearance::Look::custom([30, 60, 90], 0.8));
        run(&mut part, "file.save", json!({"path": part_file}));
        let expected_world = part.world_state().unwrap();
        let expected_volume = volume(&mut part);
        let expected_faces: std::collections::BTreeMap<String, Vec<String>> = expected_world
            .bodies
            .iter()
            .filter(|b| !b.body.is_mesh())
            .map(|b| (b.name.clone(), solidcraft_doc::naming::face_names(b).as_ref().clone()))
            .collect();

        // Insert into an assembly with a placement transform.
        let mut s = Session::default();
        let inserted =
            run(&mut s, "component.insert_design", json!({"path": part_file, "translate": [100, 25, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
        let comp = inserted["component"].as_u64().unwrap();
        let feat_id = inserted["feature"].as_u64().unwrap();

        // Stored payload is native ImportRecords with empty STEP text (no STEP round-trip).
        let feat = s.doc.feature(feat_id).unwrap();
        match &feat.kind {
            FeatureKind::Import { step, records: Some(records), components, .. } => {
                assert!(step.is_empty(), "linked design should not embed STEP text");
                assert!(records.native, "linked design should store native B-rep records");
                assert_eq!(records.bodies.len(), 2);
                assert!(!components.is_empty(), "root product tree stays populated for realignment");
            }
            other => panic!("expected Import with native records, got {other:?}"),
        }

        // No body was tessellated during insert_design (carried_face_names meshing bypassed).
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 2);
        assert!(st.bodies.iter().all(|b| b.cached_mesh().is_none()), "insert_design must not tessellate bodies");

        // Exact carried face names, materials, appearances and volume match the source design.
        assert_eq!(feat.link_faces.len(), 2);
        for (slot, b) in st.bodies.iter().enumerate() {
            assert_eq!(&feat.link_faces[slot], &expected_faces[&b.name]);
            assert!(!feat.link_faces[slot].is_empty() && feat.link_faces[slot].iter().all(|n| !n.is_empty()));
        }
        assert_eq!(s.doc.body_material("Chassis"), "Aluminum");
        assert_eq!(s.doc.appearances.bodies.get("Chassis").map(|l| l.color), Some([30, 60, 90]));
        assert!((volume(&mut s) - expected_volume).abs() < 1e-6);

        // Save + reopen (with model cache) AND cache-less JSON reopen restore identical state.
        run(&mut s, "file.save", json!({"path": asm_file}));
        let mut reopened = Session::default();
        run(&mut reopened, "doc.open", json!({"path": asm_file}));
        assert!((volume(&mut reopened) - expected_volume).abs() < 1e-6);
        assert_eq!(reopened.doc.body_material("Chassis"), "Aluminum");

        let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(cold.model.state().bodies.iter().all(|b| !b.body.holds_kernel_form()), "cold native records restore without SMLib");
        assert!((volume(&mut cold) - expected_volume).abs() < 1e-6);
        assert_eq!(cold.doc.body_material("Chassis"), "Aluminum");

        // Update Links recognizes unchanged bytes with zero re-evaluation, then picks up edits.
        let before_eval = EVALUATED.with(std::cell::Cell::get);
        assert_eq!(run(&mut s, "component.update_links", json!({}))["unchanged"], json!(["part"]));
        assert_eq!(EVALUATED.with(std::cell::Cell::get), before_eval);

        run(
            &mut part,
            "solid.cylinder",
            json!({"base": [10, 15, -1], "diameter": 4, "height": 12, "operation": "cut", "targets": ["Chassis"], "name": "SecondHole"}),
        );
        run(&mut part, "file.save", json!({"path": part_file}));
        let edited_volume = volume(&mut part);
        assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"], json!(["part"]));
        assert!((volume(&mut s) - edited_volume).abs() < 1e-6);
        assert_eq!(s.doc.links[&comp].feature, feat_id);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Opening a `.sc` design whose stored import records set `native: true` on a structurally
    /// valid B-rep with disagreeing geometry refuses the body the exact same way as without the
    /// `native` flag: a file cannot bypass `record_check::agreement` by setting `native: true`.
    #[test]
    fn opening_sc_with_native_true_refuses_disagreeing_geometry_same_as_without_flag() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-native-agreement-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part_file = dir.join("part.sc");
        let native_sc = dir.join("disagree_native.sc");
        let plain_sc = dir.join("disagree_plain.sc");

        save_box(&part_file, 10.0);
        let mut asm = Session::default();
        let inserted = run(&mut asm, "component.insert_design", json!({"path": &part_file}));
        let feat_id = inserted["feature"].as_u64().unwrap();

        let mut records = match &asm.doc.feature(feat_id).unwrap().kind {
            FeatureKind::Import { records: Some(r), .. } => (**r).clone(),
            other => panic!("expected Import with records, got {other:?}"),
        };
        // Move a vertex off its incident edge curves so the B-rep stays structurally valid
        // (`record_check::validate`) while failing geometric agreement (`record_check::agreement`).
        records.bodies[0].brep.as_mut().unwrap().vertices[0].point[2] += 0.5;

        let mut doc_native = (*asm.doc).clone();
        let mut native_records = records.clone();
        native_records.native = true;
        if let Some(FeatureKind::Import { records: slot, .. }) = doc_native.feature_mut(feat_id).map(|f| &mut f.kind) {
            *slot = Some(solidcraft_kernel::SharedRecords::new(native_records));
        }

        let mut doc_plain = (*asm.doc).clone();
        let mut plain_records = records;
        plain_records.native = false;
        if let Some(FeatureKind::Import { records: slot, .. }) = doc_plain.feature_mut(feat_id).map(|f| &mut f.kind) {
            *slot = Some(solidcraft_kernel::SharedRecords::new(plain_records));
        }

        std::fs::write(&native_sc, solidcraft_io::write_design_container(&doc_native).unwrap()).unwrap();
        std::fs::write(&plain_sc, solidcraft_io::write_design_container(&doc_plain).unwrap()).unwrap();

        let mut opened_native = Session::default();
        run(&mut opened_native, "doc.open", json!({"path": &native_sc}));
        let mut opened_plain = Session::default();
        run(&mut opened_plain, "doc.open", json!({"path": &plain_sc}));

        assert!(
            matches!(&opened_native.doc.feature(feat_id).unwrap().kind, FeatureKind::Import { records: Some(r), .. } if r.native),
            "reopened .sc must carry native: true from disk"
        );
        assert!(
            matches!(&opened_plain.doc.feature(feat_id).unwrap().kind, FeatureKind::Import { records: Some(r), .. } if !r.native),
            "reopened .sc must carry native: false from disk"
        );
        assert!(opened_native.model.state().bodies.is_empty(), "native: true must refuse disagreeing geometry");
        assert!(opened_plain.model.state().bodies.is_empty(), "native: false must refuse disagreeing geometry");

        let res_native = opened_native.model.results.iter().find(|r| r.id == feat_id).unwrap();
        let res_plain = opened_plain.model.results.iter().find(|r| r.id == feat_id).unwrap();
        let warn_native = res_native.warning.as_deref().expect("warning on refused native record");
        let warn_plain = res_plain.warning.as_deref().expect("warning on refused non-native record");
        assert!(warn_native.contains("geometry disagrees"), "expected geometry disagreement warning, got: {warn_native}");
        assert_eq!(warn_native, warn_plain, "native: true must refuse disagreeing geometry the same as native: false");
        assert_eq!(res_native.import_report, res_plain.import_report);
        let report = res_native.import_report.as_ref().expect("import report on refused record");
        assert_eq!(report.solids, 0);
        assert!(
            report.issues.iter().any(|i| i.kind == solidcraft_kernel::IssueKind::NotImported && i.detail.contains("geometry disagrees")),
            "{:?}",
            report.issues
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// when an updated linked design removes the edge a chamfer in the assembly sits on,
    /// `component.update_links {}` still updates every link at that level, marks the chamfer
    /// failed with a reselect message, reports it in `warnings`, rebuilds the rest of the
    /// assembly, and lets `timeline.edit` reselect the chamfer on the updated body.
    #[test]
    fn update_links_updates_level_when_dependent_chamfer_loses_reference() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-broken-ref-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (part_a, part_c, assembly) = (dir.join("part_a.sc"), dir.join("part_c.sc"), dir.join("assembly.sc"));

        let mut a = Session::default();
        run(&mut a, "parameters.add", json!({"name": "step_d", "expression": "12 mm"}));
        run(&mut a, "solid.cylinder", json!({"diameter": 20, "height": 20, "body_name": "SteppedPin"}));
        run(
            &mut a,
            "solid.cylinder",
            json!({"diameter": "step_d", "height": 10, "base": [0, 0, 20], "operation": "join", "targets": ["SteppedPin"]}),
        );
        run(&mut a, "file.save", json!({"path": &part_a}));

        save_box(&part_c, 10.0);

        let mut b = Session::default();
        run(&mut b, "component.insert_design", json!({"path": &part_a, "name": "Pin"}));
        run(&mut b, "component.insert_design", json!({"path": &part_c, "name": "Spacer", "translate": [40, 0, 0]}));
        let chamfer =
            run(&mut b, "solid.chamfer", json!({"edges": [[6, 0, 20]], "distance": 1, "body": "SteppedPin", "name": "Chamfer3"}))["feature"]
                .as_u64()
                .unwrap();
        let bracket =
            run(&mut b, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [80, 0, 0], "body_name": "Bracket"}))["feature"]
                .as_u64()
                .unwrap();
        let hole = run(
            &mut b,
            "solid.cylinder",
            json!({"diameter": 4, "height": 12, "base": [85, 5, -1], "operation": "cut", "targets": ["Bracket"], "name": "MountHole"}),
        )["feature"]
            .as_u64()
            .unwrap();
        run(&mut b, "file.save", json!({"path": &assembly}));
        assert_eq!(feature_error(&b, chamfer), None);
        assert_eq!(feature_error(&b, bracket), None);
        assert_eq!(feature_error(&b, hole), None);

        // Make the step flush with the Ø20 cylinder so the step edge Chamfer3 picked disappears,
        // and resize the second linked design at the same level.
        run(&mut a, "parameters.change", json!({"name": "step_d", "expression": "20 mm"}));
        run(&mut a, "file.save", json!({}));
        save_box(&part_c, 20.0);

        let update = run(&mut b, "component.update_links", json!({}));
        let updated: Vec<&str> = update["updated"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(updated.contains(&"Pin") && updated.contains(&"Spacer"), "both same-level links must update: {update}");
        assert_eq!(update["failed"], json!([]), "{update}");

        let links = run(&mut b, "component.links", json!({}));
        for entry in links["links"].as_array().unwrap() {
            assert_eq!(entry["changed"], json!(false), "{links}");
        }

        let err = feature_error(&b, chamfer).expect("Chamfer3 must be marked failed when its step edge is gone");
        assert!(
            solidcraft_doc::reselect_parts(&err).is_some() || (err.contains("no longer exists") && err.contains("reselect")),
            "expected clear reselect error on Chamfer3, got: {err}"
        );
        let warnings: Vec<&str> = update["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(
            warnings.iter().any(|w| w.contains("Chamfer3") && (w.contains("reselect") || w.contains("no longer exists"))),
            "update_links warnings must report Chamfer3's lost reference: {update}"
        );
        assert_eq!(feature_error(&b, bracket), None, "other features in B must still rebuild");
        assert_eq!(feature_error(&b, hole), None, "downstream features after Chamfer3 must still rebuild");

        let expected_without_chamfer = std::f64::consts::PI * 100.0 * 30.0 + (10.0 * 20.0 * 20.0) + (1000.0 - std::f64::consts::PI * 4.0 * 10.0);
        let actual = volume(&mut b);
        assert!((actual - expected_without_chamfer).abs() < 1.0, "expected updated bodies volume {expected_without_chamfer}, got {actual}");

        // Reselecting Chamfer3 onto a valid edge of the updated cylinder clears the error and rebuilds it.
        run(&mut b, "timeline.edit", json!({"feature": chamfer, "set": {"edges": [[10, 0, 30]]}}));
        assert_eq!(feature_error(&b, chamfer), None, "reselecting Chamfer3 must clear its error");
        let after_reselect = volume(&mut b);
        assert!(after_reselect < expected_without_chamfer - 1.0, "Chamfer3 must cut material after reselect: {after_reselect}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #24262: a design inserted from a file that itself links another design (two levels of
    /// links) measures exactly, as the part opened or inserted alone does: every body has its
    /// volume, mass and `closed`, none is left out unseen.
    #[test]
    fn insert_design_of_a_design_linking_a_design_measures_every_body_exactly() {
        for linked_bodies in [true, false] {
            let dir = std::env::temp_dir().join(format!("solidcraft-nested-measure-{linked_bodies}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let (a, b) = (dir.join("A.sc"), dir.join("B.sc"));
            save_box(&a, 10.0);
            let mut middle = Session::default();
            run(&mut middle, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
            run(&mut middle, "component.insert_design", json!({"path": a, "name": "Inner", "translate": [30, 0, 0]}));
            run(&mut middle, "file.save", json!({"path": b, "linked_bodies": linked_bodies}));
            let (b_volume, b_bodies) = {
                let m = run(&mut middle, "inspect.measure", json!({}));
                (m["total"]["volume_mm3"].as_f64().unwrap(), m["body_count"].as_u64().unwrap())
            };
            assert!((b_volume - 3000.0).abs() < 1e-6 && b_bodies == 2, "B alone: {b_volume} in {b_bodies} bodies");

            let mut parent = Session::default();
            run(&mut parent, "component.insert_design", json!({"path": b, "name": "Middle", "translate": [0, 100, 0]}));
            let m = run(&mut parent, "inspect.measure", json!({}));
            assert_eq!(m["body_count"], 2, "{m}");
            assert!((m["total"]["volume_mm3"].as_f64().unwrap() - 3000.0).abs() < 1e-6, "{m}");
            assert_eq!(m["total"]["open_bodies_skipped"], 0, "{m}");
            assert!(m.get("unmeasured_bodies").is_none() && m.get("warnings").is_none(), "{m}");
            for body in m["bodies"].as_array().unwrap() {
                assert_eq!(body["closed"], true, "{body}");
                assert!(body["volume_mm3"].as_f64().is_some_and(|v| v > 0.0), "{body}");
                assert!(body["mass_g"].as_f64().is_some_and(|v| v > 0.0), "{body}");
                assert!(body.get("error").is_none(), "{body}");
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    fn save_spec_boxes(path: &Path, items: &[(&str, [f64; 3], [f64; 3], &str, [u8; 3])]) -> Value {
        let mut part = Session::default();
        for &(name, size, corner, material, color) in items {
            let mut params = json!({
                "length": size[0],
                "width": size[1],
                "height": size[2],
                "corner": corner,
            });
            if !name.is_empty() {
                params["body_name"] = json!(name);
            }
            let made = run(&mut part, "solid.box", params);
            let actual = made["created_bodies"][0].as_str().unwrap().to_string();
            if material != solidcraft_doc::DEFAULT_MATERIAL {
                run(&mut part, "material.assign", json!({"bodies": [&actual], "material": material}));
            }
            part.doc_mut().appearances.bodies.insert(actual, solidcraft_doc::appearance::Look::custom(color, 1.0));
        }
        run(&mut part, "file.save", json!({"path": path}));
        run(&mut part, "component.properties", json!({}))
    }

    fn component_colors(s: &Session, component: u64) -> std::collections::BTreeMap<String, [u8; 3]> {
        let state = s.model.state();
        state.bodies.iter().filter(|b| b.component == component).map(|b| (b.name.clone(), s.doc.model_body_look(b).unwrap().color)).collect()
    }

    fn assert_close_f64(actual: f64, expected: f64, label: &str) {
        assert!((actual - expected).abs() < 1e-6, "{label}: expected {expected}, got {actual}");
    }

    #[test]
    fn same_count_reorder_and_replace_in_sc_link_preserves_names_materials_appearances_and_mass() {
        for clear_source_names in [false, true] {
            let dir = std::env::temp_dir().join(format!("solidcraft-link-same-count-replace-{clear_source_names}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let part = dir.join("part.sc");

            let initial = [
                ("PartA", [10.0, 10.0, 10.0], [0.0, 0.0, 0.0], "Steel", [10, 20, 30]),
                ("PartB", [12.0, 10.0, 10.0], [20.0, 0.0, 0.0], "Aluminum", [40, 50, 60]),
                ("PartC", [14.0, 10.0, 10.0], [45.0, 0.0, 0.0], "Copper", [70, 80, 90]),
                ("PartD", [16.0, 10.0, 10.0], [75.0, 0.0, 0.0], "Brass", [100, 110, 120]),
            ];
            save_spec_boxes(&part, &initial);

            let mut s = Session::default();
            let comp = run(&mut s, "component.insert_design", json!({"path": part}))["component"].as_u64().unwrap();
            assert_eq!(s.doc.links[&comp].source_names, vec!["PartA", "PartB", "PartC", "PartD"]);
            for body in ["PartA", "PartC"] {
                run(&mut s, "appearance.identification_color", json!({"body":body,"color":"#ff0000"}));
            }

            if clear_source_names {
                s.doc_mut().links.get_mut(&comp).unwrap().source_names.clear();
            }

            // Refactor child keeping the same body count (4 == 4): delete PartA and PartB,
            // reorder surviving PartD ahead of PartC, and add PartE and PartF at the end.
            let refactored = [
                ("PartD", [16.0, 10.0, 10.0], [75.0, 0.0, 0.0], "Brass", [100, 110, 120]),
                ("PartC", [14.0, 10.0, 10.0], [45.0, 0.0, 0.0], "Copper", [70, 80, 90]),
                ("PartE", [18.0, 10.0, 10.0], [105.0, 0.0, 0.0], "Titanium", [130, 140, 150]),
                ("PartF", [20.0, 10.0, 10.0], [140.0, 0.0, 0.0], "Oak", [160, 170, 180]),
            ];
            let child_props = save_spec_boxes(&part, &refactored);

            let updated = run(&mut s, "component.update_links", json!({}));
            assert_eq!(updated["updated"], json!(["part"]), "clear_source_names={clear_source_names}: {updated}");
            assert_eq!(s.doc.links[&comp].source_names, vec!["PartD", "PartC", "PartE", "PartF"]);

            assert_eq!(
                component_materials(&s, comp),
                std::collections::BTreeMap::from([
                    ("PartC".into(), "Copper".into()),
                    ("PartD".into(), "Brass".into()),
                    ("PartE".into(), "Titanium".into()),
                    ("PartF".into(), "Oak".into()),
                ])
            );
            assert_eq!(
                component_colors(&s, comp),
                std::collections::BTreeMap::from([
                    ("PartC".into(), [70, 80, 90]),
                    ("PartD".into(), [100, 110, 120]),
                    ("PartE".into(), [130, 140, 150]),
                    ("PartF".into(), [160, 170, 180]),
                ])
            );
            assert!(!s.doc.materials.contains_key("PartA"));
            assert!(!s.doc.materials.contains_key("PartB"));
            assert!(!s.doc.appearances.bodies.contains_key("PartA"));
            assert!(!s.doc.appearances.bodies.contains_key("PartB"));
            assert!(s.doc.identification_body("PartA").is_none());
            assert_eq!(s.doc.identification_body("PartC").unwrap().color, [255, 0, 0]);

            let parent_props = run(&mut s, "component.properties", json!({"component": comp}));
            assert_close_f64(parent_props["total"]["mass_g"].as_f64().unwrap(), child_props["total"]["mass_g"].as_f64().unwrap(), "total mass_g");
            for axis in 0..3 {
                assert_close_f64(
                    parent_props["total"]["center_of_mass"][axis].as_f64().unwrap(),
                    child_props["total"]["center_of_mass"][axis].as_f64().unwrap(),
                    &format!("center_of_mass[{axis}]"),
                );
            }

            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn same_count_pure_reorder_preserves_local_renames_overrides_and_duplicate_names() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-pure-reorder-dup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("part.sc");

        // Generic box names ("Body1", "Body2") become duplicate source name "part" on import.
        save_spec_boxes(
            &part,
            &[
                ("", [10.0, 10.0, 10.0], [0.0, 0.0, 0.0], "Steel", [10, 20, 30]),
                ("Plate", [12.0, 12.0, 12.0], [30.0, 0.0, 0.0], "Aluminum", [40, 50, 60]),
                ("", [14.0, 14.0, 14.0], [60.0, 0.0, 0.0], "Copper", [70, 80, 90]),
                ("Pin", [16.0, 16.0, 16.0], [90.0, 0.0, 0.0], "Brass", [100, 110, 120]),
            ],
        );

        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": part}))["component"].as_u64().unwrap();
        assert_eq!(s.doc.links[&comp].source_names, vec!["part", "Plate", "part", "Pin"]);

        run(&mut s, "body.rename", json!({"body": "Plate", "name": "Bracket"}));
        run(&mut s, "material.assign", json!({"bodies": ["Bracket"], "material": "Glass"}));
        s.doc_mut().appearances.bodies.insert("Bracket".into(), solidcraft_doc::appearance::Look::custom([200, 10, 10], 1.0));
        run(&mut s, "material.assign", json!({"bodies": ["part (2)"], "material": "Oak"}));

        // Pure reorder of all 4 bodies (keeping relative order of the two generic "part" bodies),
        // while updating Pin's material/appearance and Plate's source material/appearance.
        save_spec_boxes(
            &part,
            &[
                ("Pin", [16.0, 16.0, 16.0], [90.0, 0.0, 0.0], "Titanium", [150, 160, 170]),
                ("", [10.0, 10.0, 10.0], [0.0, 0.0, 0.0], "Steel", [10, 20, 30]),
                ("Plate", [12.0, 12.0, 12.0], [30.0, 0.0, 0.0], "ABS Plastic", [1, 2, 3]),
                ("", [14.0, 14.0, 14.0], [60.0, 0.0, 0.0], "Copper", [70, 80, 90]),
            ],
        );

        let updated = run(&mut s, "component.update_links", json!({}));
        assert_eq!(updated["updated"], json!(["part"]), "{updated}");
        assert_eq!(s.doc.links[&comp].source_names, vec!["Pin", "part", "Plate", "part"]);

        assert_eq!(
            component_materials(&s, comp),
            std::collections::BTreeMap::from([
                ("Bracket".into(), "Glass".into()),
                ("Pin".into(), "Titanium".into()),
                ("part".into(), "Steel".into()),
                ("part (2)".into(), "Oak".into()),
            ])
        );
        assert_eq!(
            component_colors(&s, comp),
            std::collections::BTreeMap::from([
                ("Bracket".into(), [200, 10, 10]),
                ("Pin".into(), [150, 160, 170]),
                ("part".into(), [10, 20, 30]),
                ("part (2)".into(), [70, 80, 90]),
            ])
        );
        let volumes: std::collections::BTreeMap<String, i64> =
            s.model.state().bodies.iter().filter(|b| b.component == comp).map(|b| (b.name.clone(), b.volume().unwrap().round() as i64)).collect();
        assert_eq!(
            volumes,
            std::collections::BTreeMap::from([("Bracket".into(), 1728), ("Pin".into(), 4096), ("part".into(), 1000), ("part (2)".into(), 2744),])
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_without_linked_bodies_realigns_same_count_reordered_and_replaced_child() {
        for clear_source_names in [false, true] {
            let dir = std::env::temp_dir().join(format!("solidcraft-link-open-same-count-{clear_source_names}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let part = dir.join("part.sc");
            let assembly = dir.join("assembly.sc");

            save_spec_boxes(
                &part,
                &[
                    ("PartA", [10.0, 10.0, 10.0], [0.0, 0.0, 0.0], "Steel", [10, 20, 30]),
                    ("PartB", [12.0, 10.0, 10.0], [20.0, 0.0, 0.0], "Aluminum", [40, 50, 60]),
                    ("PartC", [14.0, 10.0, 10.0], [45.0, 0.0, 0.0], "Copper", [70, 80, 90]),
                    ("PartD", [16.0, 10.0, 10.0], [75.0, 0.0, 0.0], "Brass", [100, 110, 120]),
                ],
            );

            let mut s = Session::default();
            let comp = run(&mut s, "component.insert_design", json!({"path": part}))["component"].as_u64().unwrap();
            if !clear_source_names {
                run(&mut s, "body.rename", json!({"body": "PartC", "name": "Mount"}));
                run(&mut s, "material.assign", json!({"bodies": ["Mount"], "material": "Glass"}));
            } else {
                // Legacy assembly without `source_names`: locally override PartC directly.
                run(&mut s, "material.assign", json!({"bodies": ["PartC"], "material": "Glass"}));
            }
            run(&mut s, "file.save", json!({"path": assembly, "linked_bodies": false}));

            if clear_source_names {
                let mut disk = solidcraft_io::read_design(&std::fs::read(&assembly).unwrap()).unwrap();
                disk.links.get_mut(&comp).unwrap().source_names.clear();
                std::fs::write(&assembly, solidcraft_io::write_design_container(&disk).unwrap()).unwrap();
            }

            // Refactor child keeping 4 bodies: delete PartA & PartB, reorder PartD & PartC, add PartE & PartF.
            save_spec_boxes(
                &part,
                &[
                    ("PartD", [16.0, 10.0, 10.0], [75.0, 0.0, 0.0], "Brass", [100, 110, 120]),
                    ("PartC", [14.0, 10.0, 10.0], [45.0, 0.0, 0.0], "Copper", [70, 80, 90]),
                    ("PartE", [18.0, 10.0, 10.0], [105.0, 0.0, 0.0], "Titanium", [130, 140, 150]),
                    ("PartF", [20.0, 10.0, 10.0], [140.0, 0.0, 0.0], "Oak", [160, 170, 180]),
                ],
            );

            let mut opened = Session::default();
            run(&mut opened, "doc.open", json!({"path": assembly}));

            if clear_source_names {
                // Without saved `source_names` (or stored STEP/records), old source order is
                // genuinely unknown on same-count `doc.open`, so the legacy local layout and
                // overrides stay untouched rather than guessing against local body names.
                assert_eq!(
                    component_materials(&opened, comp),
                    std::collections::BTreeMap::from([
                        ("PartA".into(), "Steel".into()),
                        ("PartB".into(), "Aluminum".into()),
                        ("PartC".into(), "Glass".into()),
                        ("PartD".into(), "Brass".into()),
                    ])
                );
            } else {
                let updated = run(&mut opened, "component.update_links", json!({}));
                assert_eq!(updated["updated"], json!(["part"]), "{updated}");
                assert_eq!(
                    component_materials(&opened, comp),
                    std::collections::BTreeMap::from([
                        ("Mount".into(), "Glass".into()),
                        ("PartD".into(), "Brass".into()),
                        ("PartE".into(), "Titanium".into()),
                        ("PartF".into(), "Oak".into()),
                    ])
                );
                assert!(!opened.doc.materials.contains_key("PartA"));
                assert!(!opened.doc.materials.contains_key("PartB"));
            }

            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn unchanged_same_count_child_preserves_local_rename_including_legacy_links() {
        for mode in ["with_source_names", "legacy_update", "legacy_open"] {
            let dir = std::env::temp_dir().join(format!("solidcraft-link-unchanged-rename-{mode}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let part = dir.join("part.sc");
            let assembly = dir.join("assembly.sc");

            save_spec_boxes(
                &part,
                &[
                    ("Plate", [10.0, 10.0, 10.0], [0.0, 0.0, 0.0], "Aluminum", [10, 20, 30]),
                    ("Block", [12.0, 10.0, 10.0], [20.0, 0.0, 0.0], "Steel", [40, 50, 60]),
                ],
            );

            let mut s = Session::default();
            let comp = run(&mut s, "component.insert_design", json!({"path": part}))["component"].as_u64().unwrap();
            run(&mut s, "body.rename", json!({"body": "Block", "name": "Mount"}));
            run(&mut s, "material.assign", json!({"bodies": ["Mount"], "material": "Copper"}));

            if mode == "legacy_update" {
                s.doc_mut().links.get_mut(&comp).unwrap().source_names.clear();
            } else if mode == "legacy_open" {
                run(&mut s, "file.save", json!({"path": assembly, "linked_bodies": false}));
                let mut disk = solidcraft_io::read_design(&std::fs::read(&assembly).unwrap()).unwrap();
                disk.links.get_mut(&comp).unwrap().source_names.clear();
                std::fs::write(&assembly, solidcraft_io::write_design_container(&disk).unwrap()).unwrap();
            }

            // Edit Plate's size and material while keeping exact same body names and order.
            save_spec_boxes(
                &part,
                &[
                    ("Plate", [10.0, 10.0, 20.0], [0.0, 0.0, 0.0], "Titanium", [10, 20, 30]),
                    ("Block", [12.0, 10.0, 10.0], [20.0, 0.0, 0.0], "Steel", [40, 50, 60]),
                ],
            );

            let mut target = if mode == "legacy_open" {
                let mut opened = Session::default();
                run(&mut opened, "doc.open", json!({"path": assembly}));
                opened
            } else {
                s
            };
            let updated = run(&mut target, "component.update_links", json!({}));
            assert_eq!(updated["updated"], json!(["part"]), "mode={mode}: {updated}");
            assert_eq!(
                component_materials(&target, comp),
                std::collections::BTreeMap::from([("Mount".into(), "Copper".into()), ("Plate".into(), "Titanium".into())])
            );

            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn realign_linked_bodies_handles_records_links_duplicates_and_legacy_files() {
        let props = |mat: &str| LinkedBodyProperties { material: mat.into(), ..Default::default() };
        let names = |list: &[&str]| list.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        let other = std::collections::HashSet::new();

        // 1. Records-backed link (empty `old_step`) with `source_names`: same-count reorder + replace
        //    preserves survivors and local renames, gives new bodies fresh baselines, and prunes deleted.
        let out = realign_linked_bodies(
            &names(&["PartA", "PartB", "PartC", "PartD"]),
            "",
            None,
            "",
            solidcraft_io::StepNames::default(),
            false,
            &names(&["PartA", "PartB", "Mount", "PartD"]),
            &[props("Steel"), props("Aluminum"), props("Copper"), props("Brass")],
            &names(&["PartD", "PartC", "PartE", "PartF"]),
            &other,
        );
        assert_eq!(out.body_names, names(&["PartD", "Mount", "PartE", "PartF"]));
        assert_eq!(out.inherited, vec![props("Brass"), props("Copper"), LinkedBodyProperties::default(), LinkedBodyProperties::default()]);
        assert_eq!(out.removed, names(&["PartA", "PartB"]));
        assert_eq!(out.old_slots, vec![Some(3), Some(2), None, None]);

        // 2. Duplicate source names reordered in a records-backed link keep deterministic nth-occurrence slots.
        let out = realign_linked_bodies(
            &names(&["Bolt", "Plate", "Bolt", "Nut"]),
            "",
            None,
            "",
            solidcraft_io::StepNames::default(),
            false,
            &names(&["Bolt", "Plate", "Bolt (2)", "Nut"]),
            &[props("Steel"), props("Aluminum"), props("Copper"), props("Brass")],
            &names(&["Plate", "Bolt", "Nut", "Bolt"]),
            &other,
        );
        assert_eq!(out.body_names, names(&["Plate", "Bolt", "Nut", "Bolt (2)"]));
        assert_eq!(out.inherited, vec![props("Aluminum"), props("Steel"), props("Brass"), props("Copper")]);
        assert!(out.removed.is_empty());
        assert_eq!(out.old_slots, vec![Some(1), Some(0), Some(3), Some(2)]);

        // 3. Legacy link (no `source_names`, empty `old_step`) with unchanged body count and a local rename:
        //    keep `old_names` and `old_inherited` untouched.
        let out = realign_linked_bodies(
            &[],
            "",
            None,
            "",
            solidcraft_io::StepNames::default(),
            false,
            &names(&["Plate", "Mount"]),
            &[props("Aluminum"), props("Steel")],
            &names(&["Plate", "Block"]),
            &other,
        );
        assert_eq!(out.body_names, names(&["Plate", "Mount"]));
        assert_eq!(out.inherited, vec![props("Aluminum"), props("Steel")]);
        assert!(out.removed.is_empty());

        // 4. Legacy link with a local rename on one of two duplicate bodies while child is unchanged:
        //    keep local names untouched.
        let out = realign_linked_bodies(
            &[],
            "",
            None,
            "",
            solidcraft_io::StepNames::default(),
            false,
            &names(&["Custom", "Bolt"]),
            &[props("Aluminum"), props("Steel")],
            &names(&["Bolt", "Bolt"]),
            &other,
        );
        assert_eq!(out.body_names, names(&["Custom", "Bolt"]));
        assert!(out.removed.is_empty());

        // 5. `[A, B]` locally renamed to `[Mount, A]`: without saved `source_names`, must NOT match
        //    `new_names[0] ("A")` against `old_names[1] ("A")` and swap overrides; with saved
        //    `source_names = ["A", "B"]`, matches by source name cleanly across unchanged or reordered updates.
        let out = realign_linked_bodies(
            &[],
            "",
            None,
            "",
            solidcraft_io::StepNames::default(),
            false,
            &names(&["Mount", "A"]),
            &[props("Steel"), props("Aluminum")],
            &names(&["A", "B"]),
            &other,
        );
        assert_eq!(out.body_names, names(&["Mount", "A"]));
        assert_eq!(out.inherited, vec![props("Steel"), props("Aluminum")]);
        assert!(out.removed.is_empty());
        assert_eq!(out.matched_count, 0);

        let out = realign_linked_bodies(
            &names(&["A", "B"]),
            "",
            None,
            "",
            solidcraft_io::StepNames::default(),
            false,
            &names(&["Mount", "A"]),
            &[props("Steel"), props("Aluminum")],
            &names(&["B", "A"]),
            &other,
        );
        assert_eq!(out.body_names, names(&["A", "Mount"]));
        assert_eq!(out.inherited, vec![props("Aluminum"), props("Steel")]);
        assert!(out.removed.is_empty());
        assert_eq!(out.old_slots, vec![Some(1), Some(0)]);
        assert_eq!(out.matched_count, 2);

        // 6. Removed locally renamed body (`Plate` -> `Mount`) replaced by a new body named `Mount`
        //    in the same update: reserve ALL old assembly names so the replacement gets `Mount (2)`.
        let out = realign_linked_bodies(
            &names(&["Plate", "Block"]),
            "",
            None,
            "",
            solidcraft_io::StepNames::default(),
            false,
            &names(&["Mount", "Block"]),
            &[props("Steel"), props("Aluminum")],
            &names(&["Mount", "Block"]),
            &other,
        );
        assert_eq!(out.body_names, names(&["Mount (2)", "Block"]));
        assert_eq!(out.inherited, vec![LinkedBodyProperties::default(), props("Aluminum")]);
        assert_eq!(out.removed, names(&["Mount"]));
        assert_eq!(out.old_slots, vec![None, Some(1)]);
    }

    #[test]
    fn unchanged_read_separates_step_naming_policies_and_flat_modes() {
        // The reads below rest on this test's READS cache entries, which other tests clear (#37675).
        let _reads_guard = READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("solidcraft-link-read-policy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let step_path = dir.join("bracket.step");

        let box_body = solidcraft_kernel::box_solid([0.0; 3].into(), [10.0, 10.0, 10.0].into()).unwrap();
        let at = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let products = vec![
            solidcraft_kernel::ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Asm".into(),
                bodies: Vec::new(),
                children: vec![(1, at, "Inst".into())],
            },
            solidcraft_kernel::ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Bracket".into(),
                bodies: vec![solidcraft_kernel::ExportBody { name: "SolidName".into(), body: &box_body, color: None }],
                children: Vec::new(),
            },
        ];
        let step_bytes = solidcraft_kernel::step_export_products(&products, 0, &solidcraft_kernel::StepHeader::default()).unwrap();
        std::fs::write(&step_path, &step_bytes).unwrap();
        let shown = step_path.to_string_lossy();
        let feat_solid = solidcraft_io::step_import_feature_named(step_bytes.as_bytes(), &shown, solidcraft_io::StepNames::Solid).unwrap();
        let feat_product = solidcraft_io::step_import_feature_named(step_bytes.as_bytes(), &shown, solidcraft_io::StepNames::Product).unwrap();
        assert_ne!(feat_solid.body_names, feat_product.body_names);

        let FeatureKind::Import { step: solid_step, records: solid_rec, .. } = &feat_solid.kind else { panic!("expected import") };
        let FeatureKind::Import { step: prod_step, records: prod_rec, .. } = &feat_product.kind else { panic!("expected import") };
        let bytes_hash = digest(step_bytes.as_bytes());
        let faces_hash = digest::<[Vec<String>]>(&[]);
        let nested_mode = StepImportMode { flat_skip: true, flat_names: false, ..Default::default() };
        let flat_mode = StepImportMode { flat_skip: true, flat_names: true, ..Default::default() };

        remember_read(&step_path, None, Some("solid"), nested_mode, bytes_hash, &feat_solid, &[], &[], &Default::default(), &[], &[]);
        assert!(
            unchanged_read(
                &step_path,
                None,
                Some("product"),
                nested_mode,
                bytes_hash,
                import_source_digest(prod_step, prod_rec.as_deref()),
                faces_hash,
                &[],
            )
            .is_none(),
            "cache entry created with `solid` policy must not satisfy `product` policy"
        );
        assert!(
            unchanged_read(
                &step_path,
                None,
                Some("solid"),
                flat_mode,
                bytes_hash,
                import_source_digest(solid_step, solid_rec.as_deref()),
                faces_hash,
                &[],
            )
            .is_none(),
            "nested cache entry must not satisfy flattened mode"
        );

        remember_read(&step_path, None, Some("product"), nested_mode, bytes_hash, &feat_product, &[], &[], &Default::default(), &[], &[]);
        let got_solid = unchanged_read(
            &step_path,
            None,
            Some("solid"),
            nested_mode,
            bytes_hash,
            import_source_digest(solid_step, solid_rec.as_deref()),
            faces_hash,
            &[],
        )
        .unwrap();
        let got_product = unchanged_read(
            &step_path,
            None,
            Some("product"),
            nested_mode,
            bytes_hash,
            import_source_digest(prod_step, prod_rec.as_deref()),
            faces_hash,
            &[],
        )
        .unwrap();
        assert_eq!(got_solid.3, feat_solid.body_names);
        assert_eq!(got_product.3, feat_product.body_names);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn removed_renamed_body_name_is_reserved_for_replacement_in_same_update() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-reserve-removed-name-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("part.sc");

        save_spec_boxes(
            &part,
            &[
                ("Plate", [10.0, 10.0, 10.0], [0.0, 0.0, 0.0], "Steel", [10, 20, 30]),
                ("Block", [12.0, 10.0, 10.0], [20.0, 0.0, 0.0], "Aluminum", [40, 50, 60]),
            ],
        );

        let mut s = Session::default();
        let comp = run(&mut s, "component.insert_design", json!({"path": part}))["component"].as_u64().unwrap();
        run(&mut s, "body.rename", json!({"body": "Plate", "name": "Mount"}));
        run(&mut s, "material.assign", json!({"bodies": ["Mount"], "material": "Copper"}));

        // Remove `Plate` (locally named `Mount`) and add a replacement body named `Mount` in the same update.
        save_spec_boxes(
            &part,
            &[
                ("Mount", [14.0, 10.0, 10.0], [40.0, 0.0, 0.0], "Brass", [100, 110, 120]),
                ("Block", [12.0, 10.0, 10.0], [20.0, 0.0, 0.0], "Aluminum", [40, 50, 60]),
            ],
        );

        let updated = run(&mut s, "component.update_links", json!({}));
        assert_eq!(updated["updated"], json!(["part"]), "{updated}");
        assert_eq!(
            component_materials(&s, comp),
            std::collections::BTreeMap::from([("Mount (2)".into(), "Brass".into()), ("Block".into(), "Aluminum".into())])
        );
        assert!(!s.doc.materials.contains_key("Mount"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn flattened_step_link_with_placeholder_body_keeps_product_name_when_geometry_unchanged() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-flat-placeholder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let step_path = dir.join("board.step");

        let pin = solidcraft_kernel::box_solid([0.0; 3].into(), [2.0, 2.0, 10.0].into()).unwrap();
        let at = |x: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]];
        let products = vec![
            solidcraft_kernel::ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Board".into(),
                bodies: Vec::new(),
                children: vec![(1, at(0.0), "U1".into()), (1, at(5.0), "U2".into())],
            },
            solidcraft_kernel::ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "U1".into(),
                bodies: Vec::new(),
                children: vec![(2, at(0.0), "Shape".into())],
            },
            solidcraft_kernel::ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Open CASCADE STEP translator 7.5 1.1".into(),
                bodies: vec![solidcraft_kernel::ExportBody { name: String::new(), body: &pin, color: None }],
                children: Vec::new(),
            },
        ];
        std::fs::write(&step_path, solidcraft_kernel::step_export_products(&products, 0, &solidcraft_kernel::StepHeader::default()).unwrap())
            .unwrap();

        let mut s = Session::default();
        let inserted = run(&mut s, "file.insert_step", json!({"path": step_path, "flatten": true}));
        let comp = inserted["component"].as_u64().unwrap();
        let feature = inserted["feature"].as_u64().unwrap();
        assert_eq!(s.doc.feature(feature).unwrap().body_names, vec!["U1", "U1 (2)"]);
        assert_eq!(s.doc.links[&comp].source_names, vec!["U1", "U1"]);

        // Force a reread with unchanged geometry (`update_links` via `source_bodies`, then a second `update_links` via `unchanged_read`).
        s.doc_mut().links.get_mut(&comp).unwrap().file_sha256 = None;
        let first_update = run(&mut s, "component.update_links", json!({}));
        assert_eq!(first_update["failed"], json!([]), "{first_update}");
        assert_eq!(s.doc.feature(feature).unwrap().body_names, vec!["U1", "U1 (2)"]);
        assert_eq!(s.doc.links[&comp].source_names, vec!["U1", "U1"]);

        s.doc_mut().links.get_mut(&comp).unwrap().file_sha256 = None;
        let second_update = run(&mut s, "component.update_links", json!({}));
        assert_eq!(second_update["failed"], json!([]), "{second_update}");
        assert_eq!(s.doc.feature(feature).unwrap().body_names, vec!["U1", "U1 (2)"]);
        assert_eq!(s.doc.links[&comp].source_names, vec!["U1", "U1"]);

        let assembly = dir.join("assembly.sc");
        run(&mut s, "file.save", json!({"path": assembly, "linked_bodies": false}));
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": assembly}));
        assert_eq!(opened.doc.feature(feature).unwrap().body_names, vec!["U1", "U1 (2)"]);
        assert_eq!(opened.doc.links[&comp].source_names, vec!["U1", "U1"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_without_linked_bodies_remaps_cosmetic_threads_on_reordered_child() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-open-remap-threads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("part.sc");
        let assembly = dir.join("assembly.sc");

        {
            let mut p = Session::default();
            run(&mut p, "solid.cylinder", json!({"radius": 3, "height": 10, "body_name": "Stud"}));
            run(&mut p, "solid.thread", json!({"face": [3, 0, 5], "designation": "M6", "length": 5, "from": [3, 0, 0]}));
            run(&mut p, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Plate"}));
            run(&mut p, "file.save", json!({"path": part}));
        }

        let mut s = Session::default();
        let inserted = run(&mut s, "component.insert_design", json!({"path": part}));
        let feature = inserted["feature"].as_u64().unwrap();
        run(&mut s, "body.rename", json!({"body": "Stud", "name": "Anchor"}));
        assert_eq!(s.model.state().threads.len(), 1);
        assert_eq!(s.model.state().threads[0].body, "Anchor");
        run(&mut s, "file.save", json!({"path": assembly, "linked_bodies": false}));

        // Reorder the child's bodies on disk (`[Stud, Plate]` -> `[Plate, Stud]`) while keeping the thread on `Stud`.
        {
            let mut p = Session::default();
            run(&mut p, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Plate"}));
            run(&mut p, "solid.cylinder", json!({"radius": 3, "height": 10, "body_name": "Stud"}));
            run(&mut p, "solid.thread", json!({"face": [3, 0, 5], "designation": "M6", "length": 5, "from": [3, 0, 0]}));
            run(&mut p, "file.save", json!({"path": part}));
        }

        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": assembly}));
        let f = opened.doc.feature(feature).unwrap();
        assert_eq!(f.body_names, vec!["Plate", "Anchor"]);
        assert_eq!(f.link_threads.len(), 2);
        assert!(f.link_threads[0].is_empty());
        assert_eq!(f.link_threads[1].len(), 1);
        assert_eq!(opened.model.state().threads.len(), 1);
        assert_eq!(opened.model.state().threads[0].body, "Anchor");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_realign_without_source_names_realigns_exact_name_permutation() {
        let names = |list: &[&str]| list.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        let props = |mat: &str| LinkedBodyProperties { material: mat.into(), ..LinkedBodyProperties::default() };
        let other = std::collections::HashSet::new();

        // Exact multiset permutation with empty legacy `old_source_names` / no STEP/records:
        // realigns names, inherited properties, and slots rather than mis-mapping by index.
        let out = realign_linked_bodies(
            &[],
            "",
            None,
            "",
            solidcraft_io::StepNames::default(),
            false,
            &names(&["ShellA:2", "Pin:1", "Bolt:7"]),
            &[props("Aluminum"), props("Steel"), props("Brass")],
            &names(&["Pin:1", "Bolt:7", "ShellA:2"]),
            &other,
        );
        assert_eq!(out.body_names, names(&["Pin:1", "Bolt:7", "ShellA:2"]));
        assert_eq!(out.inherited, vec![props("Steel"), props("Brass"), props("Aluminum")]);
        assert!(out.removed.is_empty());
        assert_eq!(out.old_slots, vec![Some(1), Some(2), Some(0)]);
        assert_eq!(out.matched_count, 3);

        // Duplicate-name permutation preserves deterministic occurrence order within duplicates.
        let out = realign_linked_bodies(
            &[],
            "",
            None,
            "",
            solidcraft_io::StepNames::default(),
            false,
            &names(&["Bolt", "Plate", "Bolt"]),
            &[props("Steel"), props("Aluminum"), props("Brass")],
            &names(&["Plate", "Bolt", "Bolt"]),
            &other,
        );
        assert_eq!(out.body_names, names(&["Plate", "Bolt", "Bolt"]));
        assert_eq!(out.inherited, vec![props("Aluminum"), props("Steel"), props("Brass")]);
        assert_eq!(out.old_slots, vec![Some(1), Some(0), Some(2)]);
        assert_eq!(out.matched_count, 3);
    }

    #[test]
    fn link_mode_reuses_in_memory_cache_and_re_evaluates_on_change() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-mode-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sub_path = dir.join("sub.sc");
        let save_subassembly = |path: &Path, arm_len: f64| {
            let mut sub = Session::default();
            run(&mut sub, "component.create", json!({"name": "Base", "grounded": true}));
            run(&mut sub, "solid.box", json!({"length": 40, "width": 20, "height": 5, "body_name": "BaseBody"}));
            run(&mut sub, "component.create", json!({"name": "Arm", "grounded": false}));
            run(&mut sub, "solid.box", json!({"length": arm_len, "width": 4, "height": 4, "corner": [0, 8, 5], "body_name": "ArmBody"}));
            run(
                &mut sub,
                "joint.create",
                json!({
                    "type": "revolute",
                    "name": "Hinge",
                    "limits": [[-90, 90]],
                    "a": {"occurrence": "Base", "point": [0, 10, 7], "z": [0, 0, 1]},
                    "b": {"occurrence": "Arm", "point": [0, 10, 7], "z": [0, 0, 1]},
                }),
            );
            run(&mut sub, "file.save", json!({"path": path}));
        };

        save_subassembly(&sub_path, 30.0);
        let mut s = Session::default();
        let inserted = run(&mut s, "component.insert_design", json!({"path": &sub_path, "structure": false}));
        let comp = inserted["component"].as_u64().unwrap();

        // Off-thread `Work::Ahead` evaluation populates the per-command `KeptResults` cache, and
        // replaying the same `component.link_mode` on the window session with that `kept` reuses
        // it without a second evaluation; once `kept` is cleared, a later command reads fresh.
        let params = json!({"component": comp, "structure": true, "flexible": true});
        let ahead = s.ahead();
        let kept = ahead.kept();
        EVALUATED.with(|n| n.replace(0));
        let replies = ahead.replies(&[("component.link_mode".to_string(), params.clone())]);
        let r1 = replies.into_iter().next().unwrap().unwrap();
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 1);
        s.model.keep(Some(kept));
        let r2 = run(&mut s, "component.link_mode", params.clone());
        s.model.keep(None);
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 1, "replayed link_mode must hit per-command LinkedDesignCache");
        assert_eq!(r2["subcomponents"], r1["subcomponents"]);
        assert_eq!(r2["joints"], r1["joints"]);
        assert_eq!(r2["subcomponents"], 2);
        assert_eq!(r2["joints"], 1);
        assert!((volume(&mut s) - 4480.0).abs() < 1e-6, "{}", volume(&mut s));

        // Modifying the linked file on disk triggers re-evaluation on the next command.
        save_subassembly(&sub_path, 50.0);
        EVALUATED.with(|n| n.replace(0));
        run(&mut s, "component.link_mode", params);
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 1);
        assert!((volume(&mut s) - 4800.0).abs() < 1e-6, "{}", volume(&mut s));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #32453: Relink Source computed ahead keeps the linked design's evaluation for the window's
    /// run of the same command. A design saved without the bodies of its own links reads those
    /// files as it opens, so when one of them is saved again between the two runs, the window's
    /// run reads it again and links the new bodies, as a run on the window alone would.
    #[test]
    fn window_run_reads_a_nested_design_saved_again_after_the_ahead_run() {
        let dir = std::env::temp_dir().join(format!("solidcraft-nested-saved-between-runs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (leaf, sub) = (dir.join("leaf.sc"), dir.join("sub.sc"));
        save_box(&leaf, 10.0); // 2000
        {
            let mut part = Session::default();
            run(&mut part, "component.create", json!({"name": "Frame", "grounded": true}));
            run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "FrameBody"})); // 1000
            run(&mut part, "component.insert_design", json!({"path": &leaf, "name": "Leaf", "translate": [30, 0, 0]}));
            run(&mut part, "file.save", json!({"path": &sub, "linked_bodies": false}));
        }
        let sub_bytes = std::fs::read(&sub).unwrap();

        let placeholder = dir.join("placeholder.sc");
        save_box(&placeholder, 5.0); // 1000
        let mut s = Session::default();
        let inserted = run(&mut s, "component.insert_design", json!({"path": &placeholder, "name": "Sub", "structure": false}));
        let relink = json!({"component": inserted["component"].as_u64().unwrap(), "path": &sub});
        let ahead = s.ahead();
        let kept = ahead.kept();
        let replies = ahead.replies(&[("component.relink".to_string(), relink.clone())]);
        assert!(replies.into_iter().next().unwrap().is_ok());

        // The nested design is saved again between the two runs; the design linked is not.
        save_box(&leaf, 30.0); // 6000
        assert_eq!(std::fs::read(&sub).unwrap(), sub_bytes);

        s.model.keep(Some(kept));
        run(&mut s, "component.relink", relink);
        s.model.keep(None);
        assert!((volume(&mut s) - 7000.0).abs() < 1e-6, "the window's run links the new nested bodies: {}", volume(&mut s));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nested_linked_design_change_on_disk_is_picked_up_by_update_links_and_link_mode() {
        let dir = std::env::temp_dir().join(format!("solidcraft-nested-link-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let leaf_path = dir.join("leaf.sc");
        let leaf_v2 = dir.join("leaf_v2.sc");
        let leaf_v3 = dir.join("leaf_v3.sc");
        let sub_path = dir.join("sub.sc");

        // Pre-build three versions of leaf design C (10x20xH => volume 200*H).
        save_box(&leaf_path, 10.0); // 2000
        save_box(&leaf_v2, 30.0); // 6000
        save_box(&leaf_v3, 45.0); // 9000

        // Sub-assembly B links leaf C and saves without embedded linked bodies so B's file on disk
        // stays unchanged when C is edited.
        {
            let mut sub = Session::default();
            run(&mut sub, "component.create", json!({"name": "Frame", "grounded": true}));
            run(&mut sub, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "FrameBody"})); // 1000
            run(&mut sub, "component.insert_design", json!({"path": &leaf_path, "name": "Leaf", "translate": [30, 0, 0]}));
            run(&mut sub, "file.save", json!({"path": &sub_path, "linked_bodies": false}));
        }
        let sub_bytes_before = std::fs::read(&sub_path).unwrap();

        // Top assembly A links sub-assembly B, then runs `component.link_mode` via `Work::Ahead`
        // + window-thread repeat, populating and reusing the per-command cache.
        let mut top = Session::default();
        let inserted = run(&mut top, "component.insert_design", json!({"path": &sub_path, "name": "Sub", "structure": false}));
        let comp = inserted["component"].as_u64().unwrap();
        assert!((volume(&mut top) - 3000.0).abs() < 1e-6, "{}", volume(&mut top));

        let mode_on = json!({"component": comp, "structure": true});
        let ahead = top.ahead();
        let kept = ahead.kept();
        EVALUATED.with(|n| n.replace(0));
        let replies = ahead.replies(&[("component.link_mode".to_string(), mode_on.clone())]);
        assert!(replies.into_iter().next().unwrap().is_ok());
        let ahead_evals = EVALUATED.with(std::cell::Cell::get);
        assert_eq!(ahead_evals, 2, "ahead run evaluates B and nested C once each");
        top.model.keep(Some(kept));
        run(&mut top, "component.link_mode", mode_on);
        top.model.keep(None);
        // B was saved without C's bodies, so the copy keeps no evaluation of B: the window's run
        // evaluates B again and, as B opens, C (#32453).
        assert_eq!(EVALUATED.with(std::cell::Cell::get), ahead_evals + 2, "window repeat evaluates B and nested C again");
        assert!((volume(&mut top) - 3000.0).abs() < 1e-6, "{}", volume(&mut top));

        // Modify nested design C externally on disk (without touching B or calling `file.save`):
        // B's file bytes and top-level sha256 are unchanged, yet `component.update_links` must
        // pick up C's new geometry (1000 + 6000 = 7000).
        std::fs::copy(&leaf_v2, &leaf_path).unwrap();
        assert_eq!(std::fs::read(&sub_path).unwrap(), sub_bytes_before);
        let updated = run(&mut top, "component.update_links", json!({}));
        assert_eq!(updated["updated"], json!(["Sub"]), "{updated}");
        assert!((volume(&mut top) - 7000.0).abs() < 1e-6, "{}", volume(&mut top));

        // Modify nested design C externally on disk again without touching B: a subsequent
        // `component.link_mode` command must also see fresh disk contents (1000 + 9000 = 10000),
        // not a stale entry from the earlier command.
        std::fs::copy(&leaf_v3, &leaf_path).unwrap();
        assert_eq!(std::fs::read(&sub_path).unwrap(), sub_bytes_before);
        let mode_off = json!({"component": comp, "structure": false});
        let ahead2 = top.ahead();
        let kept2 = ahead2.kept();
        EVALUATED.with(|n| n.replace(0));
        let replies2 = ahead2.replies(&[("component.link_mode".to_string(), mode_off.clone())]);
        assert!(replies2.into_iter().next().unwrap().is_ok());
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 2);
        top.model.keep(Some(kept2));
        run(&mut top, "component.link_mode", mode_off);
        top.model.keep(None);
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 4, "the window's run evaluates B and nested C again after the copy's 2");
        assert!((volume(&mut top) - 10_000.0).abs() < 1e-6, "{}", volume(&mut top));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn link_mode_respects_cancellation_and_leaves_session_unchanged() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-mode-cancel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sub_path = dir.join("sub.json");
        {
            let mut sub = Session::default();
            run(&mut sub, "component.create", json!({"name": "Block", "grounded": true}));
            run(&mut sub, "solid.box", json!({"length": 10, "width": 20, "height": 5, "body_name": "BlockBody"}));
            run(&mut sub, "file.save", json!({"path": &sub_path}));
        }

        let mut s = Session::default();
        let inserted = run(&mut s, "component.insert_design", json!({"path": &sub_path, "structure": false}));
        let comp = inserted["component"].as_u64().unwrap();
        let doc_before = s.doc.clone();
        let undo_before = s.undo.len();

        // Pre-cancelled progress stops immediately before reading or evaluating.
        let pre_cancelled = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        pre_cancelled.cancel();
        EVALUATED.with(|n| n.replace(0));
        let err = solidcraft_doc::progress::watch(pre_cancelled, || s.execute("component.link_mode", &json!({"component": comp, "structure": true})))
            .unwrap_err();
        assert!(matches!(err, EngineError::Cancelled(_)) || err.to_string().contains("cancelled"), "{err}");
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 0);
        assert_eq!(s.doc, doc_before);
        assert_eq!(s.undo.len(), undo_before);
        assert!(s.doc.links[&comp].tree.is_none());

        // Mid-evaluation cancellation via `hold_at(0)` aborts without caching or mutating `s`.
        let mid_cancel = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        mid_cancel.hold_at(0);
        let watcher = mid_cancel.clone();
        let canceller = std::thread::spawn(move || {
            let start = std::time::Instant::now();
            while watcher.features().1 == 0 && start.elapsed() < std::time::Duration::from_secs(10) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            watcher.cancel();
        });
        let err = solidcraft_doc::progress::watch(mid_cancel, || s.execute("component.link_mode", &json!({"component": comp, "structure": true})))
            .unwrap_err();
        canceller.join().unwrap();
        assert!(matches!(err, EngineError::Cancelled(_)) || err.to_string().contains("cancelled"), "{err}");
        assert_eq!(s.doc, doc_before);
        assert_eq!(s.undo.len(), undo_before);
        assert!(s.doc.links[&comp].tree.is_none());

        // A subsequent non-cancelled run succeeds cleanly (cancelled run did not poison the cache).
        let ok = run(&mut s, "component.link_mode", json!({"component": comp, "structure": true}));
        assert_eq!(ok["subcomponents"], 1);
        assert!(s.doc.links[&comp].tree.is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Build a synthetic part with valid solid bodies and one pocket-dependent fillet; suppressing
    /// `Pocket` breaks `Round` while `Block` and `Extra` remain valid so `file.save` keeps a
    /// current model cache with `Round`'s exact saved error.
    fn save_part_with_optional_error(path: &Path, extra_height: f64, broken: bool, cache: bool) -> Option<String> {
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Block"}));
        run(&mut part, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 0, 15], "operation": "cut", "name": "Pocket"}));
        run(&mut part, "solid.fillet", json!({"edges": [[2.5, 5, 15]], "radius": 1, "name": "Round"}));
        run(
            &mut part,
            "solid.box",
            json!({"length": 10, "width": 10, "height": extra_height, "corner": [40, 0, 0], "operation": "new", "name": "Extra"}),
        );
        if broken {
            run(&mut part, "timeline.suppress", json!({"feature": "Pocket", "suppressed": true}));
        }
        let err = part.model.results.iter().find_map(|r| r.error.clone());
        assert_eq!(err.is_some(), broken, "expected broken={broken}, got {err:?}");
        run(&mut part, "file.save", json!({"path": path, "cache": cache}));
        err
    }

    #[test]
    fn errored_linked_design_fast_fails_from_current_cache_in_update_links_and_link_mode() {
        let _failed_guard = FAILED_DESIGN_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("solidcraft-fast-fail-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part_path = dir.join("part.sc");

        save_part_with_optional_error(&part_path, 10.0, false, true);
        let mut top = Session::default();
        let inserted = run(&mut top, "component.insert_design", json!({"path": &part_path, "name": "Part", "structure": false}));
        let comp = inserted["component"].as_u64().unwrap();

        // Save the linked design with valid bodies + 1 errored feature and a current model cache.
        let feature_err = save_part_with_optional_error(&part_path, 10.0, true, true).expect("broken feature error");
        let saved_bytes = std::fs::read(&part_path).unwrap();
        assert!(solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(&saved_bytes)).unwrap().has_model_cache());
        let expected_suffix = format!("the design has a feature that fails ({feature_err}); fix it before linking it");

        let reset = || {
            EVALUATED.with(|n| n.replace(0));
            FAST_FAILED.with(|n| n.replace(0));
            FAILED_CACHE_HITS.with(|n| n.replace(0));
        };

        // 1. `component.update_links` fast-fails directly from the current saved model cache.
        clear_failed_design_reads();
        reset();
        let update_err = top.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
        assert!(update_err.contains(&expected_suffix), "{update_err}");
        assert_eq!(FAST_FAILED.with(std::cell::Cell::get), 1, "expected saved-cache fast-fail");
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 0, "must not open/evaluate errored cached design");
        assert_eq!(FAILED_CACHE_HITS.with(std::cell::Cell::get), 0);

        // 2. `component.link_mode` also fast-fails from the current saved model cache when cold.
        clear_failed_design_reads();
        reset();
        let mode_err = top.execute("component.link_mode", &json!({"component": comp, "structure": true})).unwrap_err().to_string();
        assert!(mode_err.contains(&expected_suffix), "{mode_err}");
        assert_eq!(FAST_FAILED.with(std::cell::Cell::get), 1);
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 0);
        assert_eq!(FAILED_CACHE_HITS.with(std::cell::Cell::get), 0);

        // 3. Suppressing the failing feature (`Round`) and re-saving must not trigger fast-fail.
        {
            let mut part = Session::default();
            run(&mut part, "doc.open", json!({"path": &part_path}));
            run(&mut part, "timeline.suppress", json!({"feature": "Round", "suppressed": true}));
            assert!(part.model.results.iter().all(|r| r.error.is_none()));
            run(&mut part, "file.save", json!({"path": &part_path, "cache": true}));
        }
        reset();
        let updated = run(&mut top, "component.update_links", json!({"component": comp}));
        assert_eq!(updated["updated"], json!(["Part"]), "{updated}");
        assert_eq!(FAST_FAILED.with(std::cell::Cell::get), 0);
        assert_eq!(FAILED_CACHE_HITS.with(std::cell::Cell::get), 0);
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_design_cache_does_not_keep_stale_failure_after_nested_link_is_fixed() {
        let _failed_guard = FAILED_DESIGN_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("solidcraft-nested-link-failed-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let b_path = dir.join("b.sc");
        let a_path = dir.join("a.sc");

        save_part_with_optional_error(&b_path, 10.0, false, true);
        let mut a_session = Session::default();
        run(&mut a_session, "component.insert_design", json!({"path": &b_path, "name": "B", "structure": false}));
        run(&mut a_session, "file.save", json!({"path": &a_path, "linked_bodies": false}));
        let a_bytes_before = std::fs::read(&a_path).unwrap();

        clear_failed_design_reads();
        let mut top = Session::default();
        let inserted = run(&mut top, "component.insert_design", json!({"path": &a_path, "name": "A", "structure": false}));
        let comp = inserted["component"].as_u64().unwrap();

        // Break B while leaving A's bytes untouched: A's read/update fails.
        save_part_with_optional_error(&b_path, 10.0, true, true).expect("broken B error");
        let err = top.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
        assert!(!err.is_empty());

        // Fix B while leaving A's bytes unchanged: A must NOT keep a cached failure and must succeed.
        save_part_with_optional_error(&b_path, 12.0, false, true);
        assert_eq!(std::fs::read(&a_path).unwrap(), a_bytes_before, "A's own file bytes stayed unchanged");
        let updated = run(&mut top, "component.update_links", json!({"component": comp}));
        assert_eq!(updated["updated"], json!(["A"]), "{updated}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn repeated_update_links_and_link_mode_hit_error_cache_and_invalidate_on_fix() {
        let _failed_guard = FAILED_DESIGN_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("solidcraft-error-cache-invalidation-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part_path = dir.join("part.sc");

        save_part_with_optional_error(&part_path, 10.0, false, true);
        let mut top = Session::default();
        let inserted = run(&mut top, "component.insert_design", json!({"path": &part_path, "name": "Part", "structure": false}));
        let comp = inserted["component"].as_u64().unwrap();

        // Save the broken design WITHOUT a model cache so the first read must evaluate in full.
        let feature_err = save_part_with_optional_error(&part_path, 10.0, true, false).expect("broken feature error");
        let expected_suffix = format!("the design has a feature that fails ({feature_err}); fix it before linking it");

        let reset = || {
            EVALUATED.with(|n| n.replace(0));
            FAST_FAILED.with(|n| n.replace(0));
            FAILED_CACHE_HITS.with(|n| n.replace(0));
        };

        // First `update_links`: full evaluation fails and populates `FAILED_DESIGN_READS`.
        clear_failed_design_reads();
        reset();
        let err1 = top.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
        assert!(err1.contains(&expected_suffix), "{err1}");
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 1);
        assert_eq!(FAST_FAILED.with(std::cell::Cell::get), 0);
        assert_eq!(FAILED_CACHE_HITS.with(std::cell::Cell::get), 0);

        // Second `update_links` on unchanged errored file hits `FAILED_DESIGN_READS` with 0 evals.
        reset();
        let err2 = top.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
        assert_eq!(err2, err1);
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 0);
        assert_eq!(FAST_FAILED.with(std::cell::Cell::get), 0);
        assert_eq!(FAILED_CACHE_HITS.with(std::cell::Cell::get), 1);

        // `link_mode` on the same unchanged errored file also hits `FAILED_DESIGN_READS`.
        reset();
        let mode_err = top.execute("component.link_mode", &json!({"component": comp, "structure": true})).unwrap_err().to_string();
        assert!(mode_err.contains(&expected_suffix), "{mode_err}");
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 0);
        assert_eq!(FAST_FAILED.with(std::cell::Cell::get), 0);
        assert_eq!(FAILED_CACHE_HITS.with(std::cell::Cell::get), 1);

        // Fixing and resaving the `.sc` changes its SHA-256, invalidating the error cache.
        save_part_with_optional_error(&part_path, 25.0, false, true);
        reset();
        let updated = run(&mut top, "component.update_links", json!({"component": comp}));
        assert_eq!(updated["updated"], json!(["Part"]), "{updated}");
        assert_eq!(FAILED_CACHE_HITS.with(std::cell::Cell::get), 0);
        assert_eq!(EVALUATED.with(std::cell::Cell::get), 1);

        // Nested-link safety: a sub-assembly saved with `linked_bodies: false` must never be cached
        // in `FAILED_DESIGN_READS`, so fixing its nested leaf on disk immediately succeeds.
        let leaf_path = dir.join("leaf.sc");
        let sub_path = dir.join("sub.sc");
        save_part_with_optional_error(&leaf_path, 10.0, false, true);
        {
            let mut sub = Session::default();
            run(&mut sub, "component.insert_design", json!({"path": &leaf_path, "name": "Leaf"}));
            run(&mut sub, "file.save", json!({"path": &sub_path, "linked_bodies": false}));
        }
        let mut parent = Session::default();
        let sub_comp = run(&mut parent, "component.insert_design", json!({"path": &sub_path, "name": "Sub"}))["component"].as_u64().unwrap();
        // Break the nested leaf without touching `sub.sc`.
        save_part_with_optional_error(&leaf_path, 10.0, true, false);
        reset();
        let nested_err = parent.execute("component.update_links", &json!({"component": sub_comp})).unwrap_err().to_string();
        assert!(nested_err.contains("the design has a feature that fails"), "{nested_err}");
        // Fix the nested leaf on disk without modifying `sub.sc` at all: must succeed cleanly.
        save_part_with_optional_error(&leaf_path, 25.0, false, true);
        let nested_ok = run(&mut parent, "component.update_links", json!({"component": sub_comp}));
        assert_eq!(nested_ok["updated"], json!(["Sub"]), "{nested_ok}");
        assert!(nested_ok["failed"].as_array().is_some_and(Vec::is_empty), "{nested_ok}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_errored_feature_declines_fast_path_for_mesh_convert() {
        let validation = solidcraft_kernel::Validation::default();
        let validation_str = validation.id();
        let mut doc = Document::new("MeshConvertPart");
        let mc_id = doc
            .add_feature(
                FeatureKind::MeshConvert {
                    body: "Mesh".into(),
                    tolerance: "0.01 mm".into(),
                    method: Default::default(),
                    repair: false,
                    keep_mesh: false,
                    named_by_inputs: false,
                    parts_apart: false,
                },
                None,
            )
            .unwrap();
        let active_saved = solidcraft_doc::SavedModel {
            records: json!({
                "validation": validation_str,
                "tolerance_heal": solidcraft_kernel::heals_tolerance_defects(),
                "states": [],
                "named_faces": [],
                "features": [{
                    "id": mc_id,
                    "skipped": false,
                    "errored": true,
                    "error": "Convert Mesh is not available in this build",
                }],
            }),
            bodies: Vec::new(),
        };
        assert_eq!(
            saved_errored_feature(&doc, &active_saved, validation),
            None,
            "active MeshConvert must decline fast-fail so Cargo-feature differences fall back to Model::adopt",
        );

        // Suppressed MeshConvert must not prevent an unrelated errored feature from fast-failing.
        doc.feature_mut(mc_id).unwrap().suppressed = true;
        let mut other_session = Session::default();
        run(&mut other_session, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Box"}));
        let box_feat = other_session.doc.features.last().cloned().unwrap();
        let other_id = doc.add_feature(box_feat.kind, None).unwrap();
        let suppressed_saved = solidcraft_doc::SavedModel {
            records: json!({
                "validation": validation_str,
                "tolerance_heal": solidcraft_kernel::heals_tolerance_defects(),
                "states": [],
                "named_faces": [],
                "features": [
                    {"id": mc_id, "skipped": true, "errored": false},
                    {"id": other_id, "skipped": false, "errored": true, "error": "cannot build feature"},
                ],
            }),
            bodies: Vec::new(),
        };
        assert_eq!(saved_errored_feature(&doc, &suppressed_saved, validation).as_deref(), Some("cannot build feature"));
    }

    /// A linked design is built on the kernel of the design that links it, whatever the program
    /// runs on, and one that fails there is not reported as failed to a design on another: the
    /// probe makes no ball, solidcore does.
    #[test]
    fn a_linked_design_is_built_on_the_kernel_of_the_design_that_links_it() {
        let _lock = FAILED_DESIGN_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_failed_design_reads();
        let mut part = Session::default();
        run(&mut part, "solid.sphere", json!({"radius": 5}));
        let bytes = solidcraft_io::write_design(&part.doc).unwrap();
        let source = Source::File(std::env::temp_dir().join(format!("solidcraft-linked-ball-{}.sc", std::process::id())));
        let read = || design_bodies(&source, &bytes, None, Default::default(), false, false).map(drop);
        let probe = solidcraft_kernel::held_kernel::WorkKernel::only(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
        let refused = probe.run(read).unwrap_err().to_string();
        assert!(refused.contains("has a feature that fails") && refused.contains("probe"), "{refused}");
        read().unwrap();
        FAILED_CACHE_HITS.with(|n| n.replace(0));
        assert_eq!(probe.run(read).unwrap_err().to_string(), refused);
        assert_eq!(FAILED_CACHE_HITS.with(std::cell::Cell::get), 1, "remembered for the kernel it failed on");
        clear_failed_design_reads();
    }

    /// `--release` A+B benchmark comparing cold full evaluation of a multi-feature errored linked
    /// `.sc` design against (B1) saved-cache fast-fail and (B2) repeated negative-cache hits.
    #[test]
    #[ignore]
    fn bench_errored_linked_design_fast_fail_ab() {
        let _failed_guard = FAILED_DESIGN_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("solidcraft-bench-errored-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cached_path = dir.join("multi_cached.sc");
        let uncached_path = dir.join("multi_uncached.sc");

        // Build a synthetic multi-feature part with 20 valid features + 1 failing fillet.
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 120, "width": 40, "height": 20, "name": "Base"}));
        for k in 0..8 {
            let x = 8.0 + f64::from(k) * 14.0;
            run(
                &mut part,
                "solid.box",
                json!({"length": 6, "width": 6, "height": 6, "corner": [x, 17, 14], "operation": "cut", "name": format!("Slot{k}")}),
            );
            run(&mut part, "solid.fillet", json!({"edges": [[x + 3.0, 23.0, 14.0]], "radius": 0.8, "name": format!("SlotRound{k}")}));
        }
        run(&mut part, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 0, 15], "operation": "cut", "name": "Pocket"}));
        run(&mut part, "solid.fillet", json!({"edges": [[2.5, 5, 15]], "radius": 1, "name": "FailRound"}));
        run(&mut part, "timeline.suppress", json!({"feature": "Pocket", "suppressed": true}));
        let feature_err = part.model.results.iter().find_map(|r| r.error.clone()).expect("FailRound must error");
        run(&mut part, "file.save", json!({"path": &cached_path, "cache": true}));
        run(&mut part, "file.save_as", json!({"path": &uncached_path, "cache": false}));

        let cached_bytes = std::fs::read(&cached_path).unwrap();
        let uncached_bytes = std::fs::read(&uncached_path).unwrap();
        let validation = solidcraft_kernel::Validation::default();
        let iters = 10usize;

        // A: cold full evaluation (no saved model cache, no negative cache hit).
        let mut cold_err = String::new();
        let t_cold = std::time::Instant::now();
        for _ in 0..iters {
            clear_failed_design_reads();
            let err = design_bodies(&Source::File(uncached_path.clone()), &uncached_bytes, None, validation, false, false)
                .err()
                .expect("uncached design must fail")
                .to_string();
            cold_err = err;
        }
        let cold_ms = t_cold.elapsed().as_secs_f64() * 1000.0 / iters as f64;

        // B1: fast-fail directly from current saved model cache (negative cache cleared each iter).
        let mut fast_fail_err = String::new();
        let t_fast_fail = std::time::Instant::now();
        for _ in 0..iters {
            clear_failed_design_reads();
            let err = design_bodies(&Source::File(cached_path.clone()), &cached_bytes, None, validation, false, false)
                .err()
                .expect("cached design must fast-fail")
                .to_string();
            fast_fail_err = err;
        }
        let fast_fail_ms = t_fast_fail.elapsed().as_secs_f64() * 1000.0 / iters as f64;

        // B2: repeated negative-cache hit (warm `FAILED_DESIGN_READS`).
        let mut cached_hit_err = String::new();
        let t_cache_hit = std::time::Instant::now();
        for _ in 0..iters {
            let err = design_bodies(&Source::File(cached_path.clone()), &cached_bytes, None, validation, false, false)
                .err()
                .expect("negative-cache design must fail")
                .to_string();
            cached_hit_err = err;
        }
        let cache_hit_ms = t_cache_hit.elapsed().as_secs_f64() * 1000.0 / iters as f64;

        let expected_suffix = format!("the design has a feature that fails ({feature_err}); fix it before linking it");
        assert!(cold_err.ends_with(&expected_suffix), "{cold_err}");
        assert!(fast_fail_err.ends_with(&expected_suffix), "{fast_fail_err}");
        assert_eq!(cached_hit_err, fast_fail_err);

        println!(
            "bench_errored_linked_design_fast_fail_ab (iters={iters}): cold={cold_ms:.3} ms, fast_fail={fast_fail_ms:.3} ms ({:.1}x), cache_hit={cache_hit_ms:.4} ms ({:.0}x)",
            cold_ms / fast_fail_ms.max(1e-6),
            cold_ms / cache_hit_ms.max(1e-6),
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scratch_for_links_matches_scratch_component_links_output() {
        let dir = std::env::temp_dir().join(format!("solidcraft-scratch-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let kept_part = dir.join("kept.sc");
        let changed_part = dir.join("changed.sc");
        let missing_part = dir.join("missing.sc");
        save_box(&kept_part, 10.0);
        save_box(&changed_part, 15.0);
        save_box(&missing_part, 20.0);

        let assembly = dir.join("assembly.sc");
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Own"}));
        run(&mut s, "component.insert_design", json!({"path": &kept_part, "name": "Kept"}));
        run(&mut s, "component.insert_design", json!({"path": &changed_part, "name": "Changed", "translate": [30, 0, 0]}));
        let gone_comp = run(&mut s, "component.insert_design", json!({"path": &missing_part, "name": "Gone", "translate": [60, 0, 0]}))["component"]
            .as_u64()
            .unwrap();
        let net_comp = run(&mut s, "component.insert_design", json!({"path": &kept_part, "name": "Net", "translate": [90, 0, 0]}))["component"]
            .as_u64()
            .unwrap();
        run(&mut s, "file.save", json!({"path": &assembly}));

        save_box(&changed_part, 25.0);
        std::fs::remove_file(&missing_part).unwrap();
        let net_feature = s.doc.links[&net_comp].feature;
        s.doc_mut().links.insert(net_comp, DesignLink { path: r"\\server.example\share\part.sc".into(), feature: net_feature, ..Default::default() });
        assert!(s.doc.links.contains_key(&gone_comp));
        assert!(!s.model.results.is_empty(), "source session holds evaluated bodies");

        let mut full = s.scratch();
        full.path.clone_from(&s.path);
        let mut light = s.scratch_for_links();
        assert!(light.model.results.is_empty(), "scratch_for_links must not clone evaluated model");
        assert_eq!(light.path, s.path);
        assert_eq!(light.uid, s.uid);

        let full_reply = run(&mut full, "component.links", json!({}));
        let light_reply = run(&mut light, "component.links", json!({}));
        assert_eq!(light_reply, full_reply);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_links_coalesces_stat_calls_and_skips_hashing_left_out_links() {
        let dir = std::env::temp_dir().join(format!("solidcraft-list-links-stat-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let part_a = dir.join("part_a.sc");
        let part_b = dir.join("part_b.sc");
        let part_gone = dir.join("part_gone.sc");
        save_box(&part_a, 10.0);
        save_box(&part_b, 20.0);
        save_box(&part_gone, 30.0);

        // 1. Warm listing on 2 unique existing files (with 3 total links) performs 1 VFS stat per unique file.
        let mut normal = Session::default();
        run(&mut normal, "component.insert_design", json!({"path": &part_a, "name": "A1"}));
        run(&mut normal, "component.insert_design", json!({"path": &part_a, "name": "A2", "translate": [30, 0, 0]}));
        run(&mut normal, "component.insert_design", json!({"path": &part_b, "name": "B1", "translate": [60, 0, 0]}));
        let _digest_guard = FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_file_digests();
        let cold = run(&mut normal, "component.links", json!({}));
        let calls_before = solidcraft_io::vfs::file_calls();
        FILE_HASH_COMPUTED.with(|n| n.replace(0));
        let warm = run(&mut normal, "component.links", json!({}));
        assert_eq!(warm, cold);
        assert_eq!(FILE_HASH_COMPUTED.with(std::cell::Cell::get), 0);
        assert_eq!(solidcraft_io::vfs::file_calls() - calls_before, 2, "expected 1 stat per unique file");
        drop(_digest_guard);

        // 2. Left-out links (present and missing) skip reading/hashing even with a cold digest cache
        // while preserving bit-exact JSON fields. Place the assembly in a sibling folder so
        // `doc.open` with `linked_bodies: "folder"` keeps both links left out.
        let asm_dir = dir.join("asm");
        std::fs::create_dir_all(&asm_dir).unwrap();
        let assembly = asm_dir.join("left_out_asm.sc");
        let mut saved = Session::default();
        run(&mut saved, "component.insert_design", json!({"path": &part_a, "name": "LeftA"}));
        run(&mut saved, "component.insert_design", json!({"path": &part_gone, "name": "LeftGone", "translate": [40, 0, 0]}));
        run(&mut saved, "file.save", json!({"path": &assembly, "linked_bodies": false}));
        std::fs::remove_file(&part_gone).unwrap();

        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": &assembly, "linked_bodies": "folder"}));
        assert!(opened.doc.links.iter().all(|(&c, l)| left_out(&opened.doc, c, l)), "both links must be left out");
        let _digest_guard = FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_file_digests();
        let calls_before = solidcraft_io::vfs::file_calls();
        FILE_HASH_COMPUTED.with(|n| n.replace(0));
        let listed = run(&mut opened, "component.links", json!({}));
        assert_eq!(FILE_HASH_COMPUTED.with(std::cell::Cell::get), 0, "left-out links must not read or hash files: {listed}");
        assert_eq!(solidcraft_io::vfs::file_calls() - calls_before, 2, "one stat per unique left-out link");
        let rows = listed["links"].as_array().unwrap();
        assert_eq!(rows.len(), 2, "{listed}");
        assert_eq!(
            (rows[0]["name"].as_str(), &rows[0]["found"], &rows[0]["changed"], &rows[0]["state"]),
            (Some("LeftA"), &json!(true), &json!(true), &Value::Null)
        );
        let left_a_comp = rows[0]["component"].as_u64().unwrap();
        let left_a_change = opened.plugin_state.link_changes.get(&left_a_comp).expect("present left-out link must record unread link_change");
        assert!(!left_a_change.read);
        assert!(opened.last_link_stamps().get(&left_a_comp).copied().flatten().is_some(), "engine must capture stat stamp for found link");
        assert_eq!(
            (rows[1]["name"].as_str(), &rows[1]["found"], &rows[1]["changed"], &rows[1]["state"]),
            (Some("LeftGone"), &json!(false), &Value::Null, &json!("missing"))
        );
        drop(_digest_guard);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #27256: updating many structured linked sub-assemblies in one `component.update_links` call
    /// never refreshes mid-Phase 3, batches all `tree::sync_doc` mutations onto one shared
    /// `Document` with O(1) refreshes (`<= 2`, `1` for tree-only updates), skips the trailing
    /// joint solve when there are no joints or rigid groups, and matches sequential per-component
    /// updates bit-for-bit.
    #[test]
    fn update_links_batches_structured_subassemblies_with_constant_refreshes() {
        let dir = std::env::temp_dir().join(format!("solidcraft-batch-tree-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        const K: usize = 6;
        let paths: Vec<PathBuf> = (0..K).map(|i| dir.join(format!("sub_{i}.sc"))).collect();
        for (i, path) in paths.iter().enumerate() {
            let mut sub = Session::default();
            run(&mut sub, "component.create", json!({"name": "Base", "grounded": true}));
            run(&mut sub, "solid.box", json!({"length": 30, "width": 16, "height": 5, "body_name": "BaseBody"}));
            let arm = run(&mut sub, "component.create", json!({"name": "Arm", "grounded": false}));
            let arm_occ = arm["occurrence"].as_u64().unwrap();
            run(&mut sub, "solid.box", json!({"length": 20 + i * 2, "width": 4, "height": 4, "corner": [0, 6, 5], "body_name": "ArmBody"}));
            run(&mut sub, "occurrence.copy", json!({"occurrence": arm_occ, "translate": [0, 20, 0]}));
            if i == 0 {
                run(
                    &mut sub,
                    "joint.create",
                    json!({
                        "type": "revolute",
                        "name": "Hinge",
                        "limits": [[-90, 90]],
                        "a": {"occurrence": "Base", "point": [0, 8, 7], "z": [0, 0, 1]},
                        "b": {"occurrence": "Arm", "point": [0, 8, 7], "z": [0, 0, 1]},
                    }),
                );
            }
            run(&mut sub, "file.save", json!({"path": path}));
        }

        let build_host = |make_flexible: bool| -> (Session, Vec<u64>) {
            let mut s = Session::default();
            let mut comps = Vec::with_capacity(K);
            for (i, path) in paths.iter().enumerate() {
                let inserted = run(
                    &mut s,
                    "component.insert_design",
                    json!({
                        "path": path,
                        "name": format!("Sub{i}"),
                        "structure": true,
                        "translate": [i as f64 * 80.0, 0.0, 0.0],
                    }),
                );
                let comp = inserted["component"].as_u64().unwrap();
                if make_flexible && i == 0 {
                    run(&mut s, "component.link_mode", json!({"component": comp, "structure": true, "flexible": true}));
                }
                comps.push(comp);
            }
            (s, comps)
        };

        let assert_exact_parity = |batched: &mut Session, reference: &mut Session, label: &str| {
            assert_eq!(batched.doc.components, reference.doc.components, "{label}: components mismatch");
            assert_eq!(batched.doc.occurrences, reference.doc.occurrences, "{label}: occurrences mismatch");
            assert_eq!(batched.doc.assembly, reference.doc.assembly, "{label}: assembly mismatch");
            assert_eq!(batched.doc.body_components, reference.doc.body_components, "{label}: body_components mismatch");
            assert_eq!(batched.doc.body_offsets, reference.doc.body_offsets, "{label}: body_offsets mismatch");
            assert_eq!(batched.doc.links, reference.doc.links, "{label}: links mismatch");
            let bv = volume(batched);
            let rv = volume(reference);
            assert!((bv - rv).abs() < 1e-6, "{label}: volume mismatch {bv} vs {rv}");
        };

        let (mut batched, _) = build_host(true);
        let (mut reference, ref_comps) = build_host(true);
        assert_eq!(batched.doc.assembly.joints.len(), 1);

        // Round 1: tree-only changes (unchanged bodies: move 2nd placement, add 3rd placement on
        // even links, rename `Arm` on odd links). Must perform zero Phase 3/4 refreshes and ONE
        // single batched Phase 5 refresh across all K structured sub-assemblies.
        for (i, path) in paths.iter().enumerate() {
            let mut sub = Session::default();
            run(&mut sub, "doc.open", json!({"path": path}));
            let arm_comp = sub.doc.components.iter().find(|c| c.name == "Arm").unwrap().id;
            let arm_occs: Vec<u64> = sub.doc.occurrences.iter().filter(|o| o.component == arm_comp).map(|o| o.id).collect();
            assert_eq!(arm_occs.len(), 2);
            run(&mut sub, "occurrence.move", json!({"occurrence": arm_occs[1], "translate": [6, 0, 0]}));
            if i % 2 == 0 {
                run(&mut sub, "occurrence.copy", json!({"occurrence": arm_occs[0], "translate": [0, 40, 0]}));
            } else {
                run(&mut sub, "component.rename", json!({"component": "Arm", "name": "ArmMoved"}));
            }
            run(&mut sub, "file.save", json!({}));
        }

        UPDATE_LINKS_REFRESHES.with(|n| n.replace(0));
        let r1_batch = run(&mut batched, "component.update_links", json!({}));
        let r1_refreshes = UPDATE_LINKS_REFRESHES.with(std::cell::Cell::get);
        assert_eq!(r1_refreshes, 1, "tree-only update across {K} structured links should refresh once, got {r1_refreshes}");

        let mut r1_ref_updated = Vec::new();
        let mut r1_ref_warnings = Vec::new();
        for comp in &ref_comps {
            let r = run(&mut reference, "component.update_links", json!({"component": comp}));
            r1_ref_updated.extend(r["updated"].as_array().unwrap().iter().cloned());
            r1_ref_warnings.extend(r["warnings"].as_array().unwrap().iter().cloned());
        }
        assert_eq!(r1_batch["updated"], Value::Array(r1_ref_updated), "{r1_batch}");
        assert_eq!(r1_batch["unchanged"], json!([]), "{r1_batch}");
        assert_eq!(r1_batch["failed"], json!([]), "{r1_batch}");
        assert_eq!(r1_batch["warnings"], Value::Array(r1_ref_warnings), "{r1_batch}");
        assert_exact_parity(&mut batched, &mut reference, "round 1 tree-only");

        // Round 2: geometry + structure changes (every sub-assembly gains a new `Cap` component
        // with a solid body and shifts an occurrence). Must refresh at most twice total (Phase 4
        // body refresh + ONE merged Phase 5 tree refresh), never O(K).
        for (i, path) in paths.iter().enumerate() {
            let mut sub = Session::default();
            run(&mut sub, "doc.open", json!({"path": path}));
            run(&mut sub, "component.create", json!({"name": "Cap", "grounded": false}));
            run(&mut sub, "solid.box", json!({"length": 6, "width": 6, "height": 4 + i, "corner": [0, 0, 12], "body_name": "CapBody"}));
            run(&mut sub, "file.save", json!({}));
        }

        UPDATE_LINKS_REFRESHES.with(|n| n.replace(0));
        let r2_batch = run(&mut batched, "component.update_links", json!({}));
        let r2_refreshes = UPDATE_LINKS_REFRESHES.with(std::cell::Cell::get);
        assert!((1..=2).contains(&r2_refreshes), "geometry + tree update across {K} structured links must stay O(1) (<=2), got {r2_refreshes}");

        let mut r2_ref_updated = Vec::new();
        let mut r2_ref_warnings = Vec::new();
        for comp in &ref_comps {
            let r = run(&mut reference, "component.update_links", json!({"component": comp}));
            r2_ref_updated.extend(r["updated"].as_array().unwrap().iter().cloned());
            r2_ref_warnings.extend(r["warnings"].as_array().unwrap().iter().cloned());
        }
        assert_eq!(r2_batch["updated"], Value::Array(r2_ref_updated), "{r2_batch}");
        assert_eq!(r2_batch["unchanged"], json!([]), "{r2_batch}");
        assert_eq!(r2_batch["failed"], json!([]), "{r2_batch}");
        assert_eq!(r2_batch["warnings"], Value::Array(r2_ref_warnings), "{r2_batch}");
        assert_exact_parity(&mut batched, &mut reference, "round 2 geometry + tree");

        // Round 3: no-op re-run performs zero refreshes and zero evaluations.
        UPDATE_LINKS_REFRESHES.with(|n| n.replace(0));
        let evals_before = batched.evaluation_count();
        let r3 = run(&mut batched, "component.update_links", json!({}));
        assert_eq!(r3["updated"], json!([]), "{r3}");
        assert_eq!(r3["unchanged"].as_array().map(Vec::len), Some(K), "{r3}");
        assert_eq!(UPDATE_LINKS_REFRESHES.with(std::cell::Cell::get), 0);
        assert_eq!(batched.evaluation_count(), evals_before);

        // One undo reverses the whole batched round 2 update, and redo restores it cleanly.
        let doc_after_r2 = batched.doc.clone();
        run(&mut batched, "edit.undo", json!({}));
        assert_ne!(batched.doc.components, doc_after_r2.components);
        run(&mut batched, "edit.redo", json!({}));
        assert_eq!(batched.doc.components, doc_after_r2.components);
        assert_eq!(batched.doc.occurrences, doc_after_r2.occurrences);

        // Round 4: rigid-only assembly with zero joints exercises the guarded trailing joint solve.
        let (mut batched_rigid, _) = build_host(false);
        let (mut ref_rigid, ref_rigid_comps) = build_host(false);
        assert!(batched_rigid.doc.assembly.joints.is_empty());
        assert!(batched_rigid.doc.assembly.rigid_groups.is_empty());
        for path in &paths {
            let mut sub = Session::default();
            run(&mut sub, "doc.open", json!({"path": path}));
            let cap_occ = sub.doc.occurrences.iter().find(|o| o.name.starts_with("Cap:")).unwrap().id;
            run(&mut sub, "occurrence.copy", json!({"occurrence": cap_occ, "translate": [12, 0, 0]}));
            run(&mut sub, "file.save", json!({}));
        }
        UPDATE_LINKS_REFRESHES.with(|n| n.replace(0));
        let rigid_batch = run(&mut batched_rigid, "component.update_links", json!({}));
        assert_eq!(UPDATE_LINKS_REFRESHES.with(std::cell::Cell::get), 1);
        assert_eq!(rigid_batch["updated"].as_array().map(Vec::len), Some(K), "{rigid_batch}");
        assert_eq!(rigid_batch["warnings"], json!([]), "{rigid_batch}");
        for comp in &ref_rigid_comps {
            let r = run(&mut ref_rigid, "component.update_links", json!({"component": comp}));
            assert_eq!(r["warnings"], json!([]), "{r}");
        }
        assert_exact_parity(&mut batched_rigid, &mut ref_rigid, "round 4 rigid zero-joints");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #27256 A+B timing benchmark (`cargo test --release -- --ignored --nocapture`): compares
    /// sequential per-subassembly `tree::sync` (before) against batched `tree::sync_doc` + single
    /// `Session::refresh` (after) across K = 8 structured sub-assemblies, asserting bit-exact
    /// document and warning equality after every iteration.
    #[test]
    #[ignore]
    fn bench_update_links_batched_tree_sync_ab() {
        let dir = std::env::temp_dir().join(format!("solidcraft-bench-tree-sync-ab-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        const K: usize = 8;
        const ITERS: usize = 6;

        let mut paths = Vec::with_capacity(K);
        let mut trees_v1 = Vec::with_capacity(K);
        let mut trees_v2 = Vec::with_capacity(K);

        for i in 0..K {
            let path = dir.join(format!("sub_{i}.sc"));
            let is_flexible = i < 2;
            let mut sub = Session::default();
            run(&mut sub, "component.create", json!({"name": "Base", "grounded": true}));
            run(&mut sub, "solid.box", json!({"length": 30, "width": 16, "height": 5, "body_name": "BaseBody"}));
            let arm = run(&mut sub, "component.create", json!({"name": "Arm", "grounded": false}));
            let arm_occ = arm["occurrence"].as_u64().unwrap();
            run(&mut sub, "solid.box", json!({"length": 20 + i * 2, "width": 4, "height": 4, "corner": [0, 6, 5], "body_name": "ArmBody"}));
            let arm_copy = run(&mut sub, "occurrence.copy", json!({"occurrence": arm_occ, "translate": [0, 20, 0]}))["occurrence"].as_u64().unwrap();
            if is_flexible {
                run(
                    &mut sub,
                    "joint.create",
                    json!({
                        "type": "revolute",
                        "name": "Hinge",
                        "limits": [[-90, 90]],
                        "a": {"occurrence": "Base", "point": [0, 8, 7], "z": [0, 0, 1]},
                        "b": {"occurrence": "Arm", "point": [0, 8, 7], "z": [0, 0, 1]},
                    }),
                );
            }
            run(&mut sub, "file.save", json!({"path": &path}));
            let (_, src_v1) = session_bodies(&sub, &format!("sub_{i}"), true, is_flexible).unwrap();

            // Build v2 in memory with identical bodies and modified tree (moved copy, added 3rd
            // copy, renamed component) so every iteration exercises full tree sync + refresh.
            run(&mut sub, "occurrence.move", json!({"occurrence": arm_copy, "translate": [5, 0, 0]}));
            run(&mut sub, "occurrence.copy", json!({"occurrence": arm_occ, "translate": [0, 40, 0]}));
            run(&mut sub, "component.rename", json!({"component": "Arm", "name": "ArmV2"}));
            let (_, src_v2) = session_bodies(&sub, &format!("sub_{i}"), true, is_flexible).unwrap();

            paths.push(path);
            trees_v1.push(src_v1);
            trees_v2.push(src_v2);
        }

        let build_host = || -> (Session, Vec<(u64, u64, tree::Keep)>) {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [-40, 0, 0], "body_name": "HostFrame"}));
            let mut meta = Vec::with_capacity(K);
            for (i, path) in paths.iter().enumerate() {
                let inserted = run(
                    &mut s,
                    "component.insert_design",
                    json!({
                        "path": path,
                        "name": format!("Sub{i}"),
                        "structure": true,
                        "translate": [i as f64 * 80.0, 0.0, 0.0],
                    }),
                );
                let comp = inserted["component"].as_u64().unwrap();
                if i < 2 {
                    run(&mut s, "component.link_mode", json!({"component": comp, "structure": true, "flexible": true}));
                }
                let feature = s.doc.links[&comp].feature;
                let keep = tree::Keep::of(s.doc.links[&comp].tree.as_ref());
                meta.push((comp, feature, keep));
            }
            (s, meta)
        };

        let (mut s_before, meta_before) = build_host();
        let (mut s_after, meta_after) = build_host();
        assert_eq!(meta_before, meta_after);

        let run_sequential = |s: &mut Session, meta: &[(u64, u64, tree::Keep)], sources: &[tree::SourceTree]| -> Vec<String> {
            let mut warnings = Vec::new();
            for (&(comp, feature, keep), source) in meta.iter().zip(sources) {
                tree::sync(s, comp, feature, source, keep, None, &mut warnings).unwrap();
            }
            warnings
        };

        let run_batched = |s: &mut Session, meta: &[(u64, u64, tree::Keep)], sources: &[tree::SourceTree]| -> Vec<String> {
            let mut warnings = Vec::new();
            let state = s.model.state();
            let mut doc = (*s.doc).clone();
            let mut any_changed = false;
            let mut any_refresh = false;
            let mut gone_joints = std::collections::BTreeSet::new();
            for (&(comp, feature, keep), source) in meta.iter().zip(sources) {
                let out = tree::sync_doc(&mut doc, state.as_ref(), comp, feature, source, keep, None, &mut warnings).unwrap();
                if out.synced.changed {
                    any_changed = true;
                }
                if out.needs_refresh {
                    any_refresh = true;
                    gone_joints.extend(out.gone_joints);
                }
            }
            if any_changed {
                s.set_doc(doc);
                if !gone_joints.is_empty() {
                    s.visibility.hidden_joints.retain(|h| !gone_joints.contains(h));
                }
                if any_refresh {
                    s.refresh();
                }
            }
            warnings
        };

        // Warmup round-trip (v2 -> v1).
        for sources in [&trees_v2, &trees_v1] {
            let wb = run_sequential(&mut s_before, &meta_before, sources);
            let wa = run_batched(&mut s_after, &meta_after, sources);
            assert_eq!(wa, wb);
            assert_eq!(s_after.doc.components, s_before.doc.components);
            assert_eq!(s_after.doc.occurrences, s_before.doc.occurrences);
            assert_eq!(s_after.doc.assembly, s_before.doc.assembly);
            assert_eq!(s_after.doc.body_components, s_before.doc.body_components);
            assert_eq!(s_after.doc.body_offsets, s_before.doc.body_offsets);
            assert_eq!(s_after.doc.links, s_before.doc.links);
        }

        let mut before_total = std::time::Duration::ZERO;
        let mut after_total = std::time::Duration::ZERO;
        for iter in 0..ITERS {
            let sources = if iter % 2 == 0 { &trees_v2 } else { &trees_v1 };

            let t0 = std::time::Instant::now();
            let wb = run_sequential(&mut s_before, &meta_before, sources);
            before_total += t0.elapsed();

            let t1 = std::time::Instant::now();
            let wa = run_batched(&mut s_after, &meta_after, sources);
            after_total += t1.elapsed();

            assert_eq!(wa, wb, "iter {iter}: warnings mismatch");
            assert_eq!(s_after.doc.components, s_before.doc.components, "iter {iter}: components mismatch");
            assert_eq!(s_after.doc.occurrences, s_before.doc.occurrences, "iter {iter}: occurrences mismatch");
            assert_eq!(s_after.doc.assembly, s_before.doc.assembly, "iter {iter}: assembly mismatch");
            assert_eq!(s_after.doc.body_components, s_before.doc.body_components, "iter {iter}: body_components mismatch");
            assert_eq!(s_after.doc.body_offsets, s_before.doc.body_offsets, "iter {iter}: body_offsets mismatch");
            assert_eq!(s_after.doc.links, s_before.doc.links, "iter {iter}: links mismatch");
            assert_eq!(s_after.visibility.hidden_joints, s_before.visibility.hidden_joints, "iter {iter}: hidden_joints mismatch");
        }

        let before_ms = before_total.as_secs_f64() * 1000.0 / ITERS as f64;
        let after_ms = after_total.as_secs_f64() * 1000.0 / ITERS as f64;
        let speedup = before_ms / after_ms.max(1e-6);
        println!(
            "bench_update_links_batched_tree_sync_ab: K={K} iters={ITERS} before_ms={before_ms:.2} after_ms={after_ms:.2} speedup={speedup:.2}x"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lru_cache_eviction_and_over_256_entry_hits_for_digests_and_reads() {
        // The 320 entries below go into the process-global READS cache, which keeps them all: its
        // eviction is checked on a local cache of the same size, never on the shared one, so the
        // entries other tests running beside this one remembered stay (#29786, #37675).
        let _reads_guard = READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Verify exact O(1) LRU eviction and promotion on a small bounded cache.
        let mut small = LruCache::new(2);
        small.insert("a".to_string(), 1usize);
        small.insert("b".to_string(), 2usize);
        assert_eq!(small.peek(&"a".to_string()), Some(&1)); // peek must not promote "a"
        small.insert("c".to_string(), 3usize);
        assert_eq!(small.peek(&"a".to_string()), None, "peek did not promote oldest entry");
        assert_eq!(small.get(&"b".to_string()), Some(&2)); // get promotes "b" over "c"
        small.insert("d".to_string(), 4usize);
        assert_eq!(small.peek(&"c".to_string()), None, "LRU entry c evicted after promoting b");
        assert_eq!(small.peek(&"b".to_string()), Some(&2));
        assert_eq!(small.peek(&"d".to_string()), Some(&4));
        assert_eq!(small.len(), 2);

        // Verify capacity-1 edge case and in-place value update.
        let mut one = LruCache::new(1);
        one.insert(1usize, 10usize);
        one.insert(1usize, 20usize);
        assert_eq!(one.get(&1usize), Some(&20));
        one.insert(2usize, 30usize);
        assert_eq!(one.peek(&1usize), None);
        assert_eq!(one.get(&2usize), Some(&30));

        // Verify READS is bounded at 2048 entries with O(1) LRU eviction while DIGESTS keeps >= 2048 entries.
        const { assert!(READS_SIZE == 2048 && DIGESTS_SIZE >= 2048) };
        let dir = std::env::temp_dir().join(format!("solidcraft-lru-over-256-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let read_count = READS_SIZE + 64;
        let entry_count = 320usize;

        // Deterministic capacity-READS_SIZE O(1) LRU eviction and promotion check, on a cache of
        // its own: overfilling the shared READS would evict what other tests remembered.
        let mut bounded = LruCache::new(READS_SIZE);
        for i in 0..read_count {
            bounded.insert(i, i);
        }
        assert_eq!(bounded.len(), READS_SIZE);
        let oldest_kept = read_count - READS_SIZE;
        assert_eq!(bounded.peek(&0), None, "entries older than READS_SIZE must be evicted");
        assert_eq!(bounded.get(&oldest_kept), Some(&oldest_kept), "promote oldest surviving entry");
        bounded.insert(read_count, read_count);
        assert_eq!(bounded.peek(&oldest_kept), Some(&oldest_kept), "promoted entry must survive eviction");
        assert_eq!(bounded.peek(&(oldest_kept + 1)), None, "next LRU entry must be evicted");

        let step_kind = FeatureKind::Import {
            file: "part.step".into(),
            step: "ISO-10303-21;\nEND-ISO-10303-21;".into(),
            components: Vec::new(),
            skip: Vec::new(),
            records: None,
            body_index: None,
        };
        let step_digest = import_source_digest("ISO-10303-21;\nEND-ISO-10303-21;", None);
        let empty_faces = digest::<[Vec<String>]>(&[]);
        for i in 0..entry_count {
            let p = dir.join(format!("read_{i}.sc"));
            remember_read_parts(
                &p,
                None,
                None,
                StepImportMode::default(),
                i as u64 + 1,
                &step_kind,
                &[format!("Body{i}")],
                &[],
                &[],
                &[],
                &[],
                &solidcraft_doc::Metadata::default(),
                &[],
            );
        }
        // Entry 0 (oldest of 320 > 256) must still be remembered; newest entry must hit READS.
        let first_read = dir.join("read_0.sc");
        let last_read = dir.join(format!("read_{}.sc", entry_count - 1));
        assert!(read_was_remembered(&first_read, None, None, StepImportMode::default(), 1), "entry 0 must remain in READS beyond 256 entries");
        assert!(read_was_remembered(&last_read, None, None, StepImportMode::default(), entry_count as u64));
        assert!(
            unchanged_read(&last_read, None, None, StepImportMode::default(), entry_count as u64, step_digest, empty_faces, &[]).is_some(),
            "newest entry must hit READS"
        );

        // Exercise DIGESTS >256 entries + lazy whole-file SHA-256 + Phase 2A population.
        let sample = dir.join("sample.sc");
        save_box(&sample, 10.0);
        let sample_bytes = std::fs::read(&sample).unwrap();
        let lazy = FileDigests::of(&sample_bytes, false);
        assert!(lazy.current().starts_with(CONTENT_DIGEST_PREFIX));
        assert!(!lazy.has_whole(), "modern design digest must defer whole-file SHA-256");
        let legacy_digest = DesignLink::file_digest(&sample_bytes);
        assert!(lazy.matches_with_bytes(lazy.current(), &sample_bytes));
        assert!(lazy.matches_with_bytes(&legacy_digest, &sample_bytes));

        let _digest_guard = FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_file_digests();
        let generation = digests_cache().lock().unwrap().generation;
        let fake_stamp = (std::time::UNIX_EPOCH, 1234u64);
        for i in 0..entry_count {
            let p = absolute(&dir.join(format!("digest_{i}.sc")));
            store_cached_entry(
                p,
                false,
                generation,
                DigestEntry { stamp: fake_stamp, bytes_hash: i as u64, digests: lazy.clone(), link_paths: Some(Vec::new()) },
            );
        }
        {
            let mut cache = digests_cache().lock().unwrap();
            assert!(cache.entries.len() >= entry_count);
            let first_key = (absolute(&dir.join("digest_0.sc")), false);
            assert!(cache.entries.get(&first_key).is_some(), "entry 0 must remain cached in DIGESTS beyond 256 entries");
        }

        // Verify Phase 2A populates DIGESTS and a following `component.links` performs 0 uncached hashes,
        // while a legacy digest comparison upgrades the cached entry with `whole`.
        clear_file_digests();
        let mut host = Session::default();
        run(&mut host, "component.insert_design", json!({"path": &sample, "name": "Part"}));
        clear_file_digests();
        run(&mut host, "component.update_links", json!({}));
        FILE_HASH_COMPUTED.with(|n| n.replace(0));
        let listed = run(&mut host, "component.links", json!({}));
        assert_eq!(FILE_HASH_COMPUTED.with(std::cell::Cell::get), 0, "Phase 2A should warm DIGESTS for component.links: {listed}");
        assert_eq!(file_sha256_against(&sample, None, false, &legacy_digest).as_deref(), Some(legacy_digest.as_str()));
        drop(_digest_guard);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_link_inspection_is_not_cached_as_empty_and_retries_cycle_check() {
        let dir = std::env::temp_dir().join(format!("solidcraft-failed-inspect-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let _digest_guard = FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_file_digests();

        // 1. A corrupt `.sc` file whose inspection fails must NOT be cached as known-empty `link_paths`.
        let corrupt = dir.join("corrupt.sc");
        std::fs::write(&corrupt, b"{not a valid design").unwrap();
        let cycle_cache = CycleWalkCache::default();
        let _ = read_and_inspect_native_link(&corrupt, None, false, &cycle_cache).unwrap();
        {
            let cache = digests_cache().lock().unwrap();
            let entry = cache.entries.peek(&(absolute(&corrupt), false));
            assert!(entry.is_none_or(|e| e.link_paths.is_none()), "failed inspection must never cache link_paths");
        }

        // 2. When DIGESTS holds an entry with `link_paths: None` (e.g. from `file_digests` or a
        // prior failed inspection), `read_and_inspect_native_link` must re-parse link paths and
        // still catch a cycle back to `root.sc`.
        let root = dir.join("root.sc");
        let part = dir.join("part.sc");
        let mut root_doc = Document::new("Root");
        root_doc.links.insert(1, DesignLink { path: "part.sc".into(), ..Default::default() });
        std::fs::write(&root, solidcraft_io::write_design_container(&root_doc).unwrap()).unwrap();
        let mut part_doc = Document::new("Part");
        part_doc.links.insert(1, DesignLink { path: "root.sc".into(), ..Default::default() });
        std::fs::write(&part, solidcraft_io::write_design_container(&part_doc).unwrap()).unwrap();

        let root_str = root.to_string_lossy().into_owned();
        let part_abs = absolute(&part);
        let part_bytes = std::fs::read(&part).unwrap();
        let part_hash = digest(part_bytes.as_slice());

        assert!(file_digests(&part, Some(&root_str), false, false).is_some());
        {
            let cache = digests_cache().lock().unwrap();
            let entry = cache.entries.peek(&(part_abs.clone(), false)).unwrap();
            assert!(entry.link_paths.is_none());
        }
        let err = read_and_inspect_native_link(&part, Some(&root_str), false, &CycleWalkCache::default()).unwrap_err();
        assert!(err.1.is_some(), "expected LinkCycle after re-parsing uncached link_paths, got {err:?}");
        {
            let cache = digests_cache().lock().unwrap();
            let entry = cache.entries.peek(&(part_abs.clone(), false)).unwrap();
            assert_eq!(entry.link_paths.as_deref(), Some(&["root.sc".to_string()][..]));
        }

        // 3. Mismatched pre-read generation or stamp must prevent publishing to DIGESTS.
        let current_gen = digests_cache().lock().unwrap().generation;
        let current_stamp = solidcraft_io::vfs::design_path_stamp(&part_abs.to_string_lossy(), Some(&root_str));
        assert!(current_stamp.is_some());
        assert!(matches!(
            lookup_cached_for_bytes(&part_abs, Some(&root_str), false, part_hash, false, Some(current_gen.wrapping_sub(1)), current_stamp),
            Some(DigestBytesLookup::Miss { stamp: None, .. })
        ));
        assert!(matches!(
            lookup_cached_for_bytes(&part_abs, Some(&root_str), false, part_hash, false, Some(current_gen), Some((std::time::UNIX_EPOCH, 0))),
            Some(DigestBytesLookup::Miss { stamp: None, .. })
        ));

        drop(_digest_guard);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_whole_file_digest_uses_read_buffer_without_second_disk_read() {
        let dir = std::env::temp_dir().join(format!("solidcraft-legacy-digest-buffer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // The real path: the digest cache is keyed by it, and macOS's temporary folder is a link.
        let dir = dir.canonicalize().unwrap();

        let part = dir.join("part.sc");
        let asm = dir.join("asm.sc");
        save_box(&part, 10.0);
        let part_bytes = std::fs::read(&part).unwrap();
        let legacy_digest = DesignLink::file_digest(&part_bytes);
        assert!(!legacy_digest.starts_with(CONTENT_DIGEST_PREFIX));

        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": &part, "name": "Part0"}));
        run(&mut s, "component.insert_design", json!({"path": &part, "name": "Part1", "translate": [40, 0, 0]}));
        for link in s.doc_mut().links.values_mut() {
            link.file_sha256 = Some(legacy_digest.clone());
        }
        run(&mut s, "file.save", json!({"path": &asm, "linked_bodies": false}));

        let _digest_guard = FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        // 1. Opening a design with left-out bodies and legacy whole-file digests must compare
        // against the original read buffer without falling back to `file_sha256_against`.
        clear_file_digests();
        FILE_HASH_COMPUTED.with(|n| n.replace(0));
        let mut opened = Session::default();
        let reply = run(&mut opened, "doc.open", json!({"path": &asm}));
        assert_eq!(reply["errors"], 0, "{reply}");
        assert_eq!(FILE_HASH_COMPUTED.with(std::cell::Cell::get), 0, "left-out open must not re-read disk for legacy digests");
        let changed_warnings = reply["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|w| w.as_str().is_some_and(|text| text.contains("changed since this design was saved")))
            .count();
        assert_eq!(changed_warnings, 0, "matching legacy digest should not warn as changed: {reply}");

        // 2. `update_links` Phase 2A with a legacy whole-file digest must compute `whole` from the
        // buffer it already read (0 `FILE_HASH_COMPUTED`) and warm `DIGESTS` with `whole: Some`.
        clear_file_digests();
        FILE_HASH_COMPUTED.with(|n| n.replace(0));
        let updated = run(&mut opened, "component.update_links", json!({}));
        assert_eq!(updated["failed"], json!([]), "{updated}");
        assert_eq!(FILE_HASH_COMPUTED.with(std::cell::Cell::get), 0, "update_links must not re-read disk for legacy digests");
        assert_eq!(file_sha256_against(&part, None, false, &legacy_digest).as_deref(), Some(legacy_digest.as_str()));
        assert_eq!(FILE_HASH_COMPUTED.with(std::cell::Cell::get), 0, "Phase 2A should warm DIGESTS with whole-file SHA-256");

        drop(_digest_guard);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shared_cycle_walk_cache_parity_on_diamond_and_cyclic_graphs() {
        let dir = std::env::temp_dir().join(format!("solidcraft-cycle-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let write_links_doc = |path: &Path, links: &[&str]| {
            let mut doc = Document::new("Node");
            for (idx, link) in links.iter().enumerate() {
                doc.links.insert(idx as u64 + 1, DesignLink { path: (*link).to_string(), ..Default::default() });
            }
            std::fs::write(path, solidcraft_io::write_design_container(&doc).unwrap()).unwrap();
        };

        // 1. Acyclic diamond DAG: top -> sub_0..sub_7 -> mid -> (leaf_0, leaf_1, missing.sc).
        let top = dir.join("top.sc");
        let leaf0 = dir.join("leaf_0.sc");
        let leaf1 = dir.join("leaf_1.sc");
        let mid = dir.join("mid.sc");
        write_links_doc(&leaf0, &[]);
        write_links_doc(&leaf1, &[]);
        write_links_doc(&mid, &["leaf_0.sc", "leaf_1.sc", "missing.sc"]);
        let subs: Vec<PathBuf> = (0..8usize)
            .map(|i| {
                let p = dir.join(format!("sub_{i}.sc"));
                write_links_doc(&p, &["mid.sc"]);
                p
            })
            .collect();
        let sub_names: Vec<String> = (0..8usize).map(|i| format!("sub_{i}.sc")).collect();
        let sub_refs: Vec<&str> = sub_names.iter().map(String::as_str).collect();
        write_links_doc(&top, &sub_refs);
        let root = top.to_string_lossy().into_owned();

        let cache = CycleWalkCache::default();
        for sub in &subs {
            let paths = vec!["mid.sc".to_string()];
            let expected = check_component_cycles(Some(&root), sub, paths.clone()).unwrap();
            let actual = check_component_cycles_cached(Some(&root), sub, paths, &cache).unwrap();
            assert_eq!(actual, expected);
            assert!(actual);
        }
        // Only mid.sc, leaf_0.sc, leaf_1.sc, and missing.sc should be touched once across all 8 walks.
        assert!(cache.disk_reads() <= 4, "expected diamond descendants to be read once, got {} disk reads", cache.disk_reads());

        // 2. Cyclic diamond: mid.sc links back to top.sc -> every sub_k must report the exact same cycle.
        write_links_doc(&mid, &["leaf_0.sc", "top.sc"]);
        let cyclic_cache = CycleWalkCache::default();
        for sub in &subs {
            let paths = vec!["mid.sc".to_string()];
            let expected = check_component_cycles(Some(&root), sub, paths.clone()).unwrap_err();
            let actual = check_component_cycles_cached(Some(&root), sub, paths, &cyclic_cache).unwrap_err();
            assert_eq!(actual.to_string(), expected.to_string());
            match (&actual, &expected) {
                (EngineError::LinkCycle { paths: a }, EngineError::LinkCycle { paths: e }) => assert_eq!(a, e),
                _ => panic!("expected LinkCycle, got {actual:?} vs {expected:?}"),
            }
        }
        // `mid.sc` and `leaf_0.sc` read at most once from disk even across 8 cyclic walks.
        assert!(cyclic_cache.disk_reads() <= 2, "expected cyclic diamond reads <= 2, got {}", cyclic_cache.disk_reads());

        // 3. Internal cycle with escape to root: a -> (b, top), b -> a.
        // Walking sub_a -> a -> b must NOT poison `b` as safe before `a` discovers `top`, so a
        // sibling walk `sub_b -> b` must still catch the cycle `top -> sub_b -> b -> a -> top`.
        let node_a = dir.join("node_a.sc");
        let node_b = dir.join("node_b.sc");
        let sub_a = dir.join("sub_a.sc");
        let sub_b = dir.join("sub_b.sc");
        write_links_doc(&node_a, &["node_b.sc", "top.sc"]);
        write_links_doc(&node_b, &["node_a.sc"]);
        write_links_doc(&sub_a, &["node_a.sc"]);
        write_links_doc(&sub_b, &["node_b.sc"]);

        let escape_cache = CycleWalkCache::default();
        for (sub, first) in [(&sub_a, "node_a.sc"), (&sub_b, "node_b.sc")] {
            let paths = vec![first.to_string()];
            let expected = check_component_cycles(Some(&root), sub, paths.clone()).unwrap_err();
            let actual = check_component_cycles_cached(Some(&root), sub, paths, &escape_cache).unwrap_err();
            match (&actual, &expected) {
                (EngineError::LinkCycle { paths: a }, EngineError::LinkCycle { paths: e }) => assert_eq!(a, e),
                _ => panic!("expected LinkCycle for {sub:?}, got {actual:?} vs {expected:?}"),
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "manual A/B benchmark for #27254 single-pass ZIP inspection and shared cycle cache"]
    fn bench_update_links_single_pass_zip_ab() {
        let dir = std::env::temp_dir().join(format!("solidcraft-bench-27254-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Build a realistic diamond assembly: 16 top-level sub-assemblies sharing a 12-part
        // library sub-assembly, each `.sc` carrying an authoritative STEP payload blob.
        let step_payload: String = (0..1500usize).map(|i| format!("#{i}=CARTESIAN_POINT('',({i}.0,0.0,0.0));\n")).collect();
        let write_payload_doc = |path: &Path, name: &str, links: &[String]| {
            let mut doc = Document::new(name);
            doc.add_feature(
                FeatureKind::Import {
                    file: format!("{name}.step"),
                    step: step_payload.clone().into(),
                    components: Vec::new(),
                    skip: Vec::new(),
                    records: None,
                    body_index: None,
                },
                None,
            )
            .unwrap();
            for (idx, link) in links.iter().enumerate() {
                doc.links.insert(idx as u64 + 1, DesignLink { path: link.clone(), ..Default::default() });
            }
            std::fs::write(path, solidcraft_io::write_design_container(&doc).unwrap()).unwrap();
        };

        let mut leaf_names = Vec::new();
        for i in 0..12usize {
            let name = format!("lib_leaf_{i}.sc");
            write_payload_doc(&dir.join(&name), &format!("LibLeaf{i}"), &[]);
            leaf_names.push(name);
        }
        let lib_mid = dir.join("lib_mid.sc");
        write_payload_doc(&lib_mid, "LibMid", &leaf_names);

        let mut subs = Vec::new();
        let mut sub_names = Vec::new();
        for i in 0..16usize {
            let name = format!("sub_{i}.sc");
            let path = dir.join(&name);
            write_payload_doc(&path, &format!("Sub{i}"), &["lib_mid.sc".to_string()]);
            subs.push(path);
            sub_names.push(name);
        }
        let top = dir.join("top.sc");
        write_payload_doc(&top, "Top", &sub_names);
        let root = top.to_string_lossy().into_owned();

        // Baseline (BEFORE): per-file multi-pass ZIP inspection (read_design_link_paths_bytes +
        // uncached check_component_cycles + design_content_sha256 + eager DesignLink::file_digest).
        let run_before = || -> Vec<(String, u64)> {
            subs.iter()
                .map(|sub| {
                    let bytes = read_link(sub, Some(&root), false).unwrap();
                    let _ = check_link_candidate(sub, Some(&root), &bytes).unwrap();
                    let content = content_fingerprint(&bytes);
                    let whole = DesignLink::file_digest(&bytes);
                    let current = content.unwrap_or(whole);
                    (current, digest(bytes.as_slice()))
                })
                .collect()
        };

        // Optimized (AFTER): single-pass inspect_design_links_and_content_sha256 + lazy
        // FileDigests (no whole-file SHA-256) + shared CycleWalkCache (cold DIGESTS each round so
        // this directly isolates the single-pass ZIP + lazy whole + shared cycle-walk speedup).
        let run_after_cold = || -> Vec<(String, u64)> {
            let cycle_cache = CycleWalkCache::default();
            subs.iter()
                .map(|sub| {
                    let bytes = read_link(sub, Some(&root), false).unwrap();
                    let (paths_res, content_res) = solidcraft_io::inspect_design_links_and_content_sha256(&bytes);
                    if let Ok(paths) = paths_res {
                        let _ = check_component_cycles_cached(Some(&root), sub, paths, &cycle_cache).unwrap();
                    }
                    let content = content_res.ok().map(|d| format!("{CONTENT_DIGEST_PREFIX}{d}"));
                    let digests = FileDigests::from_content_and_bytes(content, &bytes, false);
                    (digests.current().to_string(), digest(bytes.as_slice()))
                })
                .collect()
        };

        // Parity check before timing.
        let expected = run_before();
        let actual = run_after_cold();
        assert_eq!(actual, expected, "single-pass + shared cycle cache must match multi-pass baseline bit-for-bit");

        let mut before_times = Vec::new();
        let mut after_times = Vec::new();
        let rounds = 9usize;
        for round in 0usize..rounds {
            if round.is_multiple_of(2usize) {
                let t0 = std::time::Instant::now();
                let b = std::hint::black_box(run_before());
                before_times.push(t0.elapsed().as_secs_f64() * 1000.0);
                let t1 = std::time::Instant::now();
                let a = std::hint::black_box(run_after_cold());
                after_times.push(t1.elapsed().as_secs_f64() * 1000.0);
                assert_eq!(a, b);
            } else {
                let t1 = std::time::Instant::now();
                let a = std::hint::black_box(run_after_cold());
                after_times.push(t1.elapsed().as_secs_f64() * 1000.0);
                let t0 = std::time::Instant::now();
                let b = std::hint::black_box(run_before());
                before_times.push(t0.elapsed().as_secs_f64() * 1000.0);
                assert_eq!(a, b);
            }
        }
        before_times.sort_by(f64::total_cmp);
        after_times.sort_by(f64::total_cmp);
        let before_ms = before_times[rounds / 2];
        let after_ms = after_times[rounds / 2];
        let speedup = before_ms / after_ms.max(1e-9);
        eprintln!("bench_update_links_single_pass_zip_ab: before_ms={before_ms:.3} after_ms={after_ms:.3} speedup={speedup:.2}x");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unchanged_read_tracks_mesh_digest_without_retaining_mesh_buffers() {
        // The hit assertions below read back the entry this test inserted into READS (#29786).
        let _reads_guard = READS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("solidcraft-link-mesh-digest-{}", std::process::id()));
        let file = dir.join("mesh_part.sc");
        let kind = FeatureKind::Import {
            file: "mesh_part.sc".into(),
            step: "".into(),
            components: Vec::new(),
            skip: Vec::new(),
            records: None,
            body_index: None,
        };
        let bytes_hash = digest(b"synthetic-mesh-part-v1");
        let step_hash = import_source_digest("", None);
        let faces_hash = digest::<[Vec<String>]>(&[]);
        let mode = StepImportMode::default();

        let (pos_weak, tri_weak, norm_weak) = {
            let positions: std::sync::Arc<[f64]> = std::sync::Arc::from([0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]);
            let triangles: std::sync::Arc<[u32]> = std::sync::Arc::from([0, 1, 2]);
            let corner_normals: std::sync::Arc<[f64]> = std::sync::Arc::from([0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
            let pos_weak = std::sync::Arc::downgrade(&positions);
            let tri_weak = std::sync::Arc::downgrade(&triangles);
            let norm_weak = std::sync::Arc::downgrade(&corner_normals);
            let mesh = MeshData {
                name: "ScanBody".into(),
                positions,
                triangles,
                corner_normals,
                fan_diagonals: Default::default(),
                color: Some([0.2, 0.4, 0.6]),
            };

            remember_read_parts(
                &file,
                None,
                None,
                mode,
                bytes_hash,
                &kind,
                &["ScanBody".into()],
                &[],
                &[],
                &[],
                &[],
                &Default::default(),
                std::slice::from_ref(&mesh),
            );

            // Identical mesh hits (including a separately allocated copy with -0.0 canonicalized to 0.0).
            assert!(unchanged_read(&file, None, None, mode, bytes_hash, step_hash, faces_hash, std::slice::from_ref(&mesh)).is_some());
            let equivalent = MeshData {
                name: "ScanBody".into(),
                positions: std::sync::Arc::from([-0.0, 0.0, -0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]),
                triangles: std::sync::Arc::from([0, 1, 2]),
                corner_normals: std::sync::Arc::from([0.0, -0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]),
                fan_diagonals: Default::default(),
                color: Some([0.2, 0.4, 0.6]),
            };
            assert!(unchanged_read(&file, None, None, mode, bytes_hash, step_hash, faces_hash, &[equivalent]).is_some());

            // Modifying name, color, positions, triangles, or corner normals must miss.
            let mut diff_name = mesh.clone();
            diff_name.name = "RenamedScan".into();
            assert!(unchanged_read(&file, None, None, mode, bytes_hash, step_hash, faces_hash, &[diff_name]).is_none());

            let mut diff_color = mesh.clone();
            diff_color.color = Some([0.2, 0.4, 0.7]);
            assert!(unchanged_read(&file, None, None, mode, bytes_hash, step_hash, faces_hash, &[diff_color]).is_none());

            let mut diff_pos = mesh.clone();
            diff_pos.positions = std::sync::Arc::from([0.0, 0.0, 0.0, 11.0, 0.0, 0.0, 0.0, 10.0, 0.0]);
            assert!(unchanged_read(&file, None, None, mode, bytes_hash, step_hash, faces_hash, &[diff_pos]).is_none());

            let mut diff_tri = mesh.clone();
            diff_tri.triangles = std::sync::Arc::from([0, 2, 1]);
            assert!(unchanged_read(&file, None, None, mode, bytes_hash, step_hash, faces_hash, &[diff_tri]).is_none());

            let mut diff_norm = mesh.clone();
            diff_norm.corner_normals = std::sync::Arc::from([0.0, 0.0, -1.0, 0.0, 0.0, -1.0, 0.0, 0.0, -1.0]);
            assert!(unchanged_read(&file, None, None, mode, bytes_hash, step_hash, faces_hash, &[diff_norm]).is_none());

            assert!(unchanged_read(&file, None, None, mode, bytes_hash, step_hash, faces_hash, &[]).is_none());
            (pos_weak, tri_weak, norm_weak)
        };

        // Once the caller drops its `MeshData`, `READS` must retain zero strong references to its buffers.
        assert_eq!(pos_weak.strong_count(), 0, "READS must not retain mesh positions");
        assert_eq!(tri_weak.strong_count(), 0, "READS must not retain mesh triangles");
        assert_eq!(norm_weak.strong_count(), 0, "READS must not retain mesh corner normals");
    }

    #[cfg(feature = "solidcore")]
    /// Linked `.sc` designs keep unresolved `needs_repair` import defects (and clean healthy
    /// sibling bodies defect-free) across `component.insert_design`, cold JSON / `.sc` reopen,
    /// and `component.update_links` (including upgrading a stale pre-fix link and clearing
    /// resolved defects after `body.repair`).
    #[test]
    fn linked_design_preserves_needs_repair_defects_on_insert_update_and_reload() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-needs-repair-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let step_file = dir.join("defective.step");
        let part_file = dir.join("part.sc");
        let asm_file = dir.join("assembly.sc");
        let step = include_str!("../../../../tests/step-regressions/block_edge_off_its_face.step")
            .replace("LENGTH_MEASURE(1.E-6)", "LENGTH_MEASURE(1.E-5)")
            .replace(
                "#200=CARTESIAN_POINT('',(0.00000000000000000E0,0.00000000000000000E0,0.00000000000000000E0));",
                "#200=CARTESIAN_POINT('',(4.00000000000000019E-4,0.00000000000000000E0,0.00000000000000000E0));",
            )
            .replace("2.00000000000000004E-3", "0.00000000000000000E0")
            .replace("#320=EDGE_CURVE('',#220,#228,#300,.T.);", "#320=EDGE_CURVE('',#220,#221,#300,.T.);")
            .replace("#403=ORIENTED_EDGE('',#332,.F.);", "")
            .replace(",#403,", ",")
            .replace("#403=ORIENTED_EDGE('',*,*,#332,.F.);", "")
            .replace("#441=ORIENTED_EDGE('',*,*,#332,.T.);", "")
            .replace(",#441,", ",");
        std::fs::write(&step_file, step).unwrap();

        let mut part = Session::default();
        let step_feat = run(&mut part, "file.insert_step", json!({"path": step_file}))["feature"].as_u64().unwrap();
        part.model.result(step_feat).and_then(|r| r.import_report.clone()).expect("import report").settled().expect("check ends");
        part.settle_import_checks();
        run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "body_name": "Healthy"}));
        run(&mut part, "file.save", json!({"path": &part_file}));

        let child_inspect = run(&mut part, "document.inspect", json!({"bodies": "names", "timeline": "summary"}));
        let child_defects = child_inspect["defects"].as_array().unwrap();
        assert!(
            child_defects.iter().any(|d| d["body"] == "Bloco" && d["kind"] == "needs_repair"),
            "precondition: child design must have needs_repair on Bloco: {child_defects:?}"
        );
        assert!(!child_defects.iter().any(|d| d["body"] == "Healthy"), "{child_defects:?}");

        // 1. `component.insert_design` forwards `needs_repair` and feature warning, leaving Healthy clean.
        let mut asm = Session::default();
        let inserted = run(&mut asm, "component.insert_design", json!({"path": &part_file}));
        let feat_id = inserted["feature"].as_u64().unwrap();
        let insert_warnings = inserted["warnings"].as_array().unwrap();
        assert!(insert_warnings.iter().any(|w| w.as_str().is_some_and(|s| s.contains("needs repair"))), "{inserted}");

        let check_parent = |sess: &mut Session, label: &str| {
            let insp = run(sess, "document.inspect", json!({"bodies": "names", "timeline": "summary"}));
            let defects = insp["defects"].as_array().unwrap();
            assert!(
                defects.iter().any(|d| d["body"] == "Bloco" && d["kind"] == "needs_repair"),
                "{label}: expected needs_repair on Bloco, got {defects:?}"
            );
            assert!(!defects.iter().any(|d| d["body"] == "Healthy"), "{label}: Healthy must have no defects: {defects:?}");
            let row = insp["timeline"].as_array().unwrap().iter().find(|r| r["id"] == feat_id).unwrap();
            assert!(row["warning"].as_str().is_some_and(|w| w.contains("needs repair")), "{label}: expected BaseFeature warning: {row}");
        };
        check_parent(&mut asm, "after insert_design");

        // 2. `.sc` reopen AND cacheless JSON reopen both preserve the defect without SMLib.
        run(&mut asm, "file.save", json!({"path": &asm_file}));
        let mut reopened = Session::default();
        run(&mut reopened, "doc.open", json!({"path": &asm_file}));
        check_parent(&mut reopened, "after doc.open");

        let mut cold = Session::new(solidcraft_doc::Document::from_json(&asm.doc.to_json()).unwrap());
        assert!(cold.model.state().bodies.iter().all(|b| !b.body.holds_kernel_form()), "cold native records restore without SMLib");
        check_parent(&mut cold, "after cold JSON reload");

        // 3. `component.update_links` restores defects even when upgrading a stale pre-fix link
        //    whose stored `ImportRecords` had empty `warnings`.
        let mut stale_doc = (*asm.doc).clone();
        if let Some(FeatureKind::Import { records: Some(r), .. }) = stale_doc.feature_mut(feat_id).map(|f| &mut f.kind) {
            let mut stripped = (**r).clone();
            stripped.warnings.clear();
            stripped.invalidate_digest();
            *r = solidcraft_kernel::SharedRecords::new(stripped);
        }
        let mut stale = Session::new(stale_doc);
        stale.path = Some(asm_file.to_string_lossy().into_owned());
        let stale_insp = run(&mut stale, "document.inspect", json!({"bodies": "names", "timeline": false}));
        assert!(stale_insp.get("defects").is_none(), "simulated pre-fix parent has no defects before update_links: {stale_insp}");

        let updated = run(&mut stale, "component.update_links", json!({}));
        assert_eq!(updated["updated"], json!(["part"]), "{updated}");
        check_parent(&mut stale, "after update_links on stale parent");

        // 4. Repairing the child clears the defect in the parent on `component.update_links`.
        run(&mut part, "body.repair", json!({"body": "Bloco"}));
        run(&mut part, "file.save", json!({}));
        let repaired_update = run(&mut stale, "component.update_links", json!({}));
        assert_eq!(repaired_update["updated"], json!(["part"]), "{repaired_update}");
        let cleared = run(&mut stale, "document.inspect", json!({"bodies": "names", "timeline": "summary"}));
        assert!(cleared.get("defects").is_none(), "repaired child should clear parent defects: {cleared}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Linked `.sc` designs preserve unresolved `open_body` / `imported_as_surfaces` defects on
    /// imported open shells across `component.insert_design`, `component.update_links`, and reload,
    /// while keeping healthy native surface bodies (`surface.extrude`) free of spurious `open_body`
    /// defects.
    #[test]
    fn linked_design_preserves_open_body_and_does_not_flag_healthy_surfaces() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-open-body-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let step_file = dir.join("open.step");
        let part_file = dir.join("part.sc");

        // Build a STEP file whose shell is missing a face (`imported_as_surfaces` / `open_body`).
        {
            let mut seed = Session::default();
            run(&mut seed, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Torn"}));
            run(&mut seed, "file.export", json!({"path": &step_file}));
        }
        let text = std::fs::read_to_string(&step_file).unwrap();
        let solid_line = text.lines().find(|l| l.contains("MANIFOLD_SOLID_BREP") && l.contains("'Torn'")).unwrap().to_string();
        let shell_id = solid_line.rsplit_once('#').unwrap().1.trim_end_matches([')', ';']).to_string();
        let shell_line = text.lines().find(|l| l.starts_with(&format!("#{shell_id}="))).unwrap();
        let (head, faces) = shell_line.rsplit_once(",#").unwrap();
        let torn_shell = format!("{head}{}", &faces[faces.find(')').unwrap()..]);
        std::fs::write(&step_file, text.replacen(shell_line, &torn_shell, 1)).unwrap();

        let mut part = Session::default();
        let step_feat = run(&mut part, "file.insert_step", json!({"path": &step_file}))["feature"].as_u64().unwrap();
        part.model.result(step_feat).and_then(|r| r.import_report.clone()).expect("import report").settled().expect("check ends");
        part.settle_import_checks();
        // Add a healthy native surface body (`SurfaceExtrude`), which must NOT produce `open_body`.
        let sk = run(&mut part, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut part, "sketch.line", json!({"points": [[30, 0], [40, 0]], "ids": ["l1"]}));
        run(&mut part, "sketch.finish", json!({}));
        run(&mut part, "surface.extrude", json!({"sketch": sk, "curves": ["l1"], "distance": 10, "body_name": "HealthySheet"}));
        run(&mut part, "file.save", json!({"path": &part_file}));

        let child_insp = run(&mut part, "document.inspect", json!({"bodies": "names", "timeline": false}));
        let child_defects = child_insp["defects"].as_array().unwrap();
        let expected_kinds: Vec<&str> = child_defects.iter().filter(|d| d["body"] == "Torn").filter_map(|d| d["kind"].as_str()).collect();
        assert!(
            expected_kinds.iter().any(|k| *k == "imported_as_surfaces" || *k == "open_body"),
            "precondition: child Torn must have open/surface defect: {child_defects:?}"
        );
        assert!(!child_defects.iter().any(|d| d["body"] == "HealthySheet"), "{child_defects:?}");

        let mut asm = Session::default();
        run(&mut asm, "component.insert_design", json!({"path": &part_file}));
        let check = |sess: &mut Session, label: &str| {
            let insp = run(sess, "document.inspect", json!({"bodies": "names", "timeline": false}));
            let defects = insp["defects"].as_array().unwrap();
            let got_kinds: Vec<&str> = defects.iter().filter(|d| d["body"] == "Torn").filter_map(|d| d["kind"].as_str()).collect();
            assert_eq!(got_kinds, expected_kinds, "{label}: {defects:?}");
            assert!(!defects.iter().any(|d| d["body"] == "HealthySheet"), "{label}: HealthySheet must stay defect-free: {defects:?}");
        };
        check(&mut asm, "after insert_design");

        let mut cold = Session::new(solidcraft_doc::Document::from_json(&asm.doc.to_json()).unwrap());
        check(&mut cold, "after cold reload");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "solidcore")]
    /// Partially repaired bodies in a linked `.sc` design keep their `needs_repair` defect and
    /// `BaseFeature` warning across `component.insert_design`, `.sc` save/reopen (both with and
    /// without cached linked bodies), cold JSON reload, and `component.update_links`, while
    /// cleanly repaired sibling bodies and healthy native solids remain defect-free.
    #[test]
    fn linked_design_preserves_partial_repair_needs_repair_across_insert_update_and_reload() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-partial-repair-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let partial_step_file = dir.join("two_gaps.step");
        let clean_step_file = dir.join("one_gap.step");
        let part_file = dir.join("part.sc");
        let asm_file = dir.join("assembly.sc");
        let asm_left_out_file = dir.join("assembly_left_out.sc");

        // Two-gap defective solid: 4e-4 mm vertex gap + 8e-3 mm corner gap.
        let two_gaps_step = include_str!("../../../../tests/step-regressions/block_edge_off_its_face.step")
            .replace("LENGTH_MEASURE(1.E-6)", "LENGTH_MEASURE(1.E-5)")
            .replace(
                "#200=CARTESIAN_POINT('',(0.00000000000000000E0,0.00000000000000000E0,0.00000000000000000E0));",
                "#200=CARTESIAN_POINT('',(4.00000000000000019E-4,0.00000000000000000E0,0.00000000000000000E0));",
            )
            .replace(
                "#206=CARTESIAN_POINT('',(2.00000000000000000E1,3.00000000000000000E1,1.00000000000000000E1));",
                "#206=CARTESIAN_POINT('',(2.00000000000000000E1,3.00000000000000000E1,1.00080000000000000E1));",
            )
            .replace("2.00000000000000004E-3", "0.00000000000000000E0")
            .replace("#320=EDGE_CURVE('',#220,#228,#300,.T.);", "#320=EDGE_CURVE('',#220,#221,#300,.T.);")
            .replace("#403=ORIENTED_EDGE('',#332,.F.);", "")
            .replace(",#403,", ",")
            .replace("#403=ORIENTED_EDGE('',*,*,#332,.F.);", "")
            .replace("#441=ORIENTED_EDGE('',*,*,#332,.T.);", "")
            .replace(",#441,", ",");
        std::fs::write(&partial_step_file, two_gaps_step).unwrap();

        // One-gap defective solid: only the 4e-4 mm vertex gap (repairs cleanly at 0.002 mm).
        let one_gap_step = include_str!("../../../../tests/step-regressions/block_edge_off_its_face.step")
            .replace("'Bloco'", "'CleanPart'")
            .replace("LENGTH_MEASURE(1.E-6)", "LENGTH_MEASURE(1.E-5)")
            .replace(
                "#200=CARTESIAN_POINT('',(0.00000000000000000E0,0.00000000000000000E0,0.00000000000000000E0));",
                "#200=CARTESIAN_POINT('',(4.00000000000000019E-4,0.00000000000000000E0,0.00000000000000000E0));",
            )
            .replace("2.00000000000000004E-3", "0.00000000000000000E0")
            .replace("#320=EDGE_CURVE('',#220,#228,#300,.T.);", "#320=EDGE_CURVE('',#220,#221,#300,.T.);")
            .replace("#403=ORIENTED_EDGE('',#332,.F.);", "")
            .replace(",#403,", ",")
            .replace("#403=ORIENTED_EDGE('',*,*,#332,.F.);", "")
            .replace("#441=ORIENTED_EDGE('',*,*,#332,.T.);", "")
            .replace(",#441,", ",");
        std::fs::write(&clean_step_file, one_gap_step).unwrap();

        let mut part = Session::default();
        let f1 = run(&mut part, "file.insert_step", json!({"path": &partial_step_file}))["feature"].as_u64().unwrap();
        let f2 = run(&mut part, "file.insert_step", json!({"path": &clean_step_file}))["feature"].as_u64().unwrap();
        for fid in [f1, f2] {
            part.model.result(fid).and_then(|r| r.import_report.clone()).expect("import report").settled().expect("check ends");
        }
        part.settle_import_checks();

        // Partially repair `Bloco` (leaving the 8e-3 mm gap failing) and cleanly repair `CleanPart` to 0 failures.
        let partial = run(&mut part, "body.repair", json!({"body": "Bloco", "gap": "0.002 mm"}));
        assert!(
            partial["repair"]["gap_repaired"].as_str().is_some_and(|m| !m.contains("fails 0 tests")),
            "expected partial repair to leave check failures: {partial}"
        );
        let clean = run(&mut part, "body.repair", json!({"body": "CleanPart", "gap": "0.002 mm"}));
        assert!(
            clean["repair"]["gap_repaired"].as_str().is_some_and(|m| m.contains("fails 0 tests")),
            "expected clean repair to resolve all check failures: {clean}"
        );
        run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "body_name": "Healthy"}));
        run(&mut part, "file.save", json!({"path": &part_file}));

        // 1. `component.insert_design` preserves `needs_repair` on `Bloco` and keeps `CleanPart` + `Healthy` defect-free.
        let mut asm = Session::default();
        let inserted = run(&mut asm, "component.insert_design", json!({"path": &part_file}));
        let feat_id = inserted["feature"].as_u64().unwrap();
        let insert_warnings = inserted["warnings"].as_array().unwrap();
        assert!(insert_warnings.iter().any(|w| w.as_str().is_some_and(|s| s.contains("Bloco") && s.contains("needs repair"))), "{inserted}");
        assert!(!insert_warnings.iter().any(|w| w.as_str().is_some_and(|s| s.contains("CleanPart") || s.contains("Healthy"))), "{inserted}");

        let check_parent = |sess: &mut Session, label: &str| {
            let insp = run(sess, "document.inspect", json!({"bodies": "names", "timeline": "summary"}));
            let defects = insp["defects"].as_array().unwrap();
            assert!(
                defects
                    .iter()
                    .any(|d| d["body"] == "Bloco" && d["kind"] == "needs_repair" && d["detail"].as_str().is_some_and(|t| t.contains("failed test"))),
                "{label}: expected needs_repair with failed test on Bloco, got {defects:?}"
            );
            assert!(
                !defects.iter().any(|d| d["body"] == "CleanPart" || d["body"] == "Healthy"),
                "{label}: CleanPart and Healthy must stay defect-free: {defects:?}"
            );
            let row = insp["timeline"].as_array().unwrap().iter().find(|r| r["id"] == feat_id).unwrap();
            assert!(row["warning"].as_str().is_some_and(|w| w.contains("needs repair")), "{label}: expected BaseFeature warning: {row}");
        };
        check_parent(&mut asm, "after insert_design");

        // 2. `.sc` save/reopen (both with and without linked bodies) and cold JSON reload preserve `needs_repair` without SMLib.
        run(&mut asm, "file.save", json!({"path": &asm_file}));
        let mut reopened = Session::default();
        run(&mut reopened, "doc.open", json!({"path": &asm_file}));
        check_parent(&mut reopened, "after doc.open");

        run(&mut asm, "file.save", json!({"path": &asm_left_out_file, "linked_bodies": false}));
        let mut reopened_left_out = Session::default();
        run(&mut reopened_left_out, "doc.open", json!({"path": &asm_left_out_file}));
        check_parent(&mut reopened_left_out, "after doc.open linked_bodies=false");

        // Clear the process-wide `RECENT` cache so `cold` decodes straight from its
        // JSON records rather than reusing `reopened_left_out`'s bodies, which
        // `doc.open`'s background `warm_model_measures` thread may populate with SMLib.
        solidcraft_kernel::forget_recent_step_imports();
        let mut cold = Session::new(solidcraft_doc::Document::from_json(&asm.doc.to_json()).unwrap());
        assert!(cold.model.state().bodies.iter().all(|b| !b.body.holds_kernel_form()), "cold native records restore without SMLib");
        check_parent(&mut cold, "after cold JSON reload");

        // 3. `component.update_links` restores `needs_repair` even when upgrading a stale pre-fix link.
        let mut stale_doc = (*asm.doc).clone();
        if let Some(FeatureKind::Import { records: Some(r), .. }) = stale_doc.feature_mut(feat_id).map(|f| &mut f.kind) {
            let mut stripped = (**r).clone();
            stripped.warnings.clear();
            stripped.invalidate_digest();
            *r = solidcraft_kernel::SharedRecords::new(stripped);
        }
        let mut stale = Session::new(stale_doc);
        stale.path = Some(asm_file.to_string_lossy().into_owned());
        let stale_insp = run(&mut stale, "document.inspect", json!({"bodies": "names", "timeline": false}));
        assert!(stale_insp.get("defects").is_none(), "simulated pre-fix parent has no defects before update_links: {stale_insp}");

        let updated = run(&mut stale, "component.update_links", json!({}));
        assert_eq!(updated["updated"], json!(["part"]), "{updated}");
        check_parent(&mut stale, "after update_links on stale parent");

        // 4. Finishing the repair on `Bloco` to 0 failures clears `needs_repair` and BaseFeature warning on `component.update_links`.
        let full = run(&mut part, "body.repair", json!({"body": "Bloco", "gap": "0.2 mm"}));
        assert!(full["repair"]["gap_repaired"].as_str().is_some_and(|m| m.contains("fails 0 tests")), "{full}");
        run(&mut part, "file.save", json!({}));
        let repaired_update = run(&mut stale, "component.update_links", json!({}));
        assert_eq!(repaired_update["updated"], json!(["part"]), "{repaired_update}");
        let cleared = run(&mut stale, "document.inspect", json!({"bodies": "names", "timeline": "summary"}));
        assert!(cleared.get("defects").is_none(), "repaired child should clear parent defects: {cleared}");
        let cleared_row = cleared["timeline"].as_array().unwrap().iter().find(|r| r["id"] == feat_id).unwrap();
        assert!(cleared_row["warning"].is_null(), "repaired child should clear BaseFeature warning: {cleared_row}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Linked `.sc` designs preserve unresolved `needs_repair` and `open_body` /
    /// `imported_as_surfaces` defects on unrepaired STEP bodies across `component.insert_design`
    /// and cold reload, while keeping healthy native surface bodies (`surface.extrude`) defect-free.
    #[test]
    fn linked_design_preserves_unrepaired_step_defects_without_flagging_healthy_surfaces() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-unrepaired-defects-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bad_step_file = dir.join("defective.step");
        let open_step_file = dir.join("open.step");
        let part_file = dir.join("part.sc");

        let bad_step = include_str!("../../../../tests/step-regressions/block_edge_off_its_face.step")
            .replace("LENGTH_MEASURE(1.E-6)", "LENGTH_MEASURE(1.E-5)")
            .replace(
                "#200=CARTESIAN_POINT('',(0.00000000000000000E0,0.00000000000000000E0,0.00000000000000000E0));",
                "#200=CARTESIAN_POINT('',(4.00000000000000019E-4,0.00000000000000000E0,0.00000000000000000E0));",
            )
            .replace("2.00000000000000004E-3", "0.00000000000000000E0")
            .replace("#320=EDGE_CURVE('',#220,#228,#300,.T.);", "#320=EDGE_CURVE('',#220,#221,#300,.T.);")
            .replace("#403=ORIENTED_EDGE('',#332,.F.);", "")
            .replace(",#403,", ",")
            .replace("#403=ORIENTED_EDGE('',*,*,#332,.F.);", "")
            .replace("#441=ORIENTED_EDGE('',*,*,#332,.T.);", "")
            .replace(",#441,", ",");
        std::fs::write(&bad_step_file, bad_step).unwrap();

        {
            let mut seed = Session::default();
            run(&mut seed, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [25, 0, 0], "body_name": "Torn"}));
            run(&mut seed, "file.export", json!({"path": &open_step_file}));
        }
        let open_text = std::fs::read_to_string(&open_step_file).unwrap();
        let solid_line = open_text.lines().find(|l| l.contains("MANIFOLD_SOLID_BREP") && l.contains("'Torn'")).unwrap().to_string();
        let shell_id = solid_line.rsplit_once('#').unwrap().1.trim_end_matches([')', ';']).to_string();
        let shell_line = open_text.lines().find(|l| l.starts_with(&format!("#{shell_id}="))).unwrap();
        let (head, faces) = shell_line.rsplit_once(",#").unwrap();
        let torn_shell = format!("{head}{}", &faces[faces.find(')').unwrap()..]);
        std::fs::write(&open_step_file, open_text.replacen(shell_line, &torn_shell, 1)).unwrap();

        let mut part = Session::default();
        let f_bad = run(&mut part, "file.insert_step", json!({"path": &bad_step_file}))["feature"].as_u64().unwrap();
        let f_open = run(&mut part, "file.insert_step", json!({"path": &open_step_file}))["feature"].as_u64().unwrap();
        for fid in [f_bad, f_open] {
            part.model.result(fid).and_then(|r| r.import_report.clone()).expect("import report").settled().expect("check ends");
        }
        part.settle_import_checks();

        let sk = run(&mut part, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut part, "sketch.line", json!({"points": [[50, 0], [60, 0]], "ids": ["l1"]}));
        run(&mut part, "sketch.finish", json!({}));
        run(&mut part, "surface.extrude", json!({"sketch": sk, "curves": ["l1"], "distance": 10, "body_name": "HealthySheet"}));
        run(&mut part, "file.save", json!({"path": &part_file}));

        let child_insp = run(&mut part, "document.inspect", json!({"bodies": "names", "timeline": false}));
        let child_defects = child_insp["defects"].as_array().unwrap();
        let expected_torn: Vec<&str> = child_defects.iter().filter(|d| d["body"] == "Torn").filter_map(|d| d["kind"].as_str()).collect();
        assert!(expected_torn.iter().any(|k| *k == "imported_as_surfaces" || *k == "open_body"), "{child_defects:?}");

        let mut asm = Session::default();
        run(&mut asm, "component.insert_design", json!({"path": &part_file}));
        let check = |sess: &mut Session, label: &str| {
            let insp = run(sess, "document.inspect", json!({"bodies": "names", "timeline": false}));
            let defects = insp["defects"].as_array().unwrap();
            assert!(defects.iter().any(|d| d["body"] == "Bloco" && d["kind"] == "needs_repair"), "{label}: {defects:?}");
            let got_torn: Vec<&str> = defects.iter().filter(|d| d["body"] == "Torn").filter_map(|d| d["kind"].as_str()).collect();
            assert_eq!(got_torn, expected_torn, "{label}: {defects:?}");
            assert!(!defects.iter().any(|d| d["body"] == "HealthySheet"), "{label}: {defects:?}");
        };
        check(&mut asm, "after insert_design");

        let mut cold = Session::new(solidcraft_doc::Document::from_json(&asm.doc.to_json()).unwrap());
        check(&mut cold, "after cold reload");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #29450: a linked design's body in a component placed in it keeps the name the design
    /// shows it under, as its other placements do. Only a placeholder body of the design's own
    /// root still takes the design's name.
    #[test]
    fn a_link_keeps_the_names_of_the_bodies_of_placed_components() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-placed-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let names = |s: &mut Session| -> Vec<String> {
            let measured = run(s, "inspect.measure", json!({"names_only": true}));
            measured["bodies"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap().to_string()).collect()
        };
        let (sub, part) = (dir.join("sub.sc"), dir.join("part.sc"));
        let mut source = Session::default();
        run(&mut source, "solid.box", json!({"length": 40, "width": 4, "height": 4, "body_name": "Tube"}));
        run(&mut source, "component.create", json!({"name": "Pin"}));
        run(&mut source, "solid.box", json!({"length": 2, "width": 2, "height": 6, "corner": [0, 0, 4], "body_name": "Body1"}));
        run(&mut source, "component.activate", json!({"component": "root"}));
        run(&mut source, "solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10}));
        let shown = names(&mut source);
        assert_eq!(shown[..2], ["Tube", "Body1"]);
        run(&mut source, "file.save", json!({"path": &sub}));
        let mut single = Session::default();
        run(&mut single, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Body1"}));
        run(&mut single, "file.save", json!({"path": &part}));

        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": &sub}));
        assert_eq!(names(&mut s), shown, "the pin's first placement is not named after the design");
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": &part}));
        assert_eq!(names(&mut s), ["part"], "a part's own placeholder body still takes the part's name");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #29450: a link saved before the fix holds the first body of a component placed in the
    /// linked design under the design's name (`sub`). Opened without its bodies, or updated after
    /// the design changed, that body keeps its name and its own material: it is not taken for a
    /// removed body. The link then holds today's source names.
    #[test]
    fn a_link_saved_with_the_old_name_of_a_placed_components_body_keeps_it_and_its_material() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-placed-old-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let names = |s: &mut Session| -> Vec<String> {
            let measured = run(s, "inspect.measure", json!({"names_only": true}));
            measured["bodies"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap().to_string()).collect()
        };
        let sub = dir.join("sub.sc");
        let save_sub = |tube: f64| {
            let mut source = Session::default();
            run(&mut source, "solid.box", json!({"length": tube, "width": 4, "height": 4, "body_name": "Tube"}));
            run(&mut source, "component.create", json!({"name": "Pin"}));
            run(&mut source, "solid.box", json!({"length": 2, "width": 2, "height": 6, "corner": [0, 0, 4], "body_name": "Body1"}));
            run(&mut source, "component.activate", json!({"component": "root"}));
            run(&mut source, "solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10}));
            run(&mut source, "file.save", json!({"path": &sub}));
        };
        let old_name = |names: &mut [String]| names.iter_mut().filter(|n| n.as_str() == "Body1").for_each(|n| *n = "sub".into());
        for structure in [false, true] {
            save_sub(40.0);
            let mut s = Session::default();
            let comp =
                run(&mut s, "component.insert_design", json!({"path": &sub, "name": "SUB", "structure": structure}))["component"].as_u64().unwrap();
            // What the link held before the fix (with `structure`, the body's component is kept
            // under its name too), then a material of its own on that body.
            let feature = s.doc.links[&comp].feature;
            old_name(&mut s.doc_mut().feature_mut(feature).unwrap().body_names);
            old_name(&mut s.doc_mut().links.get_mut(&comp).unwrap().source_names);
            if let Some(pin) = s.doc_mut().body_components.remove("Body1") {
                s.doc_mut().body_components.insert("sub".into(), pin);
            }
            s.refresh();
            run(&mut s, "material.assign", json!({"bodies": ["sub"], "material": "Copper"}));
            let saved = names(&mut s);
            let copies = if structure { ["sub (SUB:1/Pin:2)", "sub (SUB:1/Pin:3)"] } else { ["Body1 (Pin:2)", "Body1 (Pin:3)"] };
            assert_eq!(saved, ["Tube", "sub", copies[0], copies[1]], "structure={structure}");
            let left_out = dir.join(format!("left-out-{structure}.sc"));
            run(&mut s, "file.save", json!({"path": &left_out, "linked_bodies": false}));

            let mut opened = Session::default();
            run(&mut opened, "doc.open", json!({"path": &left_out}));
            assert_eq!(names(&mut opened), saved, "structure={structure}: opened without its bodies");
            assert_eq!(opened.doc.body_material("sub"), "Copper", "structure={structure}: opened without its bodies");

            save_sub(50.0);
            let updated = run(&mut s, "component.update_links", json!({}));
            assert_eq!(updated["updated"], json!(["SUB"]), "structure={structure}: {updated}");
            assert_eq!(names(&mut s), saved, "structure={structure}: updated after the design changed");
            assert_eq!(s.doc.body_material("sub"), "Copper", "structure={structure}: updated after the design changed");
            assert_eq!(s.doc.links[&comp].source_names[..2], ["Tube", "Body1"], "structure={structure}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Opening a design saved with `linked_bodies: false` must pass the read design's native
    /// B-rep records to `realign_linked_bodies_with_records` (Pass 1b), matching `update_links`:
    /// a locally named generic root body (`Body7`) stays `Body7` with its material instead of
    /// colliding as `<design_name> (2)`.
    #[test]
    fn opening_without_linked_bodies_keeps_locally_named_generic_root_body() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-left-out-root-generic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let names = |s: &mut Session| -> Vec<String> {
            let measured = run(s, "inspect.measure", json!({"names_only": true}));
            measured["bodies"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap().to_string()).collect()
        };
        let (old_part, part, left_out) = (dir.join("old_part.sc"), dir.join("part.sc"), dir.join("left-out.sc"));
        let mut old_source = Session::default();
        run(&mut old_source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Body7"}));
        run(&mut old_source, "file.save", json!({"path": &old_part}));
        std::fs::copy(&old_part, &part).unwrap();

        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "body_name": "part"}));
        let comp = run(&mut s, "component.insert_design", json!({"path": &part, "name": "PART"}))["component"].as_u64().unwrap();
        assert_eq!(names(&mut s), ["part", "old_part"]);
        run(&mut s, "body.rename", json!({"body": "old_part", "name": "Body7"}));
        run(&mut s, "material.assign", json!({"bodies": ["Body7"], "material": "Copper"}));
        assert_eq!(names(&mut s), ["part", "Body7"]);
        run(&mut s, "file.save", json!({"path": &left_out, "linked_bodies": false}));

        let mut new_source = Session::default();
        run(&mut new_source, "solid.box", json!({"length": 12, "width": 10, "height": 10, "body_name": "Body7"}));
        run(&mut new_source, "file.save", json!({"path": &part}));

        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": &left_out}));
        assert_eq!(names(&mut opened), ["part", "Body7"], "opened without its bodies");
        assert_eq!(opened.doc.body_material("Body7"), "Copper", "opened without its bodies");
        assert_eq!(opened.doc.links[&comp].source_names, ["part"]);

        let updated = run(&mut s, "component.update_links", json!({}));
        assert_eq!(updated["updated"], json!(["PART"]), "{updated}");
        assert_eq!(names(&mut s), ["part", "Body7"], "updated after the design changed");
        assert_eq!(s.doc.body_material("Body7"), "Copper", "updated after the design changed");
        assert_eq!(s.doc.links[&comp].source_names, ["part"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With a root generic body alongside a placed component's generic body (`Body1`),
    /// `source_names_as_now` keeps pre-#29450 `source_names` unchanged because the design name
    /// still appears in `new_names`. Passing `new_records` on `doc.open` (`linked_bodies: false`)
    /// lets Pass 1b match `Body1` against `old_names`, keeping it and its material like
    /// `component.update_links`.
    #[test]
    fn opening_without_linked_bodies_keeps_pre_29450_component_body_with_root_generic_body() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-left-out-pre29450-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let names = |s: &mut Session| -> Vec<String> {
            let measured = run(s, "inspect.measure", json!({"names_only": true}));
            measured["bodies"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap().to_string()).collect()
        };
        let sub = dir.join("sub.sc");
        let save_sub = |bar: f64| {
            let mut source = Session::default();
            run(&mut source, "solid.box", json!({"length": bar, "width": 4, "height": 4, "body_name": "Body7"}));
            run(&mut source, "component.create", json!({"name": "Screw"}));
            run(&mut source, "solid.box", json!({"length": 2, "width": 2, "height": 6, "corner": [0, 0, 4], "body_name": "Body1"}));
            run(&mut source, "component.activate", json!({"component": "root"}));
            run(&mut source, "file.save", json!({"path": &sub}));
        };
        for structure in [false, true] {
            save_sub(40.0);
            let mut s = Session::default();
            let comp =
                run(&mut s, "component.insert_design", json!({"path": &sub, "name": "SUB", "structure": structure}))["component"].as_u64().unwrap();
            assert_eq!(names(&mut s), ["sub", "Body1"], "structure={structure}");
            assert_eq!(s.doc.links[&comp].source_names, ["sub", "Body1"], "structure={structure}");
            s.doc_mut().links.get_mut(&comp).unwrap().source_names = vec!["sub".into(), "sub".into()];
            run(&mut s, "material.assign", json!({"bodies": ["Body1"], "material": "Copper"}));
            let left_out = dir.join(format!("left-out-{structure}.sc"));
            run(&mut s, "file.save", json!({"path": &left_out, "linked_bodies": false}));

            let mut opened = Session::default();
            run(&mut opened, "doc.open", json!({"path": &left_out}));
            assert_eq!(names(&mut opened), ["sub", "Body1"], "structure={structure}: opened without its bodies");
            assert_eq!(opened.doc.body_material("Body1"), "Copper", "structure={structure}: opened without its bodies");
            assert_eq!(opened.doc.links[&comp].source_names, ["sub", "Body1"], "structure={structure}");

            save_sub(50.0);
            let updated = run(&mut s, "component.update_links", json!({}));
            assert_eq!(updated["updated"], json!(["SUB"]), "structure={structure}: {updated}");
            assert_eq!(names(&mut s), ["sub", "Body1"], "structure={structure}: updated after the design changed");
            assert_eq!(s.doc.body_material("Body1"), "Copper", "structure={structure}: updated after the design changed");
            assert_eq!(s.doc.links[&comp].source_names, ["sub", "Body1"], "structure={structure}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// On a disk that ignores case and Unicode form (macOS, Windows) one file can be typed several
    /// ways. Inserting it again with `reuse` finds the link it already has, instead of making a
    /// second component for the same file. A case-sensitive disk has no such pair: the test skips it.
    #[test]
    fn reuse_finds_the_link_to_a_file_typed_in_another_case_or_form() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-reuse-spelling-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        for (made, typed) in [("bracket.sc", "Bracket.sc"), ("caf\u{e9}.sc", "cafe\u{301}.sc"), ("\u{e9}tag\u{e8}re.sc", "\u{c9}TAG\u{c8}RE.sc")] {
            save_box(&dir.join(made), 5.0);
            if !dir.join(typed).exists() {
                continue;
            }
            let mut s = Session::default();
            run(&mut s, "component.insert_design", json!({"path": dir.join(made)}));
            let components = s.doc.components.len();
            run(&mut s, "component.insert_design", json!({"path": dir.join(typed), "reuse": true}));
            assert_eq!(s.doc.links.len(), 1, "{made} typed as {typed}: {:?}", s.doc.links.values().map(|l| &l.path).collect::<Vec<_>>());
            assert_eq!(s.doc.components.len(), components, "{typed} reuses the component of {made}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn link_targets_with_unlike_names_are_not_one_target() {
        let dir = std::env::temp_dir().join(format!("solidcraft-link-targets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        save_box(&dir.join("a.sc"), 5.0);
        save_box(&dir.join("b.sc"), 6.0);
        assert!(super::super::design_link::same_link_target(None, &dir.join("a.sc"), &dir.join("a.sc")));
        assert!(!super::super::design_link::same_link_target(None, &dir.join("a.sc"), &dir.join("b.sc")));
        assert!(!super::super::design_link::same_link_target(None, &dir.join("a.sc"), &dir.join("sub").join("a.sc")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A nested importer link outside the open design's folder is neither read nor hashed until
    /// its folder is allowed, judged against the open design (not the subassembly's folder).
    #[test]
    fn stale_nested_importer_outside_open_design_is_not_hashed() {
        let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-nested-importer-hash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sub_dir = dir.join("sub");
        let host_dir = dir.join("host");
        std::fs::create_dir_all(&sub_dir).unwrap();
        std::fs::create_dir_all(&host_dir).unwrap();

        // Put the importer file inside the subassembly's own folder (outside the open host's
        // folder) to prove consent is judged against the open design, not the subassembly.
        let imp_file = sub_dir.join("board.smp");
        std::fs::write(&imp_file, b"updated-importer-bytes").unwrap();
        let sub_path = sub_dir.join("sub.sc");
        let mut sub = Session::default();
        run(&mut sub, "component.create", json!({"name": "Board"}));
        let comp = sub.doc.components.iter().find(|c| c.name == "Board").unwrap().id;
        run(&mut sub, "solid.box", json!({"length": 10, "width": 10, "height": 5, "operation": "new", "body_name": "Pcb"}));
        let feat = sub.doc.features.last().unwrap().id;
        sub.doc_mut().links.insert(
            comp,
            DesignLink {
                path: imp_file.to_string_lossy().into_owned(),
                feature: feat,
                configuration: None,
                configuration_identity: None,
                parameters: std::collections::BTreeMap::new(),
                inherited: Vec::new(),
                source_names: vec!["Pcb".into()],
                inherited_metadata: solidcraft_doc::Metadata::default(),
                file_sha256: Some("0000000000000000000000000000000000000000000000000000000000000000".into()),
                step_names: None,
                importer: Some(solidcraft_doc::LinkImporter {
                    format: "smp.import".into(),
                    plugin: Some("smp".into()),
                    version: Some("0.1.0".into()),
                    options: Value::Null,
                }),
                canvases: None,
                tree: None,
            },
        );
        run(&mut sub, "file.save", json!({"path": &sub_path}));

        let mut host = Session { path: Some(host_dir.join("host.sc").to_string_lossy().into_owned()), ..Session::default() };
        run(&mut host, "component.insert_design", json!({"path": &sub_path}));
        host.plugin_state.linked_files.clear();

        let _digest_guard = FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_file_digests();
        FILE_HASH_COMPUTED.with(|n| n.replace(0));
        let refused = run(&mut host, "component.update_links", json!({}));
        assert_eq!(FILE_HASH_COMPUTED.with(std::cell::Cell::get), 0, "unconsented nested importer file must neither be read nor hashed: {refused}");
        let warnings: Vec<&str> = refused["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        assert!(!warnings.iter().any(|w| w.contains("holds older bodies")), "{refused}");

        // Once the open design allows the folder, the nested importer link is hashed and reported.
        host.plugin_state.link_folders.push(sub_dir.clone());
        clear_file_digests();
        FILE_HASH_COMPUTED.with(|n| n.replace(0));
        let allowed = run(&mut host, "component.update_links", json!({}));
        assert_eq!(FILE_HASH_COMPUTED.with(std::cell::Cell::get), 1, "consented nested importer file must be hashed once: {allowed}");
        let warnings: Vec<&str> = allowed["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        assert!(warnings.iter().any(|w| w.contains("holds older bodies") && w.contains("board.smp")), "{allowed}");
        drop(_digest_guard);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// When the operation is already cancelled, the nested stale-link loop exits before hashing
    /// any nested files.
    #[test]
    fn stale_nested_links_stops_before_hashing_when_cancelled() {
        let dir = std::env::temp_dir().join(format!("solidcraft-nested-cancel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let part1 = dir.join("part1.sc");
        let part2 = dir.join("part2.sc");
        let sub_path = dir.join("sub.sc");
        save_box(&part1, 10.0);
        save_box(&part2, 12.0);

        let mut sub = Session::default();
        run(&mut sub, "component.insert_design", json!({"path": &part1, "name": "P1"}));
        run(&mut sub, "component.insert_design", json!({"path": &part2, "name": "P2"}));
        run(&mut sub, "file.save", json!({"path": &sub_path}));

        save_box(&part1, 20.0);
        save_box(&part2, 24.0);
        let bytes = std::fs::read(&sub_path).unwrap();
        let scan = || stale_nested_links(&sub_path, &bytes, None, &[], &std::collections::BTreeSet::new());

        let _digest_guard = FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_file_digests();
        FILE_HASH_COMPUTED.with(|n| n.replace(0));
        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        progress.cancel();
        let stale = solidcraft_doc::progress::watch(progress, scan);
        assert_eq!(FILE_HASH_COMPUTED.with(std::cell::Cell::get), 0, "a cancelled scan must not hash nested links");
        assert!(stale.is_empty(), "{stale:?}");
        // Not cancelled, the same scan reads both parts and finds them newer.
        assert_eq!(scan().len(), 2);
        assert_eq!(FILE_HASH_COMPUTED.with(std::cell::Cell::get), 2);
        drop(_digest_guard);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

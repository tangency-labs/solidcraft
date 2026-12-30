//! Documents and files: new, open designs, CAD files and drawings, insert STEP, save, export.

#[path = "file_easyprint.rs"]
mod easyprint;

#[path = "file_import.rs"]
pub(crate) mod import;

#[path = "file_open_steps.rs"]
pub(crate) mod open_steps;

#[path = "file_split_step.rs"]
pub(crate) mod split_step;

#[path = "file_step_xml.rs"]
mod step_xml;

#[cfg(not(target_arch = "wasm32"))]
#[path = "file_send.rs"]
mod send;

use std::io::Cursor;

use serde_json::{Value, json};
use solidcraft_doc::Document;
use solidcraft_io::formats::{self, BrepRead, ImportTarget, MeshRead, ReadOptions};
use solidcraft_io::{DesignContainerReader, Format, StepAssemblyOptions, StepAssemblyRoot};

use super::CommandSpec;
use super::{export_curves, print_face};
use crate::params::{bad, bool_, num, str_, string_list};
use crate::schema::apps::{AppInfo, AppsParams, AppsResult, SendToAppParams, SendToAppResult};
#[cfg(not(target_arch = "wasm32"))]
use crate::schema::file::GpgKeyInfo;
use crate::schema::file::{
    ExportResult, GpgKeysParams, GpgKeysResult, NewerFileReport, OpenElsewhere, OpenReply, OpenResult, OpenedDesign, OpenedDrawing, OpenedFile,
    OpenedPointCloud, RecoverParams, RecoverResult, RecoveredDesign, RecoveryDiscardParams, RecoveryDiscardResult, RecoveryListParams,
    RecoveryListResult, SignatureRecord, SignatureReport, VerifyParams, VerifyResult,
};
use crate::schema::insert_mesh::{InsertMeshParams, MeshInserted};
use crate::schema::insert_step::{InsertStepParams, StepImportHeader, StepInserted, SurfaceBody};
use crate::schema::new_design::{NewDesignParams, NewDesignResult};
use crate::schema::save::{
    PackageParams, PackageResult, SaveAllParams, SaveAllResult, SaveAllSkipped, SaveAsParams, SaveParams, SaveResult, SignedSave,
};
use crate::schema::save_mesh::{SaveMeshResult, SlicerDelivery};
use crate::schema::slicers::{SlicerInfo, SlicersParams, SlicersResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session, store_link_names};

const INSERT_MESH_CONTRACT: TypedContract<InsertMeshParams> = TypedContract::new();
const STL_TO_STEP_CONTRACT: TypedContract<crate::schema::insert_mesh::StlToStepParams> = TypedContract::new();
const INSERT_STEP_CONTRACT: TypedContract<InsertStepParams> = TypedContract::new();

struct HostSave {
    uid: u64,
    bytes: Option<Vec<u8>>,
}

thread_local! {
    // The browser's host persists the prepared save after the engine has encoded it.
    static HOST_SAVE: std::cell::RefCell<Option<HostSave>> = const { std::cell::RefCell::new(None) };
}

// Add the notice once at the command boundary, including when the writer runs
// on a scratch copy to model threads. Keep any warnings from the writer.
fn explicit_export(s: &mut Session, p: &Value, run: super::Run) -> Result<Value> {
    let mut reply = run(s, p)?;
    if let Some(file) = &s.doc.newer_file
        && file.any_unread_field_in("features", |_| true)
        && let Some(fields) = reply.as_object_mut()
        && let Some(warnings) = fields.entry("warnings").or_insert_with(|| json!([])).as_array_mut()
    {
        warnings.extend(file.warnings().into_iter().map(Value::String));
    }
    Ok(reply)
}

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("file.new", "New Design", crate::checked!("file.new", new_doc))
        .any_part()
        .icon("new")
        .key("Ctrl+N")
        .noundo()
        .contract(&NEW_DESIGN_CONTRACT)
        .output(output_schema_for::<NewDesignResult>)
        .params("name?; new_tab?: bool (true opens the design in a tab of its own after the active one and shows it, so the design that was open stays open and every later command acts on the new one; default false: the active design is replaced and its unsaved changes are lost, with no Undo; the desktop window only) → name, document_id"),
    CommandSpec::new("doc.open", "Open", crate::checked!("doc.open", open)).any_part()
        .icon("open")
        .key("Ctrl+O")
        .noundo()
        .contract(&OPEN_CONTRACT)
        .output(output_schema_for::<OpenReply>)
        .params(concat!(
            "path: .sc design, a .scprt part or .scasm assembly (the same design file under another name; or a .solidcraft design from an earlier release), a .scdwg drawing file (opens the design it draws with the drawing open, as drawing.open_file; the reply's drawing_file names it), .dxf/.svg drawing (opens as a new, unsaved design with an XY sketch, using sketch.insert_dxf/sketch.insert_svg units and defaults), or a .step/.stp/.stpZ/.step.gz/.stpx/.igs/.fcstd/.3dm/.prt/.asm/.3mf/.stl/.obj/.osd/.glb/.gltf/.kicad_pro/.kicad_pcb file (STEP, STEP XML (an AP242 Edition 3 assembly: its part files are read from its folder), IGES, FreeCAD, Rhino, Creo (also a versioned part.prt.3; an assembly's parts are read from its folder), 3MF, STL, OBJ, SprutCAM OSD, glTF or KiCad PCB; opens as a new design holding the file as a component named after it, as file.insert_step and file.insert_mesh make), or a .ply/.pcd/.e57/.xyz/.pts/.asc point cloud (opens as a new design holding it, as pointcloud.insert makes; its `units` and `max_points` as there); ",
            "svg_placement?: {at?, scale?, angle?, align?, dpi?, simplify?} for SolidCraft's SVG reader (see sketch.insert_svg); ",
            "new_tab?: bool (true opens the file in a tab of its own after the active one and shows it, even when the active design is empty, so the design that was open stays open; default false: a design that is not empty is kept in its tab and the file gets one, an empty one is replaced; a design already open in a tab is shown instead; a person in the middle of a dialog or tool at the window gets the tab behind the active one, so check document.list; sent by the in-app Assistant while Follow tabs opened by the Assistant is off, the design opens behind the one shown and the reply adds background: true and a note: the turn goes on with it there; the desktop window only); ",
            "tab?: whole number (the desktop app: open it as a design in a new tab at this place among the tabs, 0 the first, past the last at the end, never in place of the design shown; a design already open shows its tab instead; given with `new_tab`, the place wins; elsewhere ignored); ",
            "up?: z|y for a STEP, IGES, FreeCAD, Rhino, Creo or glTF file (see file.insert_step and file.insert_mesh); ",
            "names?: auto|solid|product|instance for a STEP, IGES, FreeCAD, Rhino or Creo file (see file.insert_step); ",
            "units?: for an STL or OBJ file (see file.insert_mesh); ",
            "origin?: bool for a mesh file (see file.insert_mesh); ",
            "folder?: bool for a STEP, IGES, FreeCAD, Rhino or Creo file (see file.insert_step); ",
            "pmi?: bool for a STEP file (see file.insert_step; → pmi: {plane?, planes?, datums, tolerances, not_read?}); a STEP file with alternative shapes of a part → representations: [{part, name?, kind, status}] (see file.insert_step); ",
            "split_to_files?: bool for a STEP file (see file.insert_step; opens the written top `.sc`); ",
            "split_folder?: folder path with `split_to_files` (default: the file's directory); ",
            "overwrite?: bool with `split_to_files` (default false: refuse when a target `.sc` already exists); ",
            "structure?: bool with `split_to_files` (default true: each linked assembly keeps its components, as component.insert_design with structure; false: each linked assembly is one component holding all its bodies); refused without `split_to_files`); ",
            "reuse_import?: bool (STEP/IGES: reuse an unchanged import from the local saved-model cache, default true; false recomputes without reading or writing the cache; → import_reused: bool, content_sha256: exact source digest. A design whose file keeps no model this build takes: false rebuilds it without reading or writing the model this build kept for it); ",
            "history?: features|solids for a FreeCAD file (see file.insert_step); ",
            "reader?: solidcraft|cadmpeg for a STEP, IGES, FreeCAD or Rhino file (see file.insert_step); ",
            "body_index?: zero-based body occurrence of a .step/.stp file, in the reader's order (SolidCraft reader only; see file.insert_step); ",
            "geometry?: meshes|exact for an OpenUSD file (see file.insert_mesh); ",
            "for a KiCad PCB: thickness?: board thickness in mm (default from the board); ",
            "components?: bool (default true); ",
            "copper?: \"overlay\" (default: flat copper just above the board), \"none\" (leave the traces out) or \"mesh\" (modelled with thickness; true also means mesh; pads are included whenever copper is enabled); ",
            "silkscreen?: bool (default true: the silk shapes and text); ",
            "stackup?: off|exact (default off: exact uses complete stackup dielectric dimensions); ",
            "holes?: none|mounting|pads|all (default mounting: the board's mounting holes, every unplated hole and each hole of a MountingHole footprint; pads adds the plated holes of through-hole pads, all adds vias; a hole left out is solid board and closed copper, and a hole that reaches the board's edge or a cutout is always kept); ",
            "color?: \"#rrggbb\" or [r, g, b] (board substrate colour); ",
            "solder_mask?: none|mesh (front and back solder mask with openings over pads; default none); ",
            "component_bodies?: mesh|solid (STEP component models; default mesh; solid keeps them as exact bodies, and VRML stays mesh); ",
            "representation?: mesh|brep (the board itself; default brep: a solid whose faces can be picked); ",
            "read_only?: bool (a design: saving to its own file is refused, file.save_as keeps the changes elsewhere; read_only: true sets a clean already-open tab read-only when reused, or opens a separate tab if it has unsaved edits; a design whose file is read-only on disk opens read-only too, and the reply says read_only_on_disk); ",
            "linked_bodies?: all|folder (a design saved without the bodies of its linked designs and STEP files, file.save's `linked_bodies: false`: which linked files are read for them as it opens; default all; folder: only files in the design's own folder or below it, and the other links have no bodies until component.update_links reads them; warnings name each link not read); ",
            "verify?: bool (default false: a design's signature is checked and reported, `signature`) → open_elsewhere: {host, user, app, opened} when another SolidCraft has the design open (its lock file is fresh); ",
            "newer_file: {format, reads_up_to, unknown_changes, not_understood, notice} and warnings when a newer SolidCraft saved it: it opens all the same, and what this version can't read is named there and kept by saving; ",
            "print_faces_left_out: the bodies the opened design shows, by their shown names, whose print faces (body.print_face) the file held and the design opened without, because they are not kept (the app's Keep print faces preference, off by default); empty otherwise. ",
            "When the desktop window reuses a tab it returns already_open: true, reloaded: false and dirty (whether the tab has unsaved changes). The counts describe the open design, which may differ from the file on disk.",
        )),
    CommandSpec::new("file.revert_saved", "Revert to Saved", crate::checked!("file.revert_saved", revert_saved))
        .any_part()
        .icon("open")
        .noundo()
        .contract(&REVERT_SAVED_CONTRACT)
        .output(output_schema_for::<crate::schema::file::RevertedDesign>)
        .params(concat!(
            "→ reads the active design again from the file it was opened or saved as, as File > Revert to Saved does, and answers as doc.open does, with document_id, the id the design has from now on. ",
            "It never asks: unsaved changes are lost, and the history with them. ",
            "A design with no file yet, and a file that is gone or unreadable, are refused and leave the design as it is",
        )),
    CommandSpec::new("file.insert_step", "Insert STEP", crate::checked!("file.insert_step", insert_step)).begins_edit()
        .at("SOLID", "INSERT")
        .icon("import")
        .contract(&INSERT_STEP_CONTRACT)
        .output(output_schema_for::<crate::schema::insert_step::InsertPartResult>)
        .params(concat!(
            "path: STEP (.step/.stp, or packed: .stpZ or .step.gz, holding one STEP file), STEP XML .stpx (AP242 Edition 3: an assembly whose .stp/.step part files are read from its folder and below; one component per part, features_added: every Import feature, a part file that is missing or not read is a warning; no link is kept, and flatten, body_index, split_to_files and pmi do not apply), IGES, FreeCAD .FCStd, Rhino .3dm or Creo .prt/.asm file (also a versioned part.prt.3; an assembly's parts are read from its folder), or a file an installed, enabled importer plugin reads (routed to component.insert_design with format?, options?, name?, parent?, translate?, matrix?, tolerance?, axis?, angle?, origin?; importer files require a link and refuse STEP-only options). Built-in files (its bodies join the design as an Import base feature in a new component named after the file, placed in the active component; an assembly's products become nested components, a repeated part one component with an occurrence per placement, all held as one rigid group until component.unlock → path, feature: the Import feature's id, name: its name (a FreeCAD file with only sketches: feature is its first sketch's id, name is the component's name, and history is \"sketches\"), bodies: the bodies it made, by name (created_bodies: the same names), warnings: what the file reader noticed and put right, then each part the kernel's check of the parts finds needs repair (a script's, the CLI's or an agent's call waits for that check; a window's own insert does not), system: the program the file's header names, content_sha256: the SHA-256 of the file's exact bytes, exporter? and exporter_up?: the exporter and which way up its files are, only when the file's header names a program whose up direction is known (SolidCraft's own files: z), transform?: with `matrix` or `translate` and without `split_to_files`, the placement as the design stores it, step_import?: the STEP header (a STEP file read by SolidCraft's own reader), pmi?: with `pmi: true`, what of the file's semantic PMI came in, profile?: while the profiler records, component, component_name, occurrence, subcomponents?, rigid_members?: the occurrences its rigid group holds, group?: the folder, surface_bodies?: [{name, reason?}] the bodies that came in as open surfaces because no closed solid could be made of them (no volume, so clearance and interference checks cannot see them; the reason says why, and the warnings name any face left out; omitted when every body is a solid), representations?: [{part, name?, kind: exact|tessellated, status: used|left_out}] every shape of each part that a STEP file gives several shapes of, naming all but one as alternatives (the bodies come from one of them, exact geometry before a mesh; omitted when the file names none)); ",
            "folder?: bool (default false; true: an assembly's import, which has subcomponents, goes into a new history folder named `Group #N`); ",
            "flatten?: bool (default false; true: every solid comes in as a body of the import's own component, with no subcomponents, occurrences, joints or rigid group: a part placed several times is one body per placement where the file places it, and, as no component says which part a body belongs to, its name is prefixed with the outermost named part holding it (`R63: Terminal`), a placeholder name (empty, a bare number, or an exporter's `… STEP translator …`) giving way to its nearest named product's); refused with `split_to_files`); ",
            "split_to_files?: bool (default false; a STEP `.step`/`.stp` file: true writes each leaf product once as a `.sc` and each assembly node as a `.sc` that links its children, under `split_folder`, then insert the top assembly; mutually exclusive with `flatten` → split_root, split_files); ",
            "split_folder?: folder path (with `split_to_files`; default: the STEP file's directory); ",
            "overwrite?: bool (with `split_to_files`; default false: refuse when a target `.sc` already exists); ",
            "structure?: bool (with `split_to_files`; default true: each linked assembly keeps its components, as Insert Design's Keep its components; false: each linked assembly is one component holding all its bodies); refused without `split_to_files`); ",
            "name? (the feature's and the component's); ",
            "up?: z|y (default z: the file's axes are kept; y: the file has Y up, so the import's component is turned a quarter turn about X, Y becoming Z → stand_up: its occurrence); ",
            "names?: auto|solid|product|instance (default auto: keep meaningful solid names, replace placeholders with the nearest named product, else instance; solid: the solid's own name; product: the part's name; instance: the occurrence's name, else the product's); ",
            "history?: features|solids for a FreeCAD file (default features: its sketches and the Pad, Pocket, Revolution, Groove, Fillet, Chamfer and primitive features that use them are rebuilt as features in the new component, when every one can be and they build what the file holds → features_added, history: \"features\"; else, or with solids, the file's solids come in as an Import feature, and a warning says why the history was not rebuilt; with features, the file's sketches then come in beside the solids as editable sketches → features_added, history: \"sketches\"; a file with no solid or surface, only sketches, brings its sketches alone in the new component, with no bodies and a warning that it has no solids → features_added, history: \"sketches\"; with solids, such a file is refused, saying so); ",
            "reader?: solidcraft|cadmpeg for a .step/.stp, .igs/.iges, FreeCAD or Rhino file (default solidcraft: SolidCraft's own STEP or IGES reader, which keeps the STEP text (an IGES file restated as STEP), a FreeCAD or Rhino file's solids restated as STEP by cadmpeg's STEP writer first; cadmpeg: cadmpeg's model read straight into B-rep records, with no STEP text in between, a STEP or IGES file decoded by cadmpeg's STEP or IGES decoder, to compare the two; `flatten` works with either); ",
            "body_index?: zero-based STEP body occurrence in the reader's order, counting a body that cannot be read and each placement of a repeated part (.step/.stp, SolidCraft reader only); only that body is converted, with its placement and product names, and the design keeps the choice; an index past the last body, or a file or reader that cannot select, is refused; default: every body; ",
            "translate?: [x, y, z] in mm (numeric, or {\"x\", \"y\", \"z\"}; moves the new component's occurrence in the active component, after `up`, as component.insert_design takes it, including with `split_to_files`; not with `matrix`); ",
            "matrix?: [12 or 16 numbers] (where the new component's occurrence sits in the active component, after `up`: a rigid row-major 3x4 rotation-and-translation or 4x4 matrix, flat or as rows, as occurrence.move takes it, its translation column (entries 4, 8 and 12) numbers or length expressions: one that names a parameter is kept, and the import follows the parameter when it changes (a grounded one stays); a scale, shear or mirror is refused before the file is read); ",
            "tolerance? (see occurrence.move); envelope?: \"box\" (also add the import's envelope, a hidden box around every body it placed, in its component, as solid.bounding_solid with `component` makes it → envelope: the body; inspect.clearance and inspect.interference check it instead of the parts with `envelopes: true`); ",
            "link?: bool (default true: keep a STEP source link for Update Links; false keeps an independent copy; a packed STEP file always comes in as a copy; without a disk path the web app keeps a copy); ",
        )),
    CommandSpec::new("file.insert_mesh", "Insert Mesh", crate::checked!("file.insert_mesh", insert_mesh)).begins_edit()
        .at("SOLID", "INSERT")
        .icon("import")
        .contract(&INSERT_MESH_CONTRACT)
        .output(output_schema_for::<MeshInserted>)
        .params(concat!(
            "path: .3mf, .stl, .obj, .osd (SprutCAM), .ply (with faces), .glb or .gltf file (its meshes join the design as mesh bodies in a new component named after the file → component, component_name, occurrence; a glTF file's node tree becomes nested components held as one rigid group until component.unlock, a mesh placed again another occurrence, its materials the bodies' appearances, and its metres millimetres); ",
            "name?; ",
            "up?: z|y for a glTF file (default y: glTF has Y up, so the import's component is turned a quarter turn about X, Y becoming Z → stand_up: its occurrence; z: the file's axes are kept); ",
            "units?: mm|cm|m|in|ft for an STL or OBJ file, or a PLY file with faces (default mm): the unit its coordinates are in, scaled to millimetres as the file is read (a 3MF or glTF file states its own). The design keeps the millimetre mesh and not the unit, so insert the file again to try another; ",
            "origin?: bool (default false: the mesh keeps its file's coordinates; true: once read, scaled and stood up, the import's occurrence is moved so the box around its bodies is centred on X and Y of the active component with its lowest point on Z = 0 → moved_to_origin: [x, y, z], the shift made); ",
            "crease_angle_degrees?: 0..180 (0 clears imported shading normals for the previous flat-shading behavior; positive angles regenerate angle-weighted normals across manifold edges below this crease angle; omitted keeps authored OBJ normals/smoothing groups, or flat shading when absent; geometry stays unchanged); ",
            "geometry?: meshes|exact for an OpenUSD file (default meshes: its meshes as mesh bodies, a B-rep with no mesh left out; exact: its exact B-rep where it has one, a BrepArray's solids and shells, comes in as B-rep bodies of an Import feature, as file.insert_step brings a FreeCAD file read with reader: cadmpeg, its prims a product tree, a mesh that only shows a B-rep not read again, and only its meshes with no B-rep as mesh bodies → geometry: \"exact\"; up and origin work as for its meshes; crease_angle_degrees is refused)",
        )),
    CommandSpec::new("file.save", "Save", crate::checked!("file.save", save)).any_part()
        .icon("save")
        .key("Ctrl+S")
        .noundo()
        .contract(&SAVE_CONTRACT)
        .output(output_schema_for::<SaveResult>)
        .params(concat!(
            "path? (default: current file; a name that opens as another kind of file, such as .step, .stl or .dxf, is refused: file.export writes those); ",
            "format?: container|json (default: json for .json, otherwise container); ",
            "compression?: fast|compact (default: fast); ",
            "cache_level?: 1..9 (how hard the saved model is compressed, for this save: 1 is fastest, 9 is smallest; default: the design's own level, the `cache_level` of document.metadata.set, else 6; a container only); ",
            "cache?: bool (the evaluated model, so the design opens without rebuilding; default: true; left out, without waiting, while an imported file's check of its parts still runs); ",
            "linked_bodies?: bool (the bodies of linked designs and linked STEP files, with a linked design's mesh bodies; false: the file keeps each link without its bodies, opening the design reads them from the linked files again, and a container has no saved model; a link whose file cannot be read now keeps its bodies and is named in warnings; default: as the design was last saved or opened, true for a new design); ",
            "preview?: bool (saved display meshes, default: false); ",
            "overwrite?: bool (replace the design's file even though another program or computer changed it since it was opened or saved; without it that save is refused); ",
            "sign?: bool (the app's own Save only: sign the save with GnuPG, appending a provenance record; container only; a script or agent is refused); ",
            "signing_key?: fingerprint or user id (default: GnuPG's default signing key) → signature: {method, fingerprint, user_id?} when signed; ",
            "also_export?: [stl|3mf|step] (once the design is written, also export it beside the design file with the same base name, part.sc → part.stl, part.3mf, part.step, as file.export with nothing selected and its default options; an existing file of that name is replaced, each written atomically; default: the design's own choice, its `also_export` property set in Design Properties or with document.metadata.set, none when it has none; [] writes none; an export that fails does not fail the save → also_exported: [{format, path, error?}]; a design with no bodies writes none); ",
            "→ print_faces_left_out: the bodies the design shows, by their shown names, whose print faces the file was written without, because they are not kept (the app's Keep print faces preference, off by default; the design keeps them); empty otherwise; drawings_moved_in as file.save_as",
        )),
    CommandSpec::new("file.save_as", "Save As", crate::checked!("file.save_as", save_as)).any_part()
        .icon("save")
        .key("Ctrl+Shift+S")
        .noundo()
        .contract(&SAVE_AS_CONTRACT)
        .output(output_schema_for::<SaveResult>)
        .params(concat!(
            "path (a design file name, .sc as a rule; one that opens as another kind of file, such as .step, .stl or .dxf, is refused: file.export writes those); ",
            "format?: container|json (default: json for .json, otherwise container); ",
            "compression?: fast|compact (default: fast); ",
            "cache_level?: 1..9 (how hard the saved model is compressed, for this save: 1 is fastest, 9 is smallest; default: the design's own level, the `cache_level` of document.metadata.set, else 6; a container only); ",
            "cache?: bool (the evaluated model, so the design opens without rebuilding; default: true; left out, without waiting, while an imported file's check of its parts still runs); ",
            "linked_bodies?: bool (the bodies of linked designs and linked STEP files, with a linked design's mesh bodies; false: the file keeps each link without its bodies, opening the design reads them from the linked files again, and a container has no saved model; a link whose file cannot be read now keeps its bodies and is named in warnings; default: as the design was last saved or opened, true for a new design); ",
            "preview?: bool (saved display meshes, default: false); ",
            "overwrite?: bool (as file.save, when `path` is the design's own file); ",
            "sign?: bool and signing_key? (as file.save, and likewise only from the app's own Save); ",
            "also_export?: [stl|3mf|step] (as file.save: also export the design beside the new file, part.sc → part.stl, part.3mf, part.step; default: the design's own also_export property → also_exported) → print_faces_left_out as file.save; drawings_moved_in: the drawings the design kept in drawing files (.scdwg), by name, when it is saved to another file: the new file holds them itself, and the drawing files are not changed and still draw the original",
        )),
    CommandSpec::new("file.package", "Package", crate::checked!("file.package", package)).any_part()
        .icon("save")
        .noundo()
        .contract(&PACKAGE_CONTRACT)
        .output(output_schema_for::<PackageResult>)
        .params(concat!(
            "path (a new design file, .sc as a rule; not the design's own file or one it links) — saves a copy of the design and everything it links as one plain design file to send: ",
            "every linked design, and every design those link, comes in as a component with its own history, as component.break_link brings it, the links are cut, and the rebuild cache is left out (opening the file rebuilds it); imported bodies stay. ",
            "The open design, its file and its linked files are not changed. A link whose history can't come in (its file is missing, unreadable or not allowed) keeps the bodies it last read and is named in not_included; ",
            "format?: container|json (default: json for .json, otherwise container); compression?: fast|compact (default: compact); ",
            "keep_history?: bool (default true; false: the bodies only, with no timeline, each exact B-rep or, named in as_mesh?: [body names], a mesh; quality?/chord? as the mesh exports take them) ",
            "→ path, bytes, brought_in, not_included, notices, breps?, meshes?, left_out?, warnings",
        )),
    CommandSpec::new("file.save_all", "Save All", crate::checked!("file.save_all", save_all)).any_part()
        .icon("save")
        .key("Ctrl+Alt+S")
        .noundo()
        .contract(&SAVE_ALL_CONTRACT)
        .output(output_schema_for::<SaveAllResult>)
        .params(concat!(
            "no parameters → {saved, skipped, saved_count, skipped_count}: saves every open design tab that has unsaved changes ",
            "and a writable file path, without prompting for untitled tabs or overwriting read-only or externally changed files; ",
            "clean tabs are ignored and ineligible dirty tabs are reported in `skipped`",
        )),
    CommandSpec::new("file.verify", "Verify Signature", crate::checked!("file.verify", verify)).any_part()
        .icon("shield")
        .noundo()
        .contract(&VERIFY_CONTRACT)
        .output(output_schema_for::<VerifyResult>)
        .params("path? (default: the design's current file) → {path, status, reason?, truncated, records: [{method, key_id, user_id?, author?, created?, format, covered}]}: status is unsigned, valid, not_covered (signed earlier, saved since without a key), invalid or unsupported"),
    CommandSpec::new("file.gpg_keys", "Signing Keys", crate::checked!("file.gpg_keys", gpg_keys)).any_part()
        .icon("shield")
        .noundo()
        .contract(&GPG_KEYS_CONTRACT)
        .output(output_schema_for::<GpgKeysResult>)
        .params("→ {available, keys: [{fingerprint, key_id, user_id, on_card}]}: the GnuPG secret keys a save can sign with (desktop only)"),
    CommandSpec::new("doc.recovery_list", "Recoverable Designs", crate::checked!("doc.recovery_list", recovery_list)).any_part().icon("restore")
        .noundo()
        .contract(&RECOVERY_LIST_CONTRACT)
        .output(output_schema_for::<RecoveryListResult>)
        .params("dir? (default: the recovery folder) → designs autosaved by apps that crashed or closed with unsaved changes"),
    CommandSpec::new("doc.recover", "Recover Design", crate::checked!("doc.recover", recover)).any_part().icon("restore")
        .noundo()
        .contract(&RECOVER_CONTRACT)
        .output(output_schema_for::<RecoverResult>)
        .params("id (from doc.recovery_list); dir?; discard?: bool (delete the entry once open); linked_bodies?: all|folder (a design saved without the bodies of its linked designs, whose copy lacks a link's bodies: which linked design files are read for them, as doc.open's `linked_bodies`; default all) — opens it with its file path, unsaved; → document_id, the id the design has from now on; warnings name each link not read"),
    CommandSpec::new("doc.recovery_discard", "Discard Recovered Design", crate::checked!("doc.recovery_discard", recovery_discard))
        .any_part()
        .icon("delete")
        .noundo()
        .contract(&RECOVERY_DISCARD_CONTRACT)
        .output(output_schema_for::<RecoveryDiscardResult>)
        .params("id, or all: true; dir?"),
    CommandSpec::new("file.export", "Export", |s, p| explicit_export(s, p, crate::checked!("file.export", export)))
        .icon("export")
        .noundo()
        .contract(&EXPORT_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::file::FileExportResult>)
        .params("path; format?: stl|stla|obj|osd|step|3mf|3mf-tagged|glb|usd|3dm|urdf|mjcf|sdf|json, or plugin_id.entry for an installed exporter plugin (plugin.list exporters), which writes the whole design with options?: the slot's declared options (output files: a .zip path keeps the archive, otherwise path is a folder; overwrite?: bool, default false, permits replacing files in that folder; reply files lists written paths; default from extension; an extension SolidCraft doesn't write goes to the exporter plugin that claims it; mjcf: the whole assembly as a MuJoCo model, as file.export_mjcf, named by format (a `.xml` path alone is not MJCF); sdf: a Gazebo model folder (model.config, model.sdf, meshes/, textures/), as file.export_sdf (the path is the folder, a `.sdf` ending dropped; name?, static?, gravity?, mesh_uris?, model_uris?, simple_collisions?, quality?); docs/sdf.md; 3mf-tagged: 3MF whose triangles carry their B-rep face, at full precision, for meshing and analysis tools; docs/formats/3mf-face-tags.md; obj: the colours of the bodies go in a material library (`.mtl`) written next to the mesh file; osd: SprutCAM's drawing, a mesh of each body with its normals and the colours of its faces; glb: binary glTF in metres with Y up, each body placed and named, its colours, metallic, roughness and opacity as materials (a look that is not opaque is alpha blended), and the Glass a render setup gives a body as glTF transmission; Glass with subsurface scattering, Glass two setups give a body differently, or a body a render setup gives an image texture, is refused; urdf: the whole assembly as a robot, with STL meshes written next to it, or where mesh_prefix points with place_meshes; docs/urdf.md; 3dm: Rhino 8, written by cadmpeg: each body where the design shows it (no components), named and in its colour, as its exact shape when every face is planar and every edge straight, else as its mesh, with warnings for what the file leaves out; fcstd is refused, as cadmpeg cannot write a new FreeCAD file yet); bodies?: [names] (JSON, URDF and MJCF export the complete design); visible_only?: bool (default false: true writes only the bodies the view shows, leaving hidden bodies out; when a body is hidden, STEP by SolidCraft's own writer keeps the components of a design, with the bodies shown, and the other formats write those bodies as they write chosen bodies; refused with bodies, when no body is visible, for exporter plugins, and for JSON, URDF, MJCF and SDF); writer?: solidcraft|cadmpeg (STEP and IGES only, refused for the other formats; default solidcraft: SolidCraft's own writers; cadmpeg: written from the design by cadmpeg, STEP AP242 with the components and colours but no solid names, IGES 5.3 with each body where the design shows it, named and coloured; warnings say what the file leaves out); urdf only: mesh_prefix? (before each mesh file name, e.g. package://robot/meshes/), place_meshes? (default false: the meshes next to the .urdf whatever mesh_prefix says; true: written where mesh_prefix points, its folder made), effort? (default 1000), velocity? (default 10), mimic? (default false; true: motion links as <mimic>), images?: bool (URDF and OpenUSD, default false, true for OpenUSD with purpose: distribution; true: each shown canvas and decal is written as a textured quad, its image next to the URDF or, for OpenUSD, in the .usdz package, a .usda or .usdc file leaving them out with a warning; an OpenUSD export of chosen bodies writes none, with a warning); quality?: standard|fine|finest (STL, OBJ, 3MF, GLB, OpenUSD, Rhino, URDF and SDF: how closely the mesh follows curved faces, a chord tolerance of 2e-4, 5e-5 or 1e-5 of each body's size; default standard); chord?: mm, 0.001 to 1000 (instead of quality, for the same formats: one chord tolerance for every body; coarser gives fewer triangles); objects?: body|component (3MF only: one object per body, the default, or one object for each placed component with two or more bodies, with those bodies as its parts, so a slicer loads them as one object with parts); lay_on_print_faces?: bool (STL and 3MF only, default false: each body with a print face (body.print_face) is written laid on it, as a slicer export lays it → print_faces: the bodies laid, warnings: each body that has a print face but was written as it lies); solids?: body|face (ASCII STL, format stla only, default body: face writes one `solid <name>` block per B-rep face, named by the face's persistent name, for CFD meshers; docs/formats/stl-face-solids.md); physics?: bool (OpenUSD only, default false: true also writes the joints, gears and racks as PhysX couplings of their joints, the grounded placements, each placement as a rigid body and each component's mass as OpenUSD physics, for a simulator, for the whole design with its components only, else none with a warning; a jointed placement moved without capturing the move is written where its joints place it, with a warning; couplings?: joints|mimic, default joints: mimic writes each motion link as a mimic constraint on the driven joint, inside the articulation; follower_margin?: degrees (mm for a slider) a driven joint without limits may move past its driver's range; floating_base?: bool, default false: grounded placements are left free; physics_scene?: bool, default true; link_names?: occurrence|component; name?: the root prim's name); render_setup?: name (OpenUSD only, default none: the saved render setup whose image textures (base colour, roughness, metallic, and a normal map the file can show as the renderer does) a .usdz package holds on each body's mesh; a .usda or .usdc file is written without them, with a warning; and the optics it gives bodies, written as glass in every encoding: the index of refraction, and full transmission on the MaterialX OpenPBR shader); purpose?: interchange|distribution (OpenUSD only, default interchange: each body's exact shape beside its mesh, for another CAD program; distribution: meshes only, with the pictures shown on the model and a grey material on each body with no colour, for a viewer or a game engine); exact_brep?: bool (OpenUSD only, default true for interchange, false for distribution: each body's exact shape beside its mesh); a given images or exact_brep overrides the purpose's default; urdf, mjcf and sdf: expand_linked?: bool (default false: each linked component stays one welded block; true: the links, joints, motion links, joint dynamics and mass overrides of the designs linked components name are read through the folders you may use and put in the robot, every element named behind its placement path, a design that cannot be read, links back to one being expanded or is nested more than 8 levels deep staying welded with its reason in report; SDF: implies kinematics), pose?: current|reference (default current: the file's joints as the design has them now; reference: every joint at its zero moved into its limits; a URDF always has its joints at their zero, so it is the same file), stamp?: bool (STEP with SolidCraft's own writer only, default false: true adds the design's provenance stamp to the header's FILE_DESCRIPTION, for file.verify_export; the reply then holds stamp: {design, design_hash, provenance_head?, signer?, signer_fingerprint?, version}); sketch_curves?: bool or [sketches by name or id] (STEP and IGES with SolidCraft's own writers only, default false: true also writes the curves of every sketch the view shows, as file.export_step has it); sketch_curves_only?: bool (default false; true, with sketch_curves: the curves alone, without a body, so no bodies or visible_only); model_threads?: none|all|[thread or tapped hole feature names] (default none: the cosmetic threads named, or all of them, are written modelled into the file only, from a scratch copy of the design, which keeps them cosmetic; a thread that cannot be modelled stays cosmetic in the file with a warning; refused for json → modelled_threads: how many thread features were modelled in the copy, those on bodies `bodies` leaves out included: a thread does not always record its body); kinematics?: bool (sdf only, default false: true writes every link and joint of the assembly, limits and dynamics, in model.sdf instead of one link, each copy of a sub-assembly with joints of its own, each mesh once, the decals on their links, as File > Export SDF Model does; static then defaults to false; not with bodies) → report: {expanded, skipped, welded}: the joints that came out of expanded linked designs, the joints left out with their reasons, and the components held as one welded block"),
    // One command per format, so each File › Export item can have a key of its own; started
    // from a key or command search, the app opens the save picker (the mesh dialog for STL and
    // 3MF). Each takes `file.export`'s parameters for its format, without `format`.
    CommandSpec::new("file.export_step", "Export STEP", |s, p| explicit_export(s, p, crate::checked!("file.export_step", export_step)))
        .icon("export")
        .noundo()
        .contract(&EXPORT_STEP_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::file::ExportResult>)
        .params("path; bodies?: [names] (default: every body; a design with components then exports as a STEP assembly); visible_only?: bool (default false: true writes only the bodies the view shows, leaving hidden bodies out, and a design with components keeps the components of the bodies shown, unless structure is products; refused with bodies, and when no body is visible); structure?: products (one product per placed body under one assembly, without instance_suffix: false) or component (use the sole top-level occurrence as the root, with no root bodies, translation, rotation, bodies selection or body hidden under visible_only); both omit face names, named selections and PMI; face_names?: {body: {persistent_face_name: export_name}}; persistent_face_names?: bool (default false; true: every face not in face_names is named by its persistent name, the one model.faces lists); named_selections?: bool (default false; true: use saved face-only selections as names and write a flat STEP file, refusing missing faces or conflicting names); for other named-face exports, a design with components and several bodies lists the placed bodies for flat export; stamp?: bool (default false: the header as before; true: the design's provenance stamp as extra FILE_DESCRIPTION strings, solidcraft:design-hash=<hex> and the like, for file.verify_export, and stamp in the reply); sketch_curves?: bool or [sketches by name or id] (default false: no curves; true: also the curves of every sketch the view shows, beside the given bodies only of sketches placed with them; named sketches are written shown or not; each sketch is one GEOMETRIC_CURVE_SET with its name at its place in the assembly, without construction curves and points, exact but for the curves that warnings name with their deviation; a design without bodies then exports too); instance_suffix?: bool (default true: keep :1, :2 occurrence index suffixes in STEP assembly exports; false: omit the :n suffix to preserve clean base names); ap242_edition?: 1|3|4 (default 1: the edition of AP242 the file declares, for a receiver that asks for Edition 3 or 4; the model and PMI records are the same) → {path, bytes, format, ap242_edition?, warnings?, skipped?}: STEP, whatever the path's extension, but .stpx is refused: it names STEP as XML, which is not written"),
    CommandSpec::new("file.stl_to_step", "Convert STL to STEP", crate::checked!("file.stl_to_step", stl_to_step))
        .any_part()
        .icon("export")
        .noundo()
        .contract(&STL_TO_STEP_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::insert_mesh::StlToStepResult>)
        .params(concat!(
            "input: STL (.stl) file path; output: STEP (.step or .stp) file path; ",
            "units?: mm|cm|m|in|ft (default mm); ",
            "tolerance?: length expression (default 0.05 mm); ",
            "→ {input, path, bytes, format, converted_bodies}: converts the STL in a temporary design, leaving the open design unchanged",
        )),
    CommandSpec::new("file.export_stl", "Export STL", |s, p| explicit_export(s, p, crate::checked!("file.export_stl", export_stl)))
        .icon("mesh_export")
        .noundo()
        .contract(&EXPORT_STL_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::file::ExportResult>)
        .params(concat!(
            "path; ",
            "bodies?: [names] (default: every body; ",
            "visible_only?: bool (default false: true writes only the bodies the view shows, leaving hidden bodies out; refused with bodies, and when no body is visible); ",
            "quality?: standard|fine|finest (default standard); ",
            "chord?: mm, 0.001 to 1000 (instead of quality: the farthest a facet may stand off a curved face, the same for every body; coarser gives fewer triangles); ",
            "lay_on_print_faces?: bool (default false: as file.export); ",
            "ascii?: bool (default false: true writes ASCII STL); ",
            "solids?: body|face (default body; face, with ascii: true only: one named solid per B-rep face, as file.export) → {path, bytes, format, print_faces?, skipped?, warnings?}: STL (binary unless ascii), whatever the path's extension",
        )),
    CommandSpec::new("file.export_3mf", "Export 3MF", |s, p| explicit_export(s, p, crate::checked!("file.export_3mf", export_3mf)))
        .icon("mesh_export")
        .noundo()
        .contract(&EXPORT_3MF_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::file::ExportResult>)
        .params(concat!(
            "path; ",
            "bodies?: [names] (default: every body; ",
            "visible_only?: bool (default false: true writes only the bodies the view shows, leaving hidden bodies out; refused with bodies, and when no body is visible); ",
            "quality?: standard|fine|finest (default standard); ",
            "chord?: mm, 0.001 to 1000 (instead of quality: the farthest a facet may stand off a curved face, the same for every body; coarser gives fewer triangles); ",
            "objects?: body|component (as file.export); ",
            "lay_on_print_faces?: bool (default false: as file.export) → {path, bytes, format, print_faces?, skipped?, warnings?}: 3MF, whatever the path's extension",
        )),
    CommandSpec::new("file.export_obj", "Export OBJ", |s, p| explicit_export(s, p, crate::checked!("file.export_obj", export_obj_cmd)))
        .icon("export")
        .noundo()
        .contract(&EXPORT_OBJ_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::file::ExportResult>)
        .params(concat!(
            "path; ",
            "bodies?: [names] (default: every body; ",
            "visible_only?: bool (default false: true writes only the bodies the view shows, leaving hidden bodies out; refused with bodies, and when no body is visible); ",
            "quality?: standard|fine|finest (default standard); ",
            "chord?: mm, 0.001 to 1000 (instead of quality: the farthest a facet may stand off a curved face, the same for every body; coarser gives fewer triangles); → {path, bytes, format, files, skipped?, warnings?}: OBJ, with the colours of the bodies in a material library (`.mtl`) next to it",
        )),
    CommandSpec::new("file.export_urdf", "Export URDF", crate::checked!("file.export_urdf", export_urdf_cmd))
        .icon("export")
        .noundo()
        .contract(&EXPORT_URDF_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::file::UrdfExportResult>)
        .params(concat!(
            "path; ",
            "mesh_prefix? (before each mesh file name); place_meshes? (default false: the meshes next to the .urdf; true: where mesh_prefix points, its folder made); ",
            "effort? (default 1000), ",
            "velocity? (default 10): for joints with none saved; ",
            "quality?: standard|fine|finest (default standard: the link meshes, as file.export_stl); ",
            "chord?: mm, 0.001 to 1000 (instead of quality: the farthest a facet may stand off a curved face, the same for every body; coarser gives fewer triangles); ",
            "mimic? (default false; true: motion links as <mimic>); images?: bool (default false); ",
            "expand_linked?: bool (default false: each linked component is one welded link; true: the links, joints, <mimic> links, joint dynamics and mass overrides of the designs linked components name are read, through the folders you may use, and put in the robot, each element named behind its placement path such as Arm_Elbow; a design that cannot be read, links back to one being expanded or is nested more than 8 levels deep stays one welded link, with its reason in report); ",
            "pose?: current|reference (default current; a URDF has no starting pose, its joints are at their zero, so both give the same file) → {path, format, files, links, joints, warnings, report?: {expanded, skipped, welded} (with expand_linked or pose)}: the whole assembly as a robot, with STL meshes written next to it, or where mesh_prefix points with place_meshes; ",
            "docs/urdf.md",
        )),
    CommandSpec::new("file.export_urdf_options", "Export URDF with Options", crate::checked!("file.export_urdf_options", export_urdf_options_cmd))
        .icon("export")
        .noundo()
        .contract(&EXPORT_URDF_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::file::UrdfExportResult>)
        .params(concat!(
            "path; ",
            "mesh_prefix? (before each mesh file name); place_meshes? (default false: the meshes next to the .urdf; true: where mesh_prefix points, its folder made); ",
            "effort? (default 1000), ",
            "velocity? (default 10): for joints with none saved; ",
            "quality?: standard|fine|finest (default standard: the link meshes, as file.export_stl); ",
            "chord?: mm, 0.001 to 1000 (instead of quality: the farthest a facet may stand off a curved face, the same for every body; coarser gives fewer triangles); ",
            "mimic? (default false; true: motion links as <mimic>); images?: bool (default false); ",
            "expand_linked?: bool (default false: each linked component is one welded link; true: the links, joints, <mimic> links, joint dynamics and mass overrides of the designs linked components name are read, through the folders you may use, and put in the robot, each element named behind its placement path such as Arm_Elbow; a design that cannot be read, links back to one being expanded or is nested more than 8 levels deep stays one welded link, with its reason in report); ",
            "pose?: current|reference (default current; a URDF has no starting pose, its joints are at their zero, so both give the same file) → {path, format, files, links, joints, warnings, report?: {expanded, skipped, welded} (with expand_linked or pose)}: the whole assembly as a robot, with STL meshes written next to it, or where mesh_prefix points with place_meshes; ",
            "called from a script or MCP it exports as file.export_urdf does; in the app it opens the export's options (mesh prefix, limits, mimic, where the meshes go) first; docs/urdf.md",
        )),
    CommandSpec::new("file.export_sdf", "Export SDF Model", crate::checked!("file.export_sdf", export_sdf_cmd))
        .icon("export")
        .noundo()
        .contract(&EXPORT_SDF_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::file::SdfExportResult>)
        .params(concat!(
            "path: the model folder (made if missing; a `.sdf` ending is dropped); ",
            "name? (default: the folder's name); ",
            "static?: bool (default true; false gives the link the bodies' mass and inertia); ",
            "gravity?: bool (default true; false writes <gravity>false</gravity> on every link, so Gazebo does not pull them down; File > Export SDF Model asks, unticked by default); ",
            "mesh_uris?: relative|model|file|both (how model.sdf names its meshes and images; default relative: relative to model.sdf; model: model://<folder>/<file>, as Gazebo finds a model through its resource path; file: file:// and the model folder's full path, as RViz reads them; both: model.sdf with model:// and model_file_uris.sdf beside it with file://); ",
            "model_uris?: bool (older: true is mesh_uris: model, false relative; refused when it disagrees with mesh_uris); ",
            "simple_collisions?: bool (with kinematics; default false: each closed body collides as its mesh; true: each closed body whose collision shape is Automatic collides as the box, cylinder or sphere of least volume round it, fitted along its principal axes or the component's axes; a body given a shape keeps it); ",
            "bodies?: [names] (default: every body; ",
            "quality?: standard|fine|finest; ",
            "chord?: mm, 0.001 to 1000 (instead of quality: the farthest a facet may stand off a curved face, the same for every body; coarser gives fewer triangles); ",
            "kinematics?: bool (default false: one link; true, as File > Export SDF Model writes it: a link per placement and every joint of the assembly with its limits and dynamics, each copy of a sub-assembly with joints of its own, one STL per component and each mesh or image written once, each decal on every link of its component; static then defaults to false; not with bodies); ",
            "expand_linked?: bool (default false; true: the links, joints, joint dynamics and mass overrides of the designs linked components name are read, through the folders you may use, and put in the model, each element named behind its placement path; implies kinematics; motion links are not written, SDFormat 1.9 has none); ",
            "pose?: current|reference (with kinematics or expand_linked; default current: the links as the design has them now; reference: every joint at its zero moved into its limits; limits are written relative to the pose) → {path, format, name, files, bodies, decals, warnings, links?, joints?, report?}: a Gazebo model folder with model.config, model.sdf, meshes/ with an STL per body and an OBJ quad per shown decal, and textures/ with each decal's image, the visual's PBR albedo map;",
            "docs/sdf.md",
        )),
    CommandSpec::new("file.export_mjcf", "Export MJCF", crate::checked!("file.export_mjcf", export_mjcf_cmd))
        .icon("export")
        .noundo()
        .contract(&EXPORT_MJCF_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::file::MjcfExportResult>)
        .params(concat!(
            "path; ",
            "expand_linked?: bool (default false: each linked component is one welded body; true: the bodies, joints, motion-link equality constraints, joint dynamics and mass overrides of the designs linked components name are read, through the folders you may use, and put in the model, each element named behind its placement path; a design that cannot be read, links back to one being expanded or is nested more than 8 levels deep stays one welded body, with its reason in report); ",
            "pose?: current|reference (default current: each joint at its current value; reference: every joint at its zero moved into its limits, motion links applied) → {path, format, files, bodies, joints, equalities, warnings, report?: {expanded, skipped, welded} (with expand_linked or pose)}: ",
            "the whole assembly as a MuJoCo model, at its current joint values (or the reference pose), with STL meshes written next to it; ",
            "docs/mjcf.md",
        )),
    CommandSpec::new("file.save_mesh", "Save As Mesh", |s, p| explicit_export(s, p, crate::checked!("file.save_mesh", save_mesh)))
        .at("INSERT", "FILES")
        .icon("mesh_export")
        .noundo()
        .contract(&SAVE_MESH_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::save_mesh::SaveMeshResult>)
        .params(concat!(
            "path; ",
            "format?: stl|3mf|3mf-tagged (default from the extension, else stl; 3mf-tagged: docs/formats/3mf-face-tags.md); ",
            "bodies?: [names] (default: all); ",
            "ascii?: bool (STL); ",
            "slicer?: id or name from file.slicers, the program path it lists, or a program the user added under Custom… (send the saved file there, through the same steps as file.send_to_slicer: a slicer that has to be started first is waited for; may be deprecated later in favour of file.send_to_slicer or a Send to App workflow, kept for scripts); ",
            "single_instance?: bool (default true; see file.send_to_slicer); ",
            "quality?: standard|fine|finest (STL, OBJ and 3MF: how closely the mesh follows curved faces, a chord tolerance of 2e-4, 5e-5 or 1e-5 of each body's size; default standard); ",
            "objects?: body|component (3MF only: one object per body, the default, or one object for each placed component with two or more bodies, with those bodies as its parts, so a slicer loads them as one object with parts); ",
            "lay_on_print_faces?: bool (default false: each body with a print face (body.print_face) is saved laid on it; a file sent to `slicer` is laid on them whatever this says)",
        )),
    CommandSpec::new("file.send_to_slicer", "Send to Slicer", |s, p| explicit_export(s, p, send_to_slicer))
        .enabled(starts_programs)
        .at("INSERT", "FILES")
        .icon("mesh_export")
        .noundo()
        .params(concat!(
            "slicer: id or name from file.slicers, or a program the user added under Custom…; ",
            "bodies?: [names] (default: the selected bodies; in a 3MF, two or more bodies of one placed component are one object with parts, so the slicer keeps them where they are to each other, laid as one on the print face of its one body that has one); ",
            "objects?: component|body (3MF only; default component: as `bodies` says; body: each body an object of its own, laid on its own print face, so the slicer can arrange the bodies of one component apart); ",
            "wait?: block|return|no (default block: a slicer that drops a file at a cold start is started alone and the call waits up to 10 s for it to be ready, then sends; return: start it and answer {starting}; no: send now); ",
            "single_instance?: bool (default true: PrusaSlicer, SuperSlicer and Cura load the file in the window that is open; OrcaSlicer and Bambu Studio do it only with their own setting for one window on, and the reply's one_window_setting names that setting when it is off); ",
            "format?: 3mf|stl|3mf-tagged|step (default 3mf, in millimetres; a 3MF that can't be written goes as STL; step: the bodies as exact B-rep with their colours, which the slicer meshes itself, for slicers that read STEP); ",
            "name?: the file's name without extension, as the slicer shows it (default: the body's name when one body is sent, else the design's, and a code that tells designs and body selections apart; a given name is used as it is, so two sends under one name share one file; not used with copy_to, whose file is named the same way without the code; refused when it is blank, over 240 bytes, starts or ends with a space or a dot, holds / \\ : * ? \" < > | or a control character, or is a name Windows keeps for a device, such as CON or NUL); ",
            "copy_to?: a folder to keep the file in instead (made if missing): it is named after the design, or the body when one is sent, with the next free -v<N>, and the reply has `version` and `copy`; ",
            "copy_overwrite?: bool (default false; with copy_to: one file named after the design or the one body, replaced each time) → saves the bodies in this user's slicer folder and opens the file in the slicer. The file name stays the same for the same design and bodies, so sending again replaces it (use the slicer's Reload from disk); with copy_to the slicer opens the file in that folder instead",
        )),
    CommandSpec::new("file.send_to_app", "Send to App", |s, p| explicit_export(s, p, crate::checked!("file.send_to_app", send_to_app)))
        .enabled(starts_apps)
        .at("INSERT", "FILES")
        .icon("mesh_export")
        .noundo()
        .contract(&SEND_TO_APP_CONTRACT)
        .output(output_schema_for::<SendToAppResult>)
        .params(concat!(
            "target: id or name from file.apps (only an app the user added in Send to App can be started; no command adds one); ",
            "format?: 3mf|3mf-tagged|step|stl|sc (default: the app's own default; it must take it; sc: a copy of the whole design file, never the file you have open); ",
            "bodies?: [names] (default: the selected bodies; not read for sc); ",
            "name?: file name without extension, validated as for file.send_to_slicer (default: the design name and a distinguishing code; sc always adds a fresh -v<N>; not used with copy_to); ",
            "copy_to?: a folder to keep the file in instead (made if missing): it is named after the design with the next free -v<N> and is never replaced, and the reply has `version` and `copy`; ",
            "copy_overwrite?: bool (default false; with copy_to: one file named after the design, replaced each time); ",
            "wait?: milliseconds to wait for the app to end, 0 to 10000 (default 0) → saves the file in this user's send folder, starts the app with its argument template ({file}, {name}, {dir}, {format}; no shell) and answers {path, bytes, format, app, pid}; with wait, an app that ended has exited, exit_code and, when it did not end with 0, app_error",
        )),
    CommandSpec::new("file.apps", "Send to App Targets", crate::checked!("file.apps", list_apps))
        .icon("export")
        .noundo()
        .contract(&APPS_CONTRACT)
        .output(output_schema_for::<AppsResult>)
        .params("→ the apps the user added in Send to App: [{id, name, kind, program, args, formats, default_format, found}]; pass an id or a name as file.send_to_app's `target`"),
    CommandSpec::new("file.open_in_easyprint", "Open with EasyPrint", |s, p| explicit_export(s, p, easyprint::open_in_easyprint))
        .icon("mesh_export")
        .noundo()
        .params(concat!(
            "consent: bool (required: true only once the user has agreed to upload the model to Printables' servers; it stays there for 30 minutes and opening it needs a Printables sign-in); ",
            "bodies?: [names] (default: the selected bodies); ",
            "format?: 3mf|stl (default 3mf, in millimetres) → uploads the bodies to EasyPrint, Printables' slicer in the browser, and opens it in the browser. 100 MB at most. Works in the desktop app and the browser build; ",
            "the CLI has no way to upload yet",
        )),
    CommandSpec::new("file.slicers", "Installed Slicers", crate::checked!("file.slicers", slicers))
        .icon("export")
        .noundo()
        .contract(&SLICERS_CONTRACT)
        .output(output_schema_for::<SlicersResult>)
        .params("→ the slicers found on this machine: [{id, name, program, icon?}]; pass an id, a name or the program path as file.send_to_slicer's or file.save_mesh's `slicer`"),
    CommandSpec::new("file.import_cache_clear", "Clear Reused Imports", crate::checked!("file.import_cache_clear", clear_import_cache))
        .icon("delete")
        .noundo()
        .contract(&CLEAR_IMPORT_CACHE_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::file::ImportCacheClearResult>)
        .params("→ removed: number of local cached imports (and models kept for designs opened here) deleted; leaves open designs and remembered stand-up answers unchanged"),
];

const CLEAR_IMPORT_CACHE_CONTRACT: crate::schema::TypedContract<crate::schema::file::ImportCacheClearParams> = crate::schema::TypedContract::new();

static IMPORT_CACHE_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Keep this process's reused imports in `dir` instead of the per-user data folder. For test
/// harnesses of other crates, where `cfg!(test)` is false in the engine; the first call wins.
pub fn use_import_cache_dir(dir: std::path::PathBuf) {
    let _ = IMPORT_CACHE_DIR.set(dir);
}

pub(super) fn import_cache() -> Option<solidcraft_io::ImportCache> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    if let Some(dir) = IMPORT_CACHE_DIR.get() {
        return Some(solidcraft_io::ImportCache::new(dir.clone()));
    }
    if let Some(dir) = solidcraft_geom::env::var_os("IMPORT_CACHE_DIR").filter(|dir| !dir.is_empty()) {
        return Some(solidcraft_io::ImportCache::new(dir.into()));
    }
    if cfg!(test) {
        return Some(solidcraft_io::ImportCache::new(std::env::temp_dir().join(format!("solidcraft-test-imports-{}", std::process::id()))));
    }
    // The stable per-user data folder is adopted across app-id updates with the other data.
    crate::recovery::data_dir().map(|dir| solidcraft_io::ImportCache::new(dir.join("imports")))
}

/// Keep the STEP imports of the designs this process opens, once converted and checked, in its
/// import cache ([`import_cache`], [`solidcraft_io::ImportCache::step_store`]): a design that holds
/// a STEP file then opens without reading it again while its bytes, the import's settings, the
/// kernel and the evaluation source are the same, even when the file kept no model cache. For the
/// app and the CLI at start, after the kernel is chosen; `SOLIDCRAFT_NO_MODEL_CACHE` keeps none.
pub fn use_step_import_store() {
    let cache = import_cache().filter(|_| solidcraft_geom::env::var_os("NO_MODEL_CACHE").is_none());
    let store = cache.as_ref().and_then(solidcraft_io::ImportCache::step_store);
    #[cfg(not(target_arch = "wasm32"))]
    if store.is_some()
        && let Some(cache) = cache
    {
        // Drop dead earlier-build entries in `imports/` without blocking startup (#35637).
        let _ = std::thread::Builder::new().name("import-cache-prune".into()).spawn(move || {
            let _ = cache.prune_stale();
        });
    }
    solidcraft_kernel::set_import_store(store);
}

fn clear_import_cache(_: &mut Session, _: &Value) -> Result<Value> {
    let mut removed = 0;
    // The models kept for designs opened here go with the imports ([`OpenedEvaluation`]).
    for cache in import_cache().into_iter().flat_map(|cache| [cache.within(OPENED_DESIGNS), cache]) {
        removed += cache.clear().map_err(|e| EngineError::Other(e.to_string()))?;
    }
    Ok(json!({"removed": removed}))
}

/// Why `new_tab` is refused where there is one design and no tab strip.
const NEW_TAB_NEEDS_TABS: &str = "`new_tab` needs the desktop window, which has design tabs; this host holds one design";

fn new_doc(s: &mut Session, p: &Value) -> Result<Value> {
    // The desktop window opens the tab and takes the option off before this runs, so a design
    // that is not in a tab strip (a command line, a headless server) is the one that gets here.
    if p.get("new_tab").and_then(Value::as_bool) == Some(true) {
        return Err(bad("file.new", NEW_TAB_NEEDS_TABS));
    }
    let name = str_(p, "name").unwrap_or("Untitled");
    s.replace_design(Session::new(Document::new(name)));
    // A name given here is the user's own, so Save As keeps it (#4907); "Untitled" is none.
    s.user_named = !name.trim().is_empty() && name.trim() != DEFAULT_NAME;
    let reply = NewDesignResult { name: name.to_string(), document_id: Some(s.document_id.clone()), param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| bad("file.new", e.to_string()))
}

const REVERT_SAVED_CONTRACT: TypedContract<crate::schema::file::RevertSavedParams> = TypedContract::new();

/// File > Revert to Saved without the question (#16629): the design's file is read again through
/// [`open`], so a file only an importer plugin reads, a bad path and a missing file answer as
/// `doc.open` answers, and the design stays as it was when the file cannot be read.
fn revert_saved(s: &mut Session, _p: &Value) -> Result<Value> {
    let path = s.path.clone().ok_or_else(|| bad("file.revert_saved", "the design has no file to go back to yet; save it first"))?;
    let mut reply = open(s, &json!({"path": path, "read_only": s.read_only}))?;
    // `RevertedDesign`: the design read again has an id of its own, which the caller goes on with.
    if let Some(reply) = reply.as_object_mut() {
        reply.insert("document_id".into(), json!(s.document_id));
    }
    Ok(reply)
}

const OPEN_CONTRACT: TypedContract<crate::schema::file::OpenParams> = TypedContract::new();
const RECOVERY_LIST_CONTRACT: TypedContract<RecoveryListParams> = TypedContract::new();
const RECOVER_CONTRACT: TypedContract<RecoverParams> = TypedContract::new();
const RECOVERY_DISCARD_CONTRACT: TypedContract<RecoveryDiscardParams> = TypedContract::new();
const NEW_DESIGN_CONTRACT: TypedContract<NewDesignParams> = TypedContract::new();
const EXPORT_CONTRACT: crate::schema::TypedContract<crate::schema::file::ExportParams> = crate::schema::TypedContract::new();
const SAVE_CONTRACT: TypedContract<SaveParams> = TypedContract::new();
const SAVE_AS_CONTRACT: TypedContract<SaveAsParams> = TypedContract::new();
const PACKAGE_CONTRACT: TypedContract<PackageParams> = TypedContract::new();
const SAVE_ALL_CONTRACT: TypedContract<SaveAllParams> = TypedContract::new();
const VERIFY_CONTRACT: TypedContract<VerifyParams> = TypedContract::new();
const GPG_KEYS_CONTRACT: TypedContract<GpgKeysParams> = TypedContract::new();
const EXPORT_STEP_CONTRACT: crate::schema::TypedContract<crate::schema::file::ExportStepParams> = crate::schema::TypedContract::new();
const EXPORT_STL_CONTRACT: crate::schema::TypedContract<crate::schema::file::ExportStlParams> = crate::schema::TypedContract::new();
const EXPORT_3MF_CONTRACT: crate::schema::TypedContract<crate::schema::file::Export3mfParams> = crate::schema::TypedContract::new();
const EXPORT_OBJ_CONTRACT: crate::schema::TypedContract<crate::schema::file::ExportMeshParams> = crate::schema::TypedContract::new();
const SLICERS_CONTRACT: TypedContract<SlicersParams> = TypedContract::new();
const SEND_TO_APP_CONTRACT: TypedContract<SendToAppParams> = TypedContract::new();
const APPS_CONTRACT: TypedContract<AppsParams> = TypedContract::new();
const EXPORT_URDF_CONTRACT: crate::schema::TypedContract<crate::schema::file::ExportUrdfParams> = crate::schema::TypedContract::new();
const EXPORT_SDF_CONTRACT: crate::schema::TypedContract<crate::schema::file::ExportSdfParams> = crate::schema::TypedContract::new();
const EXPORT_MJCF_CONTRACT: crate::schema::TypedContract<crate::schema::file::ExportMjcfParams> = crate::schema::TypedContract::new();
const SAVE_MESH_CONTRACT: crate::schema::TypedContract<crate::schema::save_mesh::SaveMeshParams> = crate::schema::TypedContract::new();

fn path_arg<'a>(p: &'a Value, cmd: &str) -> Result<&'a str> {
    str_(p, "path").filter(|x| usable_path(x)).ok_or_else(|| bad(cmd, "`path` is required"))
}

/// Refuses a STEP export to a `.stpx` path: that ending names STEP's XML encoding (ISO 10303-28),
/// and SolidCraft writes the text one (Part 21), which the name would misdescribe (#37706).
fn refuse_step_xml_path(path: &str, cmd: &str) -> Result<()> {
    if std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("stpx")) {
        return Err(bad(cmd, "`.stpx` is for STEP written as XML, which SolidCraft does not write yet: name the file `.step` or `.stp`"));
    }
    Ok(())
}

/// Whether `path` is one a command takes: not blank, under 4096 bytes.
pub(crate) fn usable_path(path: &str) -> bool {
    !path.trim().is_empty() && path.len() < 4096
}

/// What `up` says when it is not `z` or `y`.
pub(crate) const UP_MESSAGE: &str = "`up` must be \"z\" (the file's axes are kept) or \"y\" (the file has Y up: its Y becomes Z)";
/// What `names` says when it is not one of its words.
pub(crate) const NAMES_MESSAGE: &str = "`names` must be \"auto\", \"solid\", \"product\" or \"instance\"";

/// `up` as a file is read with it: `Some(true)` for `y`, `Some(false)` for `z` (any case, spaces
/// around it ignored), `None` for anything else.
pub(crate) fn up_form(v: &Value) -> Option<bool> {
    match v.as_str().map(|u| u.trim().to_ascii_lowercase()).as_deref() {
        Some("z") => Some(false),
        Some("y") => Some(true),
        _ => None,
    }
}

/// `names` as a STEP or IGES file is read with it, `None` for anything that is not a word of it.
pub(crate) fn names_form(v: &Value) -> Option<solidcraft_io::StepNames> {
    v.as_str().and_then(solidcraft_io::StepNames::parse)
}

/// What `reader` says when it is neither reader, as `step_options` and the command schemas have it.
pub(crate) const READER_MESSAGE: &str =
    "`reader` must be \"solidcraft\" (SolidCraft's own STEP and IGES readers) or \"cadmpeg\" (cadmpeg's model read into records)";

/// What `geometry` says when it is neither choice, as `usd_geometry` and the command schemas have it.
pub(crate) const GEOMETRY_MESSAGE: &str =
    "`geometry` must be \"meshes\" (the file's meshes, as mesh bodies) or \"exact\" (its exact B-rep where it has one, as an Import feature)";

/// `geometry` for an OpenUSD file: `meshes` (the default, its meshes as mesh bodies) or `exact`
/// (its B-reps as B-rep bodies and only its other meshes as mesh bodies). Any other file is
/// refused it.
fn usd_geometry(p: &Value, path: &str, cmd: &str) -> Result<solidcraft_io::UsdGeometry> {
    match p.get("geometry") {
        None | Some(Value::Null) => Ok(solidcraft_io::UsdGeometry::default()),
        Some(_) if !formats::takes(path, "geometry") => Err(bad(cmd, "`geometry` applies to OpenUSD files only")),
        Some(v) => v.as_str().and_then(solidcraft_io::UsdGeometry::parse).ok_or_else(|| bad(cmd, GEOMETRY_MESSAGE)),
    }
}

/// How a STEP or IGES file comes in beyond its path: which way is up in the file, and what its
/// bodies are named after.
#[derive(Clone)]
pub(super) struct StepOptions {
    /// `up: "y"`: the file has Y up, so the bodies it brings are turned a quarter turn about X
    /// (Y becomes Z), as the app's "Stand it up" offer does. `z` (the default) keeps the file's axes.
    y_up: bool,
    names: solidcraft_io::StepNames,
    /// `folder: true`: an import that brings more than one item gets a `Group #N` history folder
    /// (`import_folder`). `false` (the default) makes none, as before the option.
    folder: bool,
    /// A FreeCAD file's feature history is rebuilt as features (else only its solids come in).
    history: bool,
    /// `flatten: true` (`file.insert_step` only): every solid a body of the import's component,
    /// with no components below it and no joints (`import::Tree::StepFlat`), and bodies named
    /// after their part where the file gives them a placeholder. `false` (the default) keeps the
    /// file's assembly structure.
    flatten: bool,
    /// `reader: "cadmpeg"`: the file is read by cadmpeg into records, a STEP or IGES file by
    /// cadmpeg's STEP or IGES decoder and a FreeCAD or Rhino file's solids straight from cadmpeg's
    /// model; `solidcraft` (the default) is SolidCraft's own STEP or IGES reader (for FreeCAD and
    /// Rhino, of the STEP that cadmpeg's writer restates them as).
    reader: solidcraft_io::StepReader,
    /// `body_index`: read only this zero-based body occurrence of a STEP file (SolidCraft reader).
    body_index: Option<usize>,
    /// Write each leaf product and each assembly node as its own `.sc` under `split_folder`.
    split_to_files: bool,
    /// Destination folder for `split_to_files` (default: the STEP file's directory).
    split_folder: Option<String>,
    /// Optional stem for a single-part split (from `name`).
    split_name: Option<String>,
    /// With `split_to_files`: `component.insert_design` of each child and of the top assembly
    /// keeps the linked design's components (`structure: true`). Default true when splitting.
    structure: bool,
    /// Seed each imported component with the product metadata the file gives it (split only;
    /// ordinary import leaves the design's and components' metadata alone).
    seed_metadata: bool,
    /// `pmi: true`: the STEP file's semantic PMI comes in as model annotations
    /// (`annotation::add_step_pmi`). SolidCraft's own reader only.
    pmi: bool,
}

fn step_options(p: &Value, cmd: &str) -> Result<StepOptions> {
    let y_up = match p.get("up") {
        None | Some(Value::Null) => false,
        Some(v) => up_form(v).ok_or_else(|| bad(cmd, UP_MESSAGE))?,
    };
    let names = match p.get("names") {
        None | Some(Value::Null) => solidcraft_io::StepNames::default(),
        Some(v) => names_form(v).ok_or_else(|| bad(cmd, NAMES_MESSAGE))?,
    };
    let folder = match p.get("folder") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(folder)) => *folder,
        Some(_) => {
            return Err(bad(
                cmd,
                "`folder` must be true (an import that brings more than one item goes into a `Group #N` history folder) or false (no folder)",
            ));
        }
    };

    let history = match p.get("history") {
        None | Some(Value::Null) => true,
        Some(v) => match v.as_str().map(|h| h.trim().to_ascii_lowercase()).as_deref() {
            Some("features") => true,
            Some("solids") => false,
            _ => {
                return Err(bad(
                    cmd,
                    "`history` must be \"features\" (a FreeCAD file's sketches and features are rebuilt) or \"solids\" (only its solids)",
                ));
            }
        },
    };
    let reader = match p.get("reader") {
        None | Some(Value::Null) => solidcraft_io::StepReader::default(),
        Some(v) => v.as_str().and_then(solidcraft_io::StepReader::parse).ok_or_else(|| bad(cmd, READER_MESSAGE))?,
    };
    let body_index = match p.get("body_index") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(cmd, BODY_INDEX_NUMBER_MESSAGE))?),
    };
    let pmi = match p.get("pmi") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(pmi)) => *pmi,
        Some(_) => return Err(bad(cmd, crate::schema::insert_step::PMI_MESSAGE)),
    };
    if pmi && reader != solidcraft_io::StepReader::SolidCraft {
        return Err(bad(cmd, "`pmi` is read by SolidCraft's own STEP reader: leave `reader` out or set it to solidcraft"));
    }
    Ok(StepOptions {
        y_up,
        names,
        folder,
        history,
        flatten: false,
        reader,
        body_index,
        split_to_files: false,
        split_folder: None,
        split_name: None,
        structure: false,
        seed_metadata: false,
        pmi,
    })
}

const BODY_INDEX_NUMBER_MESSAGE: &str = "`body_index` must be a whole number, 0 or more";
const BODY_INDEX_FILE_MESSAGE: &str = "`body_index` selects a body of a STEP file read by SolidCraft's own reader";

/// The selection of a staged read of a raw STEP file, checked as the open or insert will check it.
pub fn staged_step_body_index(p: &Value, cmd: &str) -> Result<Option<usize>> {
    Ok(step_options(p, cmd)?.body_index)
}

fn check_step_body_index(path: &str, options: &StepOptions, cmd: &str) -> Result<()> {
    if options.body_index.is_some() && !options.reader.supports_body_selection(path) {
        return Err(bad(cmd, BODY_INDEX_FILE_MESSAGE));
    }
    Ok(())
}

/// The warning, logged, for a STEP file that may need more memory than the machine can spare,
/// before it is read (#15588). The file is opened all the same: a valid file is never refused.
fn memory_warning(path: &str) -> Option<String> {
    let size = solidcraft_io::vfs::len(path).ok()?;
    solidcraft_io::limits::memory_warning(path, size)
}

/// [`memory_warning`] for a packed STEP file, whose size on disk says little of the text in it.
fn packed_memory_warning(path: &str, bytes: &[u8]) -> Option<String> {
    solidcraft_io::is_step_file_path(path).then(|| solidcraft_io::limits::packed_memory_warning(path, bytes)).flatten()
}

/// Put a [`memory_warning`] first in a reply's `warnings`.
fn with_memory_warning(mut reply: Value, warning: Option<String>) -> Value {
    if let Some(warning) = warning {
        match reply.get_mut("warnings").and_then(Value::as_array_mut) {
            Some(warnings) => warnings.insert(0, json!(warning)),
            None => reply["warnings"] = json!([warning]),
        }
    }
    reply
}

/// Which way is up in a STEP or IGES file, from the program its header names: `("y", name)` for
/// an exporter whose files have Y up, `("z", name)` for SolidCraft's own (its STEP and IGES exports both name it), else `None`. Only
/// SolidWorks is listed as Y up: its STEP and IGES writers are well known to keep that program's
/// Y-up front view, and its name is in FILE_NAME (originating system, preprocessor version) and
/// often FILE_DESCRIPTION. Programs we aren't sure of stay unknown, so the file is only offered.
fn exporter_up(import: &solidcraft_kernel::StepImport) -> Option<(&'static str, &'static str)> {
    if import.system.trim().starts_with("SolidCraft") {
        return Some(("z", "SolidCraft"));
    }
    solidcraft_io::written_by_solidworks(import).then_some(("y", "SolidWorks"))
}

/// A quarter turn about X through the origin: a file's Y up becomes Z up.
pub(super) fn quarter_turn_x() -> solidcraft_doc::Mat {
    solidcraft_doc::rigid(solidcraft_values::Vec3::ZERO, solidcraft_values::Vec3::ZERO, solidcraft_values::Vec3::X, std::f64::consts::FRAC_PI_2)
}

/// The design state a rebuilt-history insert may change: the document, its evaluated model, and
/// the counters and editor state that go with them. When the insert fails they are put back, so
/// the file's solids import into the design exactly as it was.
struct DesignSnapshot {
    doc: std::sync::Arc<Document>,
    model: solidcraft_doc::Model,
    revision: u64,
    evaluations: usize,
    active_sketch: Option<u64>,
    sketching_view: Option<u64>,
}

impl DesignSnapshot {
    fn of(s: &Session) -> Self {
        Self {
            doc: s.doc.clone(),
            model: s.model.clone(),
            revision: s.revision,
            evaluations: s.evaluations,
            active_sketch: s.active_sketch,
            sketching_view: s.sketching_view,
        }
    }

    fn restore(self, s: &mut Session) {
        s.doc = self.doc;
        s.model = self.model;
        s.revision = self.revision;
        s.evaluations = self.evaluations;
        s.active_sketch = self.active_sketch;
        s.sketching_view = self.sketching_view;
    }
}

/// Add an Import feature for a STEP file to the session's design, in a new component named
/// after the file (#1386).
///
/// While the profiler records, the reply's `profile` is the import's share of it (reading,
/// building the solids in the kernel, placing, meshing and evaluating them), as
/// `diagnostics.profile` reports it.
pub(super) fn add_step(s: &mut Session, path: &str, name: Option<&str>, options: &StepOptions, keep_link: bool) -> Result<Value> {
    let profiled = solidcraft_profile::enabled().then(solidcraft_profile::mark);
    let keep_link = keep_link && !cfg!(target_arch = "wasm32") && super::component_link::is_step_source(path);
    let warning = memory_warning(path);
    let bytes =
        solidcraft_io::limits::read(path, solidcraft_io::limits::Kind::Step).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(path, &e)))?;
    let warning = warning.or_else(|| packed_memory_warning(path, &bytes));
    let mut file_names = None;
    let reply = add_step_bytes(s, path, name, options, &bytes, profiled, &mut file_names)?;
    // STEP XML has no link, and neither has a packed file under a plain name: links hold plain files only.
    if keep_link && !solidcraft_io::step_xml::is_xml(&bytes) && !solidcraft_io::step_package::is_packed(&bytes) {
        let (Some(component), Some(feature)) = (reply["component"].as_u64(), reply["feature"].as_u64()) else {
            return Err(EngineError::Other(format!("{path}: the import has no component to link")));
        };
        let names = match options.names {
            solidcraft_io::StepNames::Auto => "auto",
            solidcraft_io::StepNames::Solid => "solid",
            solidcraft_io::StepNames::Product => "product",
            solidcraft_io::StepNames::Instance => "instance",
        };
        let source_names = file_names.or_else(|| s.doc.feature(feature).map(|f| f.body_names.clone())).unwrap_or_default();
        s.doc_mut().links.insert(
            component,
            solidcraft_doc::DesignLink {
                path: super::design_link::absolute(std::path::Path::new(path)).to_string_lossy().into_owned(),
                feature,
                source_names,
                step_names: Some(names.into()),
                file_sha256: Some(solidcraft_doc::DesignLink::file_digest(&bytes)),
                ..Default::default()
            },
        );
    }
    Ok(with_memory_warning(reply, warning))
}

/// Add a STEP, IGES or native CAD file's `bytes`. A FreeCAD file's sketches and features come in
/// when they can all be rebuilt and build what the file holds; else its solids, saying why. XML is
/// told by its bytes, whatever the file is called.
/// `file_names` is set to the names a link finds the bodies by, where they are not the bodies'
/// names ([`super::component_link::file_names`]).
fn add_step_bytes(
    s: &mut Session,
    path: &str,
    name: Option<&str>,
    options: &StepOptions,
    bytes: &[u8],
    profiled: Option<solidcraft_profile::Mark>,
    file_names: &mut Option<Vec<String>>,
) -> Result<Value> {
    if solidcraft_io::step_xml::is_xml(bytes) {
        return step_xml::add(s, path, name, options, bytes, profiled);
    }
    let mut not_rebuilt = None;
    if options.history && solidcraft_io::is_freecad_path(path) {
        match solidcraft_io::native_cad_design(bytes, path) {
            // Inserting the rebuilt design can still fail: the target design may be at its
            // feature limit, or a rebuilt feature may not build beside what it holds. The
            // file's solids then come in as before, with the reason, and the design stays as
            // it was (the attempt is put back).
            Ok(design) => {
                let before = DesignSnapshot::of(s);
                match add_rebuilt(s, path, name, options, &design, bytes) {
                    Ok(out) => return Ok(out),
                    Err(e) => {
                        before.restore(s);
                        not_rebuilt = Some(format!("the feature history was not rebuilt, so the file's solids were imported instead: {e}"));
                    }
                }
            }
            Err(why) => not_rebuilt = Some(format!("the feature history was not rebuilt, so the file's solids were imported instead: {why}")),
        }
    }
    let mut sf = match solidcraft_io::step_import_feature_selection(
        bytes,
        path,
        options.names,
        options.reader,
        options.body_index,
        solidcraft_kernel::StepReadAs::NEW,
    ) {
        Ok(sf) => sf,
        // A FreeCAD file with no solid or surface to import, only sketches (#26882).
        Err(e) => match solidcraft_io::is_freecad_path(path).then(|| solidcraft_io::native_cad_shapeless_sketches(bytes, path)).flatten() {
            Some(sketches) => return add_sketches_alone(s, path, name, options, sketches, bytes),
            None => return Err(EngineError::Other(format!("{path}: {e}"))),
        },
    };
    let freecad_history = not_rebuilt.is_some();
    sf.warnings.splice(0..0, not_rebuilt);
    *file_names = super::component_link::file_names(&sf.import, options.names, options.flatten);
    let mut reply = add_read_step(s, path, name, options, sf, bytes, profiled)?;
    if freecad_history {
        add_freecad_sketches(s, path, bytes, &mut reply);
    }
    Ok(reply)
}

/// A FreeCAD file whose history was not rebuilt: its sketches come in beside its solids, in the
/// import's component, as the rebuild makes them (editable, on their planes, with the
/// constraints that keep their geometry) → `history: "sketches"` and their ids in
/// `features_added`. What cannot come in is a warning; if adding them fails, the design keeps
/// the solids alone.
fn add_freecad_sketches(s: &mut Session, path: &str, bytes: &[u8], reply: &mut Value) {
    let Some(component) = reply["component"].as_u64() else { return };
    let warnings = match solidcraft_io::native_cad_sketches(bytes, path) {
        Err(why) => vec![format!("the file's sketches were not imported: {why}")],
        Ok(design) => {
            let before = DesignSnapshot::of(s);
            match import::add_design_in(s, &design, component) {
                Ok(ids) => {
                    reply["history"] = json!("sketches");
                    reply["features_added"] = json!(ids);
                    design.warnings
                }
                Err(e) => {
                    before.restore(s);
                    vec![format!("the file's sketches were not imported: {e}")]
                }
            }
        }
    };
    if let Some(list) = reply["warnings"].as_array_mut() {
        list.extend(warnings.into_iter().map(Value::from));
    }
}

fn add_read_step(
    s: &mut Session,
    path: &str,
    name: Option<&str>,
    options: &StepOptions,
    sf: solidcraft_io::StepFeature,
    bytes: &[u8],
    profiled: Option<solidcraft_profile::Mark>,
) -> Result<Value> {
    // The evaluator already certifies the STEP payload with SHA-256. Reuse that digest only
    // when it is exactly the source bytes (IGES conversion and legacy encodings differ).
    let unchanged = matches!(&sf.kind, solidcraft_doc::FeatureKind::Import { step, .. } if step.as_bytes() == bytes);
    let fname = name.filter(|n| !n.trim().is_empty()).unwrap_or(&sf.name).to_string();
    let cname = import::component_name(path, name);
    let (body_names, tree) = if options.flatten {
        (solidcraft_io::flat_body_names(&sf.import, &sf.body_names), import::Tree::StepFlat(&sf.import))
    } else {
        (sf.body_names, import::Tree::Step(&sf.import))
    };
    // The file's layers, by body, become folders.
    let layers: Vec<Option<String>> = sf.import.bodies.iter().map(|b| b.layer.clone()).collect();
    let surface_bodies = surfaced_bodies(&sf.import, &body_names);
    // And the physical materials it states become theirs.
    let materials: Vec<Option<solidcraft_kernel::FileMaterial>> = sf.import.bodies.iter().map(|b| b.material.clone()).collect();
    // With `pmi`, the STEP text its records are read from and the names the bodies are given.
    let pmi_source = match &sf.kind {
        solidcraft_doc::FeatureKind::Import { step, .. } if options.pmi => Some((step.clone(), body_names.clone())),
        _ => None,
    };
    let (id, placed) =
        import::add_in_component(s, sf.kind, &fname, body_names, &sf.invisible, &layers, &materials, &cname, tree, options.seed_metadata)?;
    let content_sha256 = unchanged
        .then(|| {
            s.model.state().bodies.iter().filter(|b| b.feature == id).find_map(|b| {
                b.body.face_sources()?.iter().flatten().find_map(|source| match source {
                    solidcraft_kernel::FaceSource::Imported { payload_sha256: Some(digest), producer: Some(producer), .. } if *producer == id => {
                        Some(digest.clone())
                    }
                    _ => None,
                })
            })
        })
        .flatten()
        .unwrap_or_else(|| {
            use sha2::{Digest, Sha256};
            format!("{:x}", Sha256::digest(bytes))
        });
    // Y up: the import's component is turned a quarter turn about X (Y becomes Z), so an
    // assembly's parts and instances turn together.
    let turned = if options.y_up { turn_up(s, &placed)? } else { None };
    let created = created_bodies(s, id);
    let pmi = pmi_source.map(|(text, names)| {
        let became = became_bodies(s, id, &created, &names, sf.import.bodies.len());
        super::annotation::add_step_pmi(s, &text, &sf.import, id, &became)
    });
    let folder = if options.folder { import_folder(s, id, &placed)? } else { None };
    let fname = s.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
    let known = exporter_up(&sf.import);
    let reply = StepInserted {
        path: path.to_string(),
        feature: id,
        name: fname,
        bodies: created.clone(),
        created_bodies: created,
        warnings: sf.warnings,
        history: None,
        features_added: None,
        system: sf.import.system.clone(),
        content_sha256,
        exporter: known.map(|(_, exporter)| exporter.to_string()),
        exporter_up: known.map(|(up, _)| up.to_string()),
        component: placed.component,
        component_name: placed.name.clone(),
        occurrence: placed.occurrence,
        subcomponents: (placed.components > 0).then_some(placed.components),
        rigid_members: placed.rigid_group.map(|(_, members)| members),
        stand_up: turned,
        group: folder,
        transform: None,
        envelope: None,
        profile: profiled.map(|mark| crate::schema::diagnostics::ProfileReport::new(&mark.report(), 20)),
        param_warnings: Vec::new(),
        split_root: None,
        split_files: None,
        surface_bodies,
        representations: sf.import.representations.iter().map(Into::into).collect(),
        step_import: matches!(options.reader, solidcraft_io::StepReader::SolidCraft).then(|| StepImportHeader {
            file_name: sf.import.file_name.clone(),
            time_stamp: sf.import.time_stamp.clone(),
            authors: sf.import.authors.clone(),
            organizations: sf.import.organizations.clone(),
            authorization: sf.import.authorization.clone(),
            schema: sf.import.schema.clone(),
            originating_system: sf.import.system.clone(),
            preprocessor_version: sf.import.preprocessor.clone(),
            description: sf.import.description.clone(),
        }),
        pmi,
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(format!("{path}: {e}")))
}

/// The bodies of `import` that came in as open surfaces because no closed solid could be made of
/// them, each named as `names` names the import's bodies (by index), with the reason the import
/// gives.
fn surfaced_bodies(import: &solidcraft_kernel::StepImport, names: &[String]) -> Vec<SurfaceBody> {
    import
        .bodies
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            let why = b.refused.as_ref()?;
            Some(SurfaceBody { name: names.get(i).cloned().unwrap_or_else(|| b.name.clone()), reason: Some(why.clone()) })
        })
        .collect()
}

/// An assembly's import (one whose parts its rigid group holds) goes into a history folder of
/// its own, named `Group #N`, holding its Import feature, so it stands apart from the features
/// before and after it. The folder sits in the folder the feature was put in, if any. Returns the
/// folder.
fn import_folder(s: &mut Session, feature: u64, placed: &import::Placed) -> Result<Option<solidcraft_doc::ids::ObjectId>> {
    if placed.rigid_group.is_none() {
        return Ok(None);
    }
    let parent = s.doc.timeline_groups.iter().find(|folder| folder.features.contains(&feature)).map(|folder| folder.id);
    let name = next_group_name(&s.doc);
    super::edit::new_folder(s, &name, vec![feature], Vec::new(), parent, "file.insert_step").map(Some)
}

/// The first `Group #N` no history folder is named yet.
fn next_group_name(doc: &Document) -> String {
    let taken = |name: &str| doc.timeline_groups.iter().any(|folder| folder.name == name);
    (1..=doc.timeline_groups.len() + 1).map(|n| format!("Group #{n}")).find(|name| !taken(name)).unwrap_or_else(|| "Group".into())
}

/// The options of a STEP `doc.open` that change the imported design, as the import cache keys
/// them ([`solidcraft_io::ImportCache::key`]).
fn import_key_options(options: &StepOptions) -> Value {
    let mut key =
        json!({"y_up": options.y_up, "names": format!("{:?}", options.names), "folder": options.folder, "reader": format!("{:?}", options.reader)});
    if let Some(index) = options.body_index {
        key["body_index"] = json!(index);
    }
    if !solidcraft_kernel::heals_tolerance_defects() {
        key["tolerance_heal"] = json!(false);
    }
    // The file's PMI comes in as annotations of the opened design. Named only when asked for, so
    // the keys of opens without it stay as they were.
    if options.pmi {
        key["pmi"] = json!(true);
    }
    key
}

/// Cache only a fresh open, never a live design, insert, or later edit. Read the source once:
/// the bytes hashed here are exactly the bytes imported on a miss.
fn open_step(
    path: &str,
    p: &Value,
    cache: Option<&solidcraft_io::ImportCache>,
    validation: solidcraft_kernel::Validation,
) -> Result<(Session, Value)> {
    let profiled = solidcraft_profile::enabled().then(solidcraft_profile::mark);
    let options = step_options(p, "doc.open")?;
    check_step_body_index(path, &options, "doc.open")?;
    let reuse = match p.get("reuse_import") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(reuse)) => *reuse,
        _ => return Err(bad("doc.open", "`reuse_import` must be a boolean")),
    };
    let cache = cache.filter(|_| reuse && !solidcraft_io::is_native_cad_path(path) && solidcraft_geom::env::var_os("NO_MODEL_CACHE").is_none());
    let warning = memory_warning(path);
    let bytes =
        solidcraft_io::limits::read(path, solidcraft_io::limits::Kind::Step).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(path, &e)))?;
    let warning = warning.or_else(|| packed_memory_warning(path, &bytes));
    // STEP XML is its part files too, which the cache does not know of.
    let cache = cache.filter(|_| !solidcraft_io::step_xml::is_xml(&bytes));
    // Every `doc.open` option that changes the imported design is in the key: a reused import is
    // the one this open asks for. The tolerance heal preference too, named only when it is off
    // (the default on keeps the keys written before it).
    let key = solidcraft_io::ImportCache::key(&bytes, path, &import_key_options(&options));
    let stem = import::file_stem_name(std::path::Path::new(path)).unwrap_or_else(|| "Untitled".into());
    if let Some((doc, saved, mut reply)) = cache.and_then(|cache| cache.read(&key)) {
        // The cache holds an import template. A fresh session owns its tracking
        // identity without changing the cached authored design.
        let mut fresh = Session::opened_validating(doc, Some(&saved), validation);
        // An import is still an unsaved design, with the same dirty state as a cold import.
        fresh.saved = std::sync::Arc::new(Document::new(&stem));
        reply["path"] = json!(path);
        reply["import_reused"] = json!(true);
        // A cached reply's timings belong to its original import, not this open.
        if let Some(reply) = reply.as_object_mut() {
            reply.remove("profile");
        }
        if let Some(mark) = profiled {
            let report = crate::schema::diagnostics::ProfileReport::new(&mark.report(), 20);
            reply["profile"] = serde_json::to_value(report).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        }
        return Ok((fresh, with_memory_warning(reply, warning)));
    }
    let mut fresh = Session::new(Document::new(&stem));
    fresh.set_validation(validation);
    let mut reply = add_step_bytes(&mut fresh, path, None, &options, &bytes, profiled, &mut None)?;
    reply["import_reused"] = json!(false);
    if let Some(cache) = cache
        && let Some((saved, pending)) = saved_geometry_now(&fresh, &fresh.doc)
    {
        write_import_cache(cache, key, &fresh.doc, saved, pending, &reply);
    }
    // After the cache is written: the warning is this machine's, made again on every open.
    Ok((fresh, with_memory_warning(reply, warning)))
}

/// Cache an opened import. While the kernel's check of its parts runs on (after the design shows),
/// the write waits for it on a thread of its own, so the cached import says what the check found
/// ([`solidcraft_io::ImportCache::write_after`]).
pub(super) fn write_import_cache(
    cache: &solidcraft_io::ImportCache,
    key: String,
    doc: &Document,
    saved: solidcraft_doc::SavedModel,
    pending: solidcraft_doc::PendingChecks,
    reply: &Value,
) {
    if pending.is_empty() {
        if let Err(e) = cache.write(&key, doc, &saved, reply) {
            log::info!("import was not cached: {e}");
        }
        return;
    }
    cache.write_after(key, doc.clone(), saved, reply.clone(), move |saved| pending.settle(saved));
}

/// Add a FreeCAD file's rebuilt history (`design`) in a new component named after the file.
fn add_rebuilt(
    s: &mut Session,
    path: &str,
    name: Option<&str>,
    options: &StepOptions,
    design: &solidcraft_io::NativeDesign,
    bytes: &[u8],
) -> Result<Value> {
    let cname = import::component_name(path, name);
    let (ids, placed) = import::add_design(s, design, &cname)?;
    let turned = if options.y_up { turn_up(s, &placed)? } else { None };
    let created: Vec<String> = s.model.state().bodies.iter().filter(|b| ids.contains(&b.feature)).map(|b| b.name.clone()).collect();
    let feature = *ids.first().ok_or_else(|| EngineError::Other(format!("{path}: the rebuilt history made no feature")))?;
    // `name` is the feature's, as `feature` gives it; the component's is `component_name`.
    let name = s.doc.feature(feature).map(|f| f.name.clone()).unwrap_or_default();
    let reply = StepInserted {
        path: path.to_string(),
        feature,
        name,
        bodies: created.clone(),
        created_bodies: created,
        warnings: design.warnings.clone(),
        history: Some("features".to_string()),
        features_added: Some(ids),
        // A rebuilt history has no restated STEP header to take it from: name the program the
        // file was read from.
        system: "FreeCAD".to_string(),
        content_sha256: {
            use sha2::{Digest, Sha256};
            format!("{:x}", Sha256::digest(bytes))
        },
        exporter: None,
        exporter_up: None,
        component: placed.component,
        component_name: placed.name.clone(),
        occurrence: placed.occurrence,
        subcomponents: None,
        rigid_members: None,
        stand_up: turned,
        group: None,
        transform: None,
        envelope: None,
        profile: None,
        param_warnings: Vec::new(),
        split_root: None,
        split_files: None,
        surface_bodies: Vec::new(),
        representations: Vec::new(),
        step_import: None,
        pmi: None,
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(format!("{path}: {e}")))
}

/// A FreeCAD file with no solid or surface to import, only sketches (#26882): with the history
/// asked for, its sketches (`sketches`, or why none can be read) come in alone, editable, in a new
/// component named after the file, as [`add_freecad_sketches`] brings them beside a file's solids
/// → `history: "sketches"`, their ids in `features_added`, no bodies, and a warning that the file
/// has no solids. With `history: solids`, or when no sketch can be read, the file is refused with
/// a message that says what it holds. If adding the sketches fails, the design stays as it was.
fn add_sketches_alone(
    s: &mut Session,
    path: &str,
    name: Option<&str>,
    options: &StepOptions,
    sketches: std::result::Result<solidcraft_io::NativeDesign, String>,
    bytes: &[u8],
) -> Result<Value> {
    let design = match sketches {
        Err(why) => return Err(EngineError::Other(format!("{path}: this FreeCAD file has no solid and no sketch that can be read ({why})"))),
        Ok(_) if !options.history => {
            return Err(EngineError::Other(format!(
                "{path}: this FreeCAD file has no solids, only sketches, and history: solids leaves its sketches out"
            )));
        }
        Ok(design) => design,
    };
    let before = DesignSnapshot::of(s);
    let cname = import::component_name(path, name);
    let added = import::add_design(s, &design, &cname).and_then(|(ids, placed)| {
        let turned = if options.y_up { turn_up(s, &placed)? } else { None };
        Ok((ids, placed, turned))
    });
    let (ids, placed, turned) = match added {
        Ok(added) => added,
        Err(e) => {
            before.restore(s);
            return Err(EngineError::Other(format!("{path}: the file has no solids, and its sketches could not be imported: {e}")));
        }
    };
    let feature = *ids.first().ok_or_else(|| EngineError::Other(format!("{path}: the file's sketches made no feature")))?;
    let mut warnings = vec!["the file has no solids, so only its sketches were imported".to_string()];
    warnings.extend(design.warnings.iter().cloned());
    let reply = StepInserted {
        path: path.to_string(),
        feature,
        name: placed.name.clone(),
        bodies: Vec::new(),
        created_bodies: Vec::new(),
        warnings,
        history: Some("sketches".to_string()),
        features_added: Some(ids),
        // No STEP text was read: name the program the file was read from.
        system: "FreeCAD".to_string(),
        content_sha256: {
            use sha2::{Digest, Sha256};
            format!("{:x}", Sha256::digest(bytes))
        },
        exporter: None,
        exporter_up: None,
        component: placed.component,
        component_name: placed.name.clone(),
        occurrence: placed.occurrence,
        subcomponents: None,
        rigid_members: None,
        stand_up: turned,
        group: None,
        transform: None,
        envelope: None,
        profile: None,
        param_warnings: Vec::new(),
        split_root: None,
        split_files: None,
        surface_bodies: Vec::new(),
        representations: Vec::new(),
        step_import: None,
        pmi: None,
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(format!("{path}: {e}")))
}

/// The bodies an import feature built, by name.
fn created_bodies(s: &Session, feature: u64) -> Vec<String> {
    s.model.state().bodies.iter().filter(|b| b.feature == feature).map(|b| b.name.clone()).collect()
}

/// The model body each of the file's `count` bodies became, in the file's order: of `created`, the
/// bodies Import feature `feature` made, and none for a body it does not build (a later placement
/// of a repeated part). Should the feature have made another number of bodies than that, the names
/// the file gives them.
fn became_bodies(s: &Session, feature: u64, created: &[String], names: &[String], count: usize) -> Vec<Option<String>> {
    let built: Vec<usize> = s.doc.feature(feature).map(|f| f.body_name_slots(count)).unwrap_or_default().into_iter().filter(|k| *k < count).collect();
    let mut became = vec![None; count];
    for (nth, k) in built.iter().enumerate() {
        let name = if built.len() == created.len() { created.get(nth) } else { names.get(*k) };
        if let Some(slot) = became.get_mut(*k) {
            *slot = name.cloned();
        }
    }
    became
}

/// Add a MeshImport feature for a 3MF, STL, OBJ or glTF file, in a new component named after the
/// file. A glTF file's nodes become components in it, and its materials the bodies' looks; it is
/// in metres with Y up, so unless `y_up` is false its component is turned to Z up (#1505).
fn add_mesh(
    s: &mut Session,
    path: &str,
    name: Option<&str>,
    y_up: Option<bool>,
    unit: Option<(&'static str, f64)>,
    origin: bool,
    crease_angle: Option<f64>,
) -> Result<Value> {
    let err = |e: solidcraft_io::IoError| EngineError::Other(format!("{path}: {e}"));
    // A mesh file is read up to the limit for STEP and import files, which Preferences raise
    // (#17446, #14548).
    let bytes =
        solidcraft_io::limits::read(path, solidcraft_io::limits::Kind::Step).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(path, &e)))?;
    // The files it names (a glTF file's buffers) are read from its folder, as the file itself is.
    let dir = std::path::Path::new(path).parent().map(std::path::Path::to_path_buf).unwrap_or_default();
    let mut load =
        |name: &str| solidcraft_io::limits::read(&dir.join(name).to_string_lossy(), solidcraft_io::limits::Kind::Step).map_err(|e| e.to_string());
    let read_options = ReadOptions { mm_per_unit: unit.map_or(1.0, |(_, mm)| mm), ..Default::default() };
    let MeshRead { mut import, y_up: file_y_up, mut prepared } = formats::read_mesh(&bytes, path, &read_options, &mut load).map_err(err)?;
    if !import::mesh_plan_fits(&import.plan) {
        import.flatten();
    }
    let solidcraft_io::GltfImport { feature: mut mf, plan, looks } = import;
    drop(bytes);
    if let Some(angle) = crease_angle
        && let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &mut mf.kind
    {
        if angle != 0.0 || meshes.iter().any(|mesh| !mesh.corner_normals.is_empty()) {
            // Smoothing or removing authored normals changes the input to the evaluator.
            prepared = None;
        }
        for mesh in meshes {
            if angle == 0.0 {
                // Keep the original flat display path, including its normalization
                // and storage behavior, when the caller opts out of imported shading.
                if !mesh.corner_normals.is_empty() {
                    mesh.corner_normals = Default::default();
                }
            } else {
                mesh.generate_crease_normals(angle).map_err(|e| bad("file.insert_mesh", e.to_string()))?;
            }
        }
    }
    let fname = name.filter(|n| !n.trim().is_empty()).unwrap_or(&mf.name).to_string();
    let cname = import::component_name(path, name);
    let tree = if plan.places.is_empty() { import::Tree::Flat(prepared) } else { import::Tree::Mesh(&plan) };
    let (id, placed) = import::add_in_component(s, mf.kind, &fname, mf.body_names, &[], &[], &[], &cname, tree, false)?;
    let bodies = created_bodies(s, id);
    // The materials' looks, body by body (the bodies are built in the file's order).
    if looks.iter().any(Option::is_some) && bodies.len() == looks.len() {
        for (body, look) in bodies.iter().zip(looks) {
            if let Some(look) = look {
                s.doc_mut().appearances.bodies.insert(body.clone(), look);
            }
        }
        s.refresh();
    }
    let turned = if file_y_up.is_some_and(|file| y_up.unwrap_or(file)) { turn_up(s, &placed)? } else { None };
    // After the turn, so it is the stood-up mesh that sits on Z = 0.
    let moved = if origin { import::move_to_origin(s, &placed)? } else { None };
    let fname = s.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
    let reply = MeshInserted {
        path: path.to_string(),
        feature: id,
        name: fname,
        bodies: bodies.clone(),
        created_bodies: bodies,
        warnings: mf.warnings,
        component: placed.component,
        component_name: placed.name.clone(),
        occurrence: placed.occurrence,
        subcomponents: (placed.components > 0).then_some(placed.components),
        rigid_members: placed.rigid_group.map(|(_, members)| members),
        moved_to_origin: moved.map(|shift| [shift.x, shift.y, shift.z]),
        units: unit.map(|(name, _)| name.to_string()),
        stand_up: turned,
        geometry: None,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad("file.insert_mesh", e.to_string()))
}

/// What [`add_usd_exact`] replies, as far as `file.insert_mesh` passes it on.
#[derive(serde::Deserialize)]
struct ExactInserted {
    path: String,
    feature: u64,
    name: String,
    bodies: Vec<String>,
    created_bodies: Vec<String>,
    warnings: Vec<String>,
    component: u64,
    component_name: String,
    #[serde(default)]
    occurrence: Option<u64>,
    #[serde(default)]
    subcomponents: Option<usize>,
    #[serde(default)]
    rigid_members: Option<usize>,
    #[serde(default)]
    moved_to_origin: Option<[f64; 3]>,
    #[serde(default)]
    stand_up: Option<u64>,
}

/// Add an OpenUSD file's exact geometry ([`solidcraft_io::UsdGeometry::Exact`]) as an Import
/// feature keeping records, in a new component named after the file, as a FreeCAD or Rhino file
/// read by cadmpeg comes in: its prims a product tree, a prim placed again another occurrence.
/// The file says which axis is up (Y when it says nothing), and a Y-up file is turned to Z up
/// unless `y_up` says otherwise, as its meshes are. With `origin`, the import is moved to the
/// origin once stood up. Returns `file.insert_step`'s reply.
fn add_usd_exact(s: &mut Session, path: &str, name: Option<&str>, y_up: Option<bool>, origin: bool) -> Result<Value> {
    let profiled = solidcraft_profile::enabled().then(solidcraft_profile::mark);
    let bytes =
        solidcraft_io::limits::read(path, solidcraft_io::limits::Kind::Step).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(path, &e)))?;
    let BrepRead { feature: sf, y_up: file_y_up } =
        formats::read_brep(&bytes, path, &ReadOptions::default()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    let options = StepOptions {
        y_up: y_up.or(file_y_up).unwrap_or(false),
        names: solidcraft_io::StepNames::default(),
        folder: false,
        history: false,
        flatten: false,
        reader: solidcraft_io::StepReader::Cadmpeg,
        body_index: None,
        split_to_files: false,
        split_folder: None,
        split_name: None,
        structure: false,
        seed_metadata: false,
        pmi: false,
    };
    let mut out = add_read_step(s, path, name, &options, sf, &bytes, profiled)?;
    if origin {
        let placed = import::Placed {
            component: out["component"].as_u64().unwrap_or_default(),
            occurrence: out["occurrence"].as_u64(),
            name: out["component_name"].as_str().unwrap_or_default().to_string(),
            components: 0,
            slot_components: Vec::new(),
            rigid_group: None,
        };
        if let Some(shift) = import::move_to_origin(s, &placed)? {
            out["moved_to_origin"] = json!([shift.x, shift.y, shift.z]);
        }
    }
    out["geometry"] = json!("exact");
    Ok(out)
}

/// Turn an import's component a quarter turn about X (the file's Y up becomes Z up), contents
/// and all. Returns its occurrence.
fn turn_up(s: &mut Session, placed: &import::Placed) -> Result<Option<u64>> {
    let occ = placed.occurrence.ok_or_else(|| EngineError::Other("the import has no placement to turn".into()))?;
    if let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.id == occ) {
        o.transform = solidcraft_doc::mat_mul(&quarter_turn_x(), &o.transform);
    }
    s.refresh();
    Ok(Some(occ))
}

/// `up` for a glTF or OpenUSD file: `y` turns it to Z up, `z` keeps its axes. Without it a glTF
/// file is turned (glTF is Y up) and an OpenUSD file is turned when it says Y is up. Other mesh
/// files take no `up`.
fn mesh_up(p: &Value, path: &str, cmd: &str) -> Result<Option<bool>> {
    if p.get("up").is_none_or(Value::is_null) {
        return Ok(None);
    }
    if !formats::takes(path, "up") {
        return Err(bad(cmd, "`up` applies to STEP, IGES, glTF and OpenUSD files only"));
    }
    Ok(Some(step_options(p, cmd)?.y_up))
}

/// `units` for an STL, OBJ or PLY file: the unit its coordinates are in (one of
/// `solidcraft_doc::point_cloud::UNITS`, the same as a point cloud's), which they are scaled from
/// to millimetres as the file is read. The design keeps the millimetre mesh and not the unit, so
/// importing again is how a different unit is tried. A 3MF or glTF file states its own.
fn mesh_units(p: &Value, path: &str, cmd: &str) -> Result<Option<(&'static str, f64)>> {
    let names = || solidcraft_doc::point_cloud::UNITS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ");
    let unit = match p.get("units") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(u)) => solidcraft_doc::point_cloud::UNITS
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(u))
            .map(|(name, mm)| (*name, *mm))
            .ok_or_else(|| bad(cmd, format!("`units` must be one of {} (not `{u}`)", names())))?,
        Some(_) => return Err(bad(cmd, format!("`units` must be one of {}", names()))),
    };
    if !formats::takes(path, "units") {
        return Err(bad(cmd, "`units` applies to STL, OBJ and PLY files only: a 3MF, glTF or OpenUSD file states its own"));
    }
    Ok(Some(unit))
}

fn insert_mesh(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.insert_mesh";
    let path = path_arg(p, cmd)?;
    if !formats::reads_as(path, ImportTarget::Mesh) {
        return Err(bad(
            cmd,
            "only 3MF, STL, OBJ, SprutCAM OSD, PLY, glTF and OpenUSD files (.3mf, .stl, .obj, .osd, .ply, .glb, .gltf, .usd, .usda, .usdc, .usdz) can be inserted as meshes",
        ));
    }
    let up = mesh_up(p, path, cmd)?;
    let unit = mesh_units(p, path, cmd)?;
    let crease_angle = mesh_crease_angle(p.get("crease_angle_degrees")).map_err(|message| bad(cmd, message))?;
    if usd_geometry(p, path, cmd)? == solidcraft_io::UsdGeometry::Exact {
        if crease_angle.is_some() {
            return Err(bad(cmd, "`crease_angle_degrees` applies to meshes: with `geometry: \"exact\"` an OpenUSD file's B-reps come in exact"));
        }
        let out = add_usd_exact(s, path, str_(p, "name"), up, mesh_origin(p, cmd)?)?;
        let step: ExactInserted = reply_from(out, cmd)?;
        let reply = MeshInserted {
            path: step.path,
            feature: step.feature,
            name: step.name,
            bodies: step.bodies,
            created_bodies: step.created_bodies,
            warnings: step.warnings,
            component: step.component,
            component_name: step.component_name,
            occurrence: step.occurrence,
            subcomponents: step.subcomponents,
            rigid_members: step.rigid_members,
            moved_to_origin: step.moved_to_origin,
            units: None,
            stand_up: step.stand_up,
            geometry: Some("exact".to_string()),
            param_warnings: Vec::new(),
        };
        return serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()));
    }
    add_mesh(s, path, str_(p, "name"), up, unit, mesh_origin(p, cmd)?, crease_angle)
}

fn stl_to_step(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.stl_to_step";
    let input = str_(p, "input").filter(|path| usable_path(path)).ok_or_else(|| bad(cmd, "`input` is required"))?;
    let output = str_(p, "output").filter(|path| usable_path(path)).ok_or_else(|| bad(cmd, "`output` is required"))?;
    let input_extension = std::path::Path::new(input).extension().and_then(|ext| ext.to_str()).unwrap_or_default();
    if !input_extension.eq_ignore_ascii_case("stl") {
        return Err(bad(cmd, "`input` must be an STL (.stl) file"));
    }
    let output_extension = std::path::Path::new(output).extension().and_then(|ext| ext.to_str()).unwrap_or_default();
    if !["step", "stp"].iter().any(|ext| output_extension.eq_ignore_ascii_case(ext)) {
        return Err(bad(cmd, "`output` must use the .step or .stp extension"));
    }
    let tolerance = match p.get("tolerance") {
        None | Some(Value::Null) => "0.05 mm",
        Some(Value::String(value)) if !value.trim().is_empty() => value,
        Some(value) => return Err(bad(cmd, format!("`tolerance` must be a length expression, not {value}"))),
    };
    let unit = mesh_units(p, input, cmd)?;
    let mut converted = Session::default();
    let imported = add_mesh(&mut converted, input, None, None, unit, false, None)?;
    let body_values = imported.get("created_bodies").and_then(Value::as_array).ok_or_else(|| bad(cmd, "mesh import returned no body list"))?;
    let bodies = body_values
        .iter()
        .map(|value| value.as_str().map(str::to_owned).ok_or_else(|| bad(cmd, "mesh import returned an invalid body name")))
        .collect::<Result<Vec<_>>>()?;
    if bodies.is_empty() {
        return Err(bad(cmd, "the STL contains no mesh bodies"));
    }
    for body in &bodies {
        converted.execute("mesh.convert", &json!({"body": body, "tolerance": tolerance}))?;
    }
    let mut exported = converted.execute("file.export_step", &json!({"path": output}))?;
    let result = exported.as_object_mut().ok_or_else(|| bad(cmd, "STEP export returned an invalid result"))?;
    result.insert("input".into(), Value::String(input.to_owned()));
    result.insert("converted_bodies".into(), json!(bodies));
    Ok(exported)
}

/// The shading-only crease reader, shared by the handler and its typed contract.
pub(crate) fn mesh_crease_angle(value: Option<&Value>) -> std::result::Result<Option<f64>, &'static str> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .filter(|v| v.is_finite() && (0.0..=180.0).contains(v))
            .map(Some)
            .ok_or("crease_angle_degrees must be between 0 and 180 degrees"),
    }
}

/// `origin`: whether a mesh import is moved to the origin (#12543). Off unless asked, so a mesh
/// keeps the coordinates its file gives it.
fn mesh_origin(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("origin") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(origin)) => Ok(*origin),
        Some(_) => Err(bad(
            cmd,
            "`origin` must be true (the mesh is moved so its box is centred on X and Y with its base on Z = 0) or false (the file's coordinates are kept)",
        )),
    }
}

/// The refusal of `axis`, `angle` and `origin` on a file the built-in readers take: they place a
/// file an importer plugin reads, and a built-in file is placed with `translate` or `matrix`, so they
/// are refused rather than ignored (T-5949). Asked before the session finishes an open edit for the
/// command ([`Session::execute`]), so a refused call leaves an open sketch as it was.
pub(crate) fn refuse_step_placement(s: &Session, spec: &CommandSpec, p: &Value) -> Result<()> {
    if spec.id != "file.insert_step" {
        return Ok(());
    }
    let Some(key) = ["axis", "angle", "origin"].into_iter().find(|key| p.get(key).is_some_and(|v| !v.is_null())) else {
        return Ok(());
    };
    // An importer plugin's file takes them; no plugin for the file, or one that cannot be asked, is the handler's to say.
    if str_(p, "path").is_some_and(|path| matches!(crate::plugin::importer_for(s, path, str_(p, "format")), Ok(None))) {
        return Err(bad(
            spec.id,
            format!(
                "`{key}` places a file an importer plugin reads; place this file with `translate`, such as [x, y, z], or `matrix`, such as [1, 0, 0, x, 0, 1, 0, y, 0, 0, 1, z]"
            ),
        ));
    }
    Ok(())
}

fn insert_step(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.insert_step";
    let path = path_arg(p, cmd)?;
    if !solidcraft_io::is_step_path(path) {
        if crate::plugin::importer_for(s, path, str_(p, "format"))?.is_some() {
            match p.get("link") {
                None | Some(Value::Null) | Some(Value::Bool(true)) => {}
                Some(Value::Bool(false)) => {
                    return Err(bad(cmd, "link: false is not supported for importer files; insert a linked component, then use Break Link"));
                }
                Some(_) => return Err(bad(cmd, "`link` must be a boolean")),
            }
            let shared = ["path", "format", "options", "name", "parent", "translate", "matrix", "tolerance", "axis", "angle", "origin"];
            let mut mapped = serde_json::Map::new();
            if let Some(params) = p.as_object() {
                for (key, value) in params {
                    if shared.contains(&key.as_str()) {
                        mapped.insert(key.clone(), value.clone());
                    } else if key != "link" {
                        return Err(bad(cmd, format!("parameter `{key}` is not supported for importer files")));
                    }
                }
            }
            return super::component_link::insert_design(s, &Value::Object(mapped));
        }
        let design = solidcraft_io::is_design_path(path);
        let message = "only STEP, IGES, FreeCAD, Rhino and Creo files (.step, .stp, .stpZ, .step.gz, .stpx, .igs, .iges, .fcstd, .3dm, .prt, .asm) can be inserted";
        return Err(bad(
            cmd,
            if design {
                message.to_string()
            } else if let Some(why) = solidcraft_io::step_package::unread_kind(path) {
                format!("{path}: {why}")
            } else {
                match std::path::Path::new(path).extension().and_then(|e| e.to_str()).filter(|e| !e.is_empty()) {
                    Some(ext) => format!(
                        "No installed importer plugin reads .{ext} files; install an importer plugin that reads it, for example from the Workshop (then Insert Part or Insert Design take it)"
                    ),
                    None => "No installed importer plugin reads files without an extension; install an importer plugin that reads it, for example from the Workshop".to_string(),
                }
            },
        ));
    }
    let mut options = step_options(p, cmd)?;
    check_step_body_index(path, &options, cmd)?;
    // The translation column may be length expressions that name parameters (#8192): the
    // occurrence keeps them and follows them.
    let mut kept = [None, None, None];
    options.flatten = match p.get("flatten") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flatten)) => *flatten,
        Some(_) => return Err(bad(cmd, crate::schema::insert_step::FLATTEN_MESSAGE)),
    };
    let split = split_step::read_split_flags(p, cmd, &mut options)?;
    let (placement, placement_key) = match (p.get("matrix").filter(|v| !v.is_null()), p.get("translate").filter(|v| !v.is_null())) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give either matrix or translate, not both")),
        (Some(m), None) => {
            let (numbers, names) = super::component::matrix::with_exprs(
                m,
                |e| crate::cmd::features::typed_value(&s.doc, e, solidcraft_doc::expr::Kind::Length).map_err(|err| err.to_string()),
                cmd,
            )?;
            kept = names;
            (Some(super::component::matrix::rigid(&numbers, super::component::matrix::tolerance(p, cmd)?, cmd)?), "matrix")
        }
        (None, Some(v)) => {
            let t = super::component_link::translation(v, cmd)?;
            (Some(solidcraft_doc::rigid(t, solidcraft_values::Vec3::ZERO, solidcraft_values::Vec3::Z, 0.0)), "translate")
        }
        (None, None) => (None, "matrix"),
    };
    let envelope = match p.get("envelope") {
        None | Some(Value::Null) => false,
        Some(Value::String(kind)) if kind == "box" => true,
        Some(_) => return Err(bad(cmd, crate::schema::insert_step::ENVELOPE_MESSAGE)),
    };
    let keep_link = match p.get("link") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(link)) => *link,
        Some(_) => return Err(bad(cmd, "`link` must be a boolean")),
    };
    if split {
        let folder = split_step::split_folder_of(path, &options)?;
        let overwrite = split_step::read_overwrite(p, cmd)?;
        let written = split_step::write(path, &options, &folder, overwrite, s.validation())?;
        let mut out = match split_step::insert_root(s, &written, str_(p, "name"), placement, options.structure) {
            Ok(out) => out,
            Err(e) => return Err(split_step::rollback_after(&written, e)),
        };
        if envelope {
            // Linked insert: envelope around the placed link, when the reply names a component.
            if out.get("component").and_then(Value::as_u64).is_some() {
                out["envelope"] = json!(import_envelope(s, &out)?);
            }
        }
        if kept.iter().any(Option::is_some)
            && let Some(occ) = out["occurrence"].as_u64()
            && let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.id == occ)
            && let Some(m) = placement
        {
            let at = [m[3][0], m[3][1], m[3][2]];
            o.expressed_moves.push(solidcraft_doc::ExpressedMove {
                translate: kept,
                at,
                frame: solidcraft_doc::IDENTITY,
                world: false,
                origin: Default::default(),
                origin_at: [0.0; 3],
                rotation: solidcraft_doc::IDENTITY,
                grounded_ok: false,
            });
        }
        return Ok(out);
    }
    let mut out = add_step(s, path, str_(p, "name"), &options, keep_link)?;
    if envelope {
        out["envelope"] = json!(import_envelope(s, &out)?);
    }
    if let Some(m) = placement {
        let occ = out["occurrence"].as_u64().ok_or_else(|| EngineError::Other("the import has no placement to move".into()))?;
        if let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.id == occ) {
            let placed = solidcraft_doc::mat_mul(&m, &o.transform);
            if !solidcraft_doc::is_placement(&placed) {
                return Err(bad(cmd, format!("`{placement_key}` moves the import out of a rigid placement within 1e9 mm")));
            }
            o.transform = placed;
            if kept.iter().any(Option::is_some) {
                let at = [m[3][0], m[3][1], m[3][2]];
                o.expressed_moves.push(solidcraft_doc::ExpressedMove {
                    translate: kept,
                    at,
                    frame: solidcraft_doc::IDENTITY,
                    world: false,
                    origin: Default::default(),
                    origin_at: [0.0; 3],
                    rotation: solidcraft_doc::IDENTITY,
                    grounded_ok: false,
                });
            }
            out["transform"] = json!(o.transform);
        }
        s.refresh();
        if options.pmi
            && let Some(feature) = out["feature"].as_u64()
        {
            super::annotation::settle_step_pmi(s, feature);
        }
    }
    if s.answers_import_checks() {
        let stop = s.stop_token();
        add_import_check_warnings(s, &stop, &mut out);
    }
    Ok(out)
}

/// Warning added to a `file.insert_step` or `doc.open` reply when the caller's stop interrupted
/// waiting for the kernel's check of the imported parts while the check itself keeps running.
const IMPORT_CHECK_WAIT_STOPPED: &str = "stopped waiting for the kernel's check of the imported parts; the check is still running";

/// Wait for the kernel's check of the parts the import that answered `out` read into `s`, which runs on
/// after the read (#17697), take the parts it healed, and add each part it finds needs repair to
/// the reply's warnings. Without this, such a part came in with only the reader's notes said: the
/// fault showed first where the design was linked. For a caller whose session answers with the
/// check ([`Session::answers_import_checks`]).
///
/// The wait polls the caller's stop (`stop`, this thread's kernel stop token and
/// evaluation progress watch): on a stop it returns the import without the check's warnings, with
/// [`IMPORT_CHECK_WAIT_STOPPED`], and leaves any shared check running.
///
/// Taking healed parts evaluates the import again. Where the recent reads have let go of its read
/// by then, that reads the file again and starts another check, which is waited for as well
/// (#41498). It heals the parts as the first did, so nothing is evaluated a third time.
fn add_import_check_warnings(s: &mut Session, stop: &solidcraft_kernel::Stop, out: &mut Value) {
    // An assembly whose parts are files of their own (STEP XML) has an Import feature for each.
    let added = out["features_added"].as_array().into_iter().flatten().filter_map(Value::as_u64);
    let features: std::collections::BTreeSet<u64> = out["feature"].as_u64().into_iter().chain(added).collect();
    for feature in features {
        add_feature_check_warnings(s, feature, stop, out);
    }
}

/// [`add_import_check_warnings`] of one Import feature.
fn add_feature_check_warnings(s: &mut Session, feature: u64, stop: &solidcraft_kernel::Stop, out: &mut Value) {
    let report = loop {
        let Some(report) = s.model.result(feature).and_then(|r| r.import_report.clone()) else { return };
        match report.checks.wait_until(|| stop.is_stopped() || solidcraft_doc::progress::cancelled()) {
            solidcraft_kernel::ImportCheckWait::Finished(_) => {}
            // A check a token stopped (Cancel) keeps nothing it found: the import stays as read.
            solidcraft_kernel::ImportCheckWait::Cancelled => return,
            solidcraft_kernel::ImportCheckWait::Stopped => {
                if let Some(warnings) = out.get_mut("warnings").and_then(Value::as_array_mut)
                    && !warnings.iter().any(|w| w == IMPORT_CHECK_WAIT_STOPPED)
                {
                    warnings.push(Value::from(IMPORT_CHECK_WAIT_STOPPED));
                }
                return;
            }
        }
        s.settle_import_checks();
        let Some(report) = s.model.result(feature).and_then(|r| r.import_report.clone()) else { return };
        if !report.checking() {
            break report;
        }
    };
    let Some(warnings) = out.get_mut("warnings").and_then(Value::as_array_mut) else { return };
    for issue in report.issues.iter().filter(|issue| issue.kind == solidcraft_kernel::IssueKind::NeedsRepair) {
        if !warnings.iter().any(|w| w.as_str() == Some(issue.detail.as_str())) {
            warnings.push(Value::from(issue.detail.clone()));
        }
    }
}

/// Wait for the kernel's checks of the parts the imports of `opened` read, and take the parts they
/// healed: a design whose file kept no model reads its STEP files again as it opens, and a command
/// right after would otherwise work on the parts as read, where the next open, which finds the
/// checked import kept, works on them healed (#38276). Whether the checks ended: a stop, polled as
/// [`add_import_check_warnings`] does, leaves them running. Only the model takes them, as an open
/// that finds the checked import evaluates it: the design stays as its file has it, for the model
/// kept for that file (#38967), and what follows the healed parts (joints, mirrored occurrences)
/// is placed by the refresh that ends the open. A check that evaluation starts is waited for too, as
/// [`add_import_check_warnings`] does.
fn settle_opened_imports(opened: &mut Session, stop: &solidcraft_kernel::Stop) -> bool {
    loop {
        let running: Vec<_> = opened.model.running_import_checks().map(|(_, checks)| checks).collect();
        let ended = running.iter().all(|checks| {
            let end = checks.wait_until(|| stop.is_stopped() || solidcraft_doc::progress::cancelled());
            !matches!(end, solidcraft_kernel::ImportCheckWait::Stopped)
        });
        if !ended {
            return false;
        }
        if opened.model.settle_import_checks() {
            opened.model.evaluate_shared(&opened.doc);
        }
        if !opened.model.checking_imports() {
            return true;
        }
    }
}

/// Add the envelope of an import that answered `out`: a box around every body it placed, in its
/// component, named `<component> Envelope` and hidden, so the parts stay in view. Returns the
/// body's name.
fn import_envelope(s: &mut Session, out: &Value) -> Result<String> {
    let component = out["component"].as_u64().ok_or_else(|| EngineError::Other("the import has no component to bound".into()))?;
    let name = format!("{} Envelope", out["component_name"].as_str().unwrap_or("Import"));
    let made = super::features::envelope_in(s, &json!({"name": name, "body_name": name}), component, "0".into(), None)?;
    let body = made["created_bodies"].get(0).and_then(Value::as_str).map(str::to_string).unwrap_or(name);
    if !s.visibility.hidden_bodies.contains(&body) {
        s.visibility.hidden_bodies.push(body.clone());
    }
    s.refresh_display();
    Ok(body)
}

/// The KiCad import options a command's parameters name.
pub(super) fn kicad_options(p: &Value, cmd: &str) -> Result<solidcraft_io::KicadOptions> {
    let mut options = solidcraft_io::KicadOptions::default();
    if let Some(v) = p.get("thickness").filter(|v| !v.is_null()) {
        let value = v.as_f64().ok_or_else(|| bad(cmd, "`thickness` must be a finite number"))?;
        if !value.is_finite() || value <= 0.0 || value > 1000.0 {
            return Err(bad(cmd, "`thickness` must be greater than 0 and at most 1000 mm"));
        }
        options.thickness = Some(value);
    }
    for (key, slot) in [("components", &mut options.components), ("silkscreen", &mut options.silkscreen)] {
        if let Some(v) = p.get(key).filter(|v| !v.is_null()) {
            *slot = v.as_bool().ok_or_else(|| bad(cmd, format!("`{key}` must be true or false")))?;
        }
    }
    if let Some(v) = p.get("copper").filter(|v| !v.is_null()) {
        options.copper = match v.as_bool() {
            Some(true) => solidcraft_io::KicadCopper::Mesh,
            Some(false) => solidcraft_io::KicadCopper::None,
            None => {
                let name = v.as_str().ok_or_else(|| bad(cmd, "`copper` must be true, false, \"none\", \"overlay\" or \"mesh\""))?;
                solidcraft_io::KicadCopper::parse(name).ok_or_else(|| bad(cmd, "`copper` must be \"none\", \"overlay\" or \"mesh\""))?
            }
        };
    }
    if let Some(v) = p.get("stackup").filter(|v| !v.is_null()) {
        options.stackup_exact = match v.as_str() {
            Some("off") => false,
            Some("exact") => true,
            _ => return Err(bad(cmd, "`stackup` must be \"off\" or \"exact\"")),
        };
    }
    if let Some(v) = p.get("solder_mask").filter(|v| !v.is_null()) {
        let refused = || bad(cmd, "`solder_mask` must be \"none\" or \"mesh\"");
        options.solder_mask = solidcraft_io::KicadSolderMask::parse(v.as_str().ok_or_else(refused)?).ok_or_else(refused)?;
    }
    if let Some(v) = p.get("component_bodies").filter(|v| !v.is_null()) {
        let refused = || bad(cmd, "`component_bodies` must be \"mesh\" or \"solid\"");
        options.component_bodies = solidcraft_io::KicadComponentBodies::parse(v.as_str().ok_or_else(refused)?).ok_or_else(refused)?;
    }
    if let Some(v) = p.get("holes").filter(|v| !v.is_null()) {
        let refused = || bad(cmd, "`holes` must be \"none\", \"mounting\", \"pads\" or \"all\"");
        options.holes = solidcraft_io::KicadHoles::parse(v.as_str().ok_or_else(refused)?).ok_or_else(refused)?;
    }
    if let Some(v) = p.get("color").filter(|v| !v.is_null()) {
        options.color = Some(parse_kicad_color(v).ok_or_else(|| bad(cmd, "`color` must be \"#rrggbb\" or [r, g, b] with values 0-255"))?);
    }
    if let Some(v) = p.get("representation").or(p.get("mode")).filter(|v| !v.is_null()) {
        let refused = || bad(cmd, "`representation` must be \"brep\" or \"mesh\"");
        options.representation = solidcraft_io::KicadRepresentation::parse(v.as_str().ok_or_else(refused)?).ok_or_else(refused)?;
    }
    Ok(options)
}

fn parse_kicad_color(v: &Value) -> Option<[u8; 3]> {
    if let Some(s) = v.as_str() {
        let hex = s.trim().trim_start_matches('#');
        let expand = |c: u8| c * 17;
        return match hex.len() {
            3 => Some([
                expand(u8::from_str_radix(hex.get(0..1)?, 16).ok()?),
                expand(u8::from_str_radix(hex.get(1..2)?, 16).ok()?),
                expand(u8::from_str_radix(hex.get(2..3)?, 16).ok()?),
            ]),
            6 => Some([
                u8::from_str_radix(hex.get(0..2)?, 16).ok()?,
                u8::from_str_radix(hex.get(2..4)?, 16).ok()?,
                u8::from_str_radix(hex.get(4..6)?, 16).ok()?,
            ]),
            _ => None,
        };
    }
    let values = v.as_array()?;
    if values.len() != 3 {
        return None;
    }
    let mut out = [0u8; 3];
    for (i, value) in values.iter().enumerate() {
        let n = value.as_f64()?;
        if !n.is_finite() || !(0.0..=255.0).contains(&n) {
            return None;
        }
        out[i] = n.round() as u8;
    }
    Some(out)
}

/// The options a KiCad link keeps, as `doc.open` takes them, so the board is read again with the
/// same ones.
fn kicad_options_record(options: &solidcraft_io::KicadOptions) -> Value {
    let mut record = json!({
        "components": options.components,
        "copper": options.copper.as_str(),
        "solder_mask": options.solder_mask.as_str(),
        "silkscreen": options.silkscreen,
        "holes": options.holes.as_str(),
        "stackup": if options.stackup_exact { "exact" } else { "off" },
        "component_bodies": options.component_bodies.as_str(),
    });
    if let Some(thickness) = options.thickness {
        record["thickness"] = json!(thickness);
    }
    if let Some(color) = options.color {
        record["color"] = json!(color);
    }
    // The default (a solid board) is left out; a board opened as meshes is read again as meshes.
    if options.representation == solidcraft_io::KicadRepresentation::Mesh {
        record["representation"] = json!("mesh");
    }
    record
}

/// A KiCad board read: its contents, the `.kicad_pcb` it came from, that file's bytes, and the
/// folders of the models an agent's folders refused.
struct KicadRead {
    imported: solidcraft_io::KicadImport,
    board_path: String,
    bytes: Vec<u8>,
    refused: Vec<String>,
}

fn read_board(path: &str, options: &solidcraft_io::KicadOptions, paths: &KicadPaths) -> Result<KicadRead> {
    let board_path = solidcraft_io::kicad_board_path(std::path::Path::new(path)).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    let board_path = board_path.to_string_lossy().into_owned();
    let bytes = solidcraft_io::vfs::read(&board_path, solidcraft_io::MAX_KICAD_BYTES)
        .map_err(|e| EngineError::Other(solidcraft_io::vfs::named(&board_path, &e)))?;
    board_from_bytes(board_path, bytes, options, paths)
}

/// A KiCad board from the `bytes` of the `.kicad_pcb` at `board_path`, already read (and, for a
/// link, already judged) by the caller: the board file is not opened again.
fn board_from_bytes(board_path: String, bytes: Vec<u8>, options: &solidcraft_io::KicadOptions, paths: &KicadPaths) -> Result<KicadRead> {
    let model_dir = std::path::Path::new(&board_path).parent().map(std::path::Path::to_path_buf).unwrap_or_default();
    let libraries = paths.libraries();
    let paths = paths.for_board(&board_path);
    let access = KicadModelAccess { board: board_path.as_str(), libraries: &libraries };
    // The folders of the models the agent's folders refused: the warning a model gets is a few
    // words, so the folders and how to allow them are told once, by the caller.
    let refused_folders = std::cell::RefCell::new(Vec::<String>::new());
    let mut load = |model: &str| {
        let resolved = paths.resolve(model, &model_dir).map_err(|e| e.to_string())?;
        read_kicad_model(&resolved, &access).map_err(|e| {
            if e.kind() != std::io::ErrorKind::PermissionDenied {
                return format!("{resolved}: {e}");
            }
            if e.to_string().contains("outside the folders this agent may use")
                && let Some(folder) = std::path::Path::new(&resolved).parent()
                && let Ok(mut folders) = refused_folders.try_borrow_mut()
            {
                let folder = folder.display().to_string();
                if !folders.contains(&folder) {
                    folders.push(folder);
                }
            }
            e.to_string()
        })
    };
    let imported =
        solidcraft_io::read_kicad(&bytes, &board_path, options, &mut load).map_err(|e| EngineError::Other(format!("{board_path}: {e}")))?;
    Ok(KicadRead { imported, board_path, bytes, refused: refused_folders.take() })
}

pub(super) fn add_kicad(s: &mut Session, path: &str, name: Option<&str>, options: &solidcraft_io::KicadOptions, keep_link: bool) -> Result<Value> {
    add_kicad_with(s, path, name, options, keep_link, &KicadPaths::current())
}

/// [`add_kicad`] with the KiCad variables and library given (the tests' entry point). `keep_link`:
/// the component stays linked to the `.kicad_pcb`, with `options`, so Update Links reads the board
/// again.
fn add_kicad_with(
    s: &mut Session,
    path: &str,
    name: Option<&str>,
    options: &solidcraft_io::KicadOptions,
    keep_link: bool,
    paths: &KicadPaths,
) -> Result<Value> {
    let keep_link = keep_link && !cfg!(target_arch = "wasm32");
    let KicadRead { imported, board_path, bytes, refused } = read_board(path, options, paths)?;
    let feature = imported.feature;
    let feature_name = name.filter(|n| !n.trim().is_empty()).unwrap_or(&feature.name).to_string();
    let component_name = import::component_name(path, name);
    let tree = if imported.plan.places.is_empty() { import::Tree::Flat(None) } else { import::Tree::Mesh(&imported.plan) };
    // A board hides none of its own bodies; its layers are all wanted.
    let (id, placed) = import::add_in_component(s, feature.kind, &feature_name, feature.body_names, &[], &[], &[], &component_name, tree, false)?;
    // The board stands at the origin: its lower-left outline corner goes to X = Y = 0, not to the
    // coordinates KiCad stores, which put a board anywhere on the project sheet.
    if let Some(corner) = imported.corner {
        at_origin(s, &placed, corner);
    }
    // A solid board is a STEP import of its own, in the board's component: the mesh feature holds
    // the copper, silkscreen and models, this holds the substrate.
    let mut features = vec![id];
    let board_solid = imported.board_step.is_some();
    if let Some(step) = imported.board_step {
        features.push(import::add_step_in_component(s, placed.component, "board.step", step, &feature_name)?);
    }
    features.extend(add_kicad_component_steps(s, &placed, imported.component_steps)?);
    if keep_link {
        let source_names = s.doc.feature(id).map(|f| f.body_names.clone()).unwrap_or_default();
        s.doc_mut().links.insert(
            placed.component,
            solidcraft_doc::DesignLink {
                path: super::design_link::absolute(std::path::Path::new(&board_path)).to_string_lossy().into_owned(),
                feature: id,
                source_names,
                file_sha256: Some(solidcraft_doc::DesignLink::file_digest(&bytes)),
                importer: Some(solidcraft_doc::LinkImporter {
                    format: solidcraft_doc::LinkImporter::KICAD.into(),
                    plugin: None,
                    version: None,
                    options: kicad_options_record(options),
                }),
                ..Default::default()
            },
        );
    }
    let bodies: Vec<String> = features.iter().flat_map(|feature| created_bodies(s, *feature)).collect();
    let mut warnings = json!(feature.warnings);
    if !refused.is_empty()
        && let Some(list) = warnings.as_array_mut()
    {
        let folders = refused.iter().map(|f| format!("`{f}`")).collect::<Vec<_>>().join(", ");
        list.push(json!(format!(
            "component models in {folders} are outside the folders this agent may use, so those components have no model: allow a folder with `--allow-path <folder>` in the MCP server's arguments, then open the board again"
        )));
    }
    let mut out = json!({"path": path, "board_path": board_path, "feature": id, "name": feature_name, "bodies": bodies, "created_bodies": bodies, "warnings": warnings});
    // The component the board was placed in, as the other imports report theirs.
    out["component"] = json!(placed.component);
    out["component_name"] = json!(placed.name);
    out["occurrence"] = json!(placed.occurrence);
    if placed.components > 0 {
        out["subcomponents"] = json!(placed.components);
        out["rigid_members"] = json!(placed.rigid_group.map_or(0, |(_, members)| members));
    }
    if board_solid {
        out["board_solid"] = json!(true);
    }
    Ok(out)
}

/// Populate the exact model slots made by the KiCad placement plan through STEP's assembly path.
fn add_kicad_component_steps(s: &mut Session, placed: &import::Placed, steps: std::collections::BTreeMap<usize, String>) -> Result<Vec<u64>> {
    let mut features = Vec::new();
    for (slot, step) in steps {
        let component = placed.slot_components.get(slot).copied().ok_or_else(|| EngineError::Other("KiCad: missing model component".into()))?;
        let imp = solidcraft_kernel::step_import_shared(&step).map_err(|e| EngineError::Other(e.to_string()))?;
        let names = imp.bodies.iter().map(|b| b.name.clone()).collect();
        let name = s.doc.components.iter().find(|c| c.id == component).map(|c| c.name.clone()).unwrap_or_default();
        let kind = solidcraft_doc::FeatureKind::Import {
            file: name.clone(),
            step: step.into(),
            components: imp.tree.clone(),
            skip: Vec::new(),
            records: None,
            body_index: None,
        };
        let top_occ = s.doc.occurrence_of(component).map(|o| o.id);
        let (id, _) = import::add_into_component(s, component, top_occ, kind, &name, names, &[], &[], &[], import::Tree::Step(&imp), false)?;
        features.push(id);
    }
    Ok(features)
}

/// What Update Links took from a changed KiCad board.
pub(super) struct KicadReplaced {
    /// The digest of the board file that was read.
    pub digest: String,
    pub warnings: Vec<String>,
}

/// Build the `.kicad_pcb` at `board`, whose `bytes` the caller read (once, after its trust
/// checks on that very file), with the `options` record a link kept, and put its
/// bodies in the linked component `comp` in place of the ones it has: its features, the
/// components and placements made below it, and what refers to them go, and the board is built
/// again in `comp`, which keeps its own placements, its name and its link (whose feature moves to
/// the new one). Nothing changes when the board can't be read or built.
pub(super) fn replace_kicad(s: &mut Session, comp: u64, board: &str, bytes: Vec<u8>, record: &Value) -> Result<KicadReplaced> {
    let options = kicad_options(record, "component.update_links")?;
    let KicadRead { imported, bytes, refused, .. } = board_from_bytes(board.to_string(), bytes, &options, &KicadPaths::current())?;
    let old_name = s.doc.links.get(&comp).and_then(|l| s.doc.feature(l.feature)).map(|f| f.name.clone());
    let warnings = imported.feature.warnings.clone();
    let before = DesignSnapshot::of(s);
    let built = (|| -> Result<u64> {
        s.doc_mut().remove_component_contents(comp)?;
        let top_occ = s.doc.occurrence_of(comp).map(|o| o.id);
        let feature = imported.feature;
        let feature_name = old_name.filter(|n| !n.trim().is_empty()).unwrap_or(feature.name);
        let tree = if imported.plan.places.is_empty() { import::Tree::Flat(None) } else { import::Tree::Mesh(&imported.plan) };
        let (id, placed) = import::add_into_component(s, comp, top_occ, feature.kind, &feature_name, feature.body_names, &[], &[], &[], tree, false)?;
        if let Some(step) = imported.board_step {
            import::add_step_in_component(s, comp, "board.step", step, &feature_name)?;
        }
        add_kicad_component_steps(s, &placed, imported.component_steps)?;
        let source_names = s.doc.feature(id).map(|f| f.body_names.clone()).unwrap_or_default();
        if let Some(link) = s.doc_mut().links.get_mut(&comp) {
            link.feature = id;
            link.source_names = source_names;
        }
        Ok(id)
    })();
    match built {
        Ok(_) => {
            let mut warnings = warnings;
            if !refused.is_empty() {
                let folders = refused.iter().map(|f| format!("`{f}`")).collect::<Vec<_>>().join(", ");
                warnings.push(format!("component models in {folders} are outside the folders this agent may use, so those components have no model"));
            }
            Ok(KicadReplaced { digest: solidcraft_doc::DesignLink::file_digest(&bytes), warnings })
        }
        Err(e) => {
            before.restore(s);
            Err(e)
        }
    }
}

/// Move an import's component so that the board's lower-left corner `corner` sits at the origin,
/// contents and all: the occurrence takes the shift, so the design's Z = 0 stays the board's top.
fn at_origin(s: &mut Session, placed: &import::Placed, corner: [f64; 2]) {
    let Some(occurrence) = placed.occurrence else { return };
    let shift = solidcraft_doc::rigid(
        solidcraft_values::Vec3::new(-corner[0], -corner[1], 0.0),
        solidcraft_values::Vec3::ZERO,
        solidcraft_values::Vec3::Z,
        0.0,
    );
    if let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.id == occurrence) {
        o.transform = shift;
    }
    s.refresh();
}

/// What a KiCad model reference's `${…}`/`%…%`/`$…` variables can resolve to on this machine.
///
/// The names are the board's, not ours: a board drawn in KiCad 8 says `${KICAD8_3DMODEL_DIR}`
/// while KiCad 10 may be installed, so the version in a name decides nothing. A variable is
/// looked up in the shell first (it wins), then in the project's own `text_variables` (more
/// specific than a machine-wide setting), then in KiCad's own variable table (Preferences →
/// Configure Paths, which is the only place KiCad defines them on Linux: it sets no environment
/// variable), and any `KICAD<n>_3DMODEL_DIR`/`KISYS3DMOD` finally lands in the 3D library that is
/// actually installed here. A value may name further variables as `${NAME}`.
#[derive(Clone, Default)]
struct KicadPaths {
    /// `text_variables` of the board's `.kicad_pro` ([`KicadPaths::for_board`]).
    project: Vec<(String, String)>,
    configured: Vec<(String, String)>,
    library: Option<std::path::PathBuf>,
}

impl KicadPaths {
    fn current() -> Self {
        Self { project: Vec::new(), configured: kicad_configured_variables(), library: installed_kicad_3dmodel_dir() }
    }

    /// These paths with the variables of the project beside `board_path`. A project that is
    /// missing, refused or malformed defines none.
    ///
    /// The project is looked for in the case the board's own extension is written in, then the
    /// other one: a case-sensitive filesystem has `DEMO.KICAD_PRO` beside `DEMO.KICAD_PCB` only.
    fn for_board(&self, board_path: &str) -> Self {
        let board = std::path::Path::new(board_path);
        let upper = board.extension().is_some_and(|e| e.to_str().is_some_and(|e| e.eq_ignore_ascii_case("kicad_pcb") && e != "kicad_pcb"));
        let names = if upper { ["KICAD_PRO", "kicad_pro"] } else { ["kicad_pro", "KICAD_PRO"] };
        let project = names
            .iter()
            .map(|extension| board.with_extension(extension).to_string_lossy().into_owned())
            .find(|path| solidcraft_io::vfs::is_file(path));
        let bytes = project.map(|project| {
            solidcraft_io::vfs::check_design_path(&project, Some(board_path)).and_then(|()| solidcraft_io::vfs::read(&project, 16 << 20))
        });
        Self { project: bytes.and_then(std::result::Result::ok).map(|bytes| kicad_project_variables_of(&bytes)).unwrap_or_default(), ..self.clone() }
    }

    fn get(&self, name: &str) -> Option<String> {
        if let Ok(value) = std::env::var(name)
            && !value.is_empty()
        {
            return Some(value);
        }
        // KiCad's text variable names are case-sensitive.
        if let Some((_, value)) = self.project.iter().find(|(key, _)| key == name) {
            return Some(value.clone());
        }
        if let Some((_, value)) = self.configured.iter().find(|(key, value)| key.eq_ignore_ascii_case(name) && !value.is_empty()) {
            return Some(value.clone());
        }
        if is_kicad_3dmodel_variable(name) {
            return self.library.as_ref().map(|dir| dir.to_string_lossy().into_owned());
        }
        None
    }

    /// The value of the variable `name`, with the `${…}` references inside it put in. `depth`
    /// stops a cycle, and `budget` stops values that name each other many times over.
    fn value(&self, name: &str, model_dir: &std::path::Path, depth: usize, budget: &mut usize) -> std::io::Result<String> {
        if name == "KIPRJMOD" {
            return Ok(model_dir.to_string_lossy().into_owned());
        }
        let unresolved = || {
            // Every model that names the variable has a warning with its name.
            let mut shown: String = name.chars().take(60).collect();
            if shown.len() < name.len() {
                shown.push('…');
            }
            std::io::Error::new(std::io::ErrorKind::NotFound, format!("unresolved environment variable `{shown}`"))
        };
        if depth >= MAX_KICAD_VARIABLE_DEPTH {
            return Err(unresolved());
        }
        *budget = budget.checked_sub(1).ok_or_else(unresolved)?;
        let value = self.get(name).ok_or_else(unresolved)?;
        let mut rest = value.as_str();
        let mut out = String::new();
        // Only `${…}` is read inside a value: a lone `$` or `%` can be part of a folder's name.
        while let Some((before, after)) = rest.split_once("${") {
            let Some((inner, after)) = after.split_once('}') else { break };
            out.push_str(before);
            out.push_str(&self.value(inner, model_dir, depth + 1, budget)?);
            if out.len() > MAX_KICAD_VARIABLE_BYTES {
                return Err(unresolved());
            }
            rest = after;
        }
        out.push_str(rest);
        if out.len() > MAX_KICAD_VARIABLE_BYTES {
            return Err(unresolved());
        }
        Ok(out)
    }

    /// The folders a board's model references may lead to even when an agent's scope does not
    /// hold them: KiCad's 3D model library as installed here, and what the shell and KiCad's own
    /// variable table say its model variables are. All of them are the machine's own settings,
    /// never the board's.
    fn libraries(&self) -> Vec<std::path::PathBuf> {
        let mut folders: Vec<std::path::PathBuf> = self.library.iter().cloned().collect();
        // `vars_os`: an unrelated variable that is not Unicode must not panic an import.
        let shell = std::env::vars_os().filter_map(|(name, value)| Some((name.into_string().ok()?, std::path::PathBuf::from(value))));
        let configured = self.configured.iter().map(|(name, value)| (name.clone(), std::path::PathBuf::from(value)));
        folders.extend(
            shell.chain(configured).filter(|(name, value)| is_kicad_3dmodel_variable(name) && !value.as_os_str().is_empty()).map(|(_, value)| value),
        );
        folders.dedup();
        folders
    }

    fn resolve(&self, path: &str, model_dir: &std::path::Path) -> std::io::Result<String> {
        let mut budget = MAX_KICAD_VARIABLE_USES;
        let mut expanded = String::with_capacity(path.len());
        let mut chars = path.chars().peekable();
        while let Some(ch) = chars.next() {
            let name = match ch {
                '$' if chars.peek() == Some(&'{') => {
                    chars.next();
                    Some(read_kicad_env_name(&mut chars, '}')?)
                }
                '%' => Some(read_kicad_env_name(&mut chars, '%')?),
                '$' => {
                    let mut name = String::new();
                    while chars.peek().is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_') {
                        if let Some(c) = chars.next() {
                            name.push(c);
                        }
                    }
                    if name.is_empty() {
                        expanded.push('$');
                        continue;
                    }
                    Some(name)
                }
                _ => None,
            };
            if let Some(name) = name {
                if name.is_empty() {
                    return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "empty environment variable in model path"));
                }
                expanded.push_str(&self.value(&name, model_dir, 0, &mut budget)?);
                if expanded.len() > MAX_KICAD_VARIABLE_BYTES {
                    return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "model path is too long once its variables are put in"));
                }
            } else {
                expanded.push(ch);
            }
        }
        if expanded.len() > MAX_KICAD_VARIABLE_BYTES {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "model path is too long once its variables are put in"));
        }
        let resolved = std::path::Path::new(&expanded);
        let resolved = if resolved.is_absolute() { resolved.to_path_buf() } else { model_dir.join(resolved) };
        Ok(resolved.to_string_lossy().into_owned())
    }
}

/// How deeply variables may name variables in a model path, how many may be put into one path,
/// and how many bytes a project variable's name or value, and the resulting path, may have (the
/// longest path Linux opens).
const MAX_KICAD_VARIABLE_DEPTH: usize = 8;
const MAX_KICAD_VARIABLE_USES: usize = 64;
const MAX_KICAD_VARIABLE_BYTES: usize = 4096;

/// The `text_variables` table of a `.kicad_pro`, as text; anything unexpected, or too long to be
/// part of a path, is no variable.
fn kicad_project_variables_of(bytes: &[u8]) -> Vec<(String, String)> {
    let Ok(json) = serde_json::from_slice::<Value>(bytes) else { return Vec::new() };
    let Some(vars) = json.get("text_variables").and_then(Value::as_object) else { return Vec::new() };
    vars.iter()
        .filter_map(|(name, value)| value.as_str().filter(|text| !text.is_empty()).map(|text| (name, text)))
        .filter(|(name, text)| name.len() <= MAX_KICAD_VARIABLE_BYTES && text.len() <= MAX_KICAD_VARIABLE_BYTES)
        .take(256)
        .map(|(name, text)| (name.clone(), text.to_string()))
        .collect()
}

/// KiCad's own variable table — `environment.vars` in `kicad_common.json` — from the newest
/// KiCad configured here: `~/.config/kicad/<version>` on Linux (`$XDG_CONFIG_HOME` when set),
/// `%APPDATA%\kicad\<version>` on Windows, `~/Library/Preferences/kicad/<version>` on macOS.
#[cfg(target_arch = "wasm32")]
fn kicad_configured_variables() -> Vec<(String, String)> {
    // The browser has no KiCad installed and no folders to list.
    Vec::new()
}

#[cfg(not(target_arch = "wasm32"))]
fn kicad_configured_variables() -> Vec<(String, String)> {
    let mut roots = Vec::new();
    #[cfg(target_os = "windows")]
    if let Some(app_data) = std::env::var_os("APPDATA") {
        roots.push(std::path::PathBuf::from(app_data).join("kicad"));
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(std::path::PathBuf::from(home).join("Library").join("Preferences").join("kicad"));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(config) = std::env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
            roots.push(std::path::PathBuf::from(config).join("kicad"));
        } else if let Some(home) = std::env::var_os("HOME") {
            roots.push(std::path::PathBuf::from(home).join(".config").join("kicad"));
        }
    }
    for root in roots {
        // The newest configured version is the one whose paths apply; older ones are kept as a
        // fallback for a variable the newest no longer defines.
        let mut versions: Vec<(u32, u32, std::path::PathBuf)> = std::fs::read_dir(&root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let mut pieces = name.split('.').map(|piece| piece.parse::<u32>().unwrap_or(u32::MAX));
                let version = (pieces.next()?, pieces.next().unwrap_or(0));
                (version.0 != u32::MAX && entry.path().is_dir()).then(|| (version.0, version.1, entry.path()))
            })
            .collect();
        versions.sort_by_key(|a| std::cmp::Reverse((a.0, a.1)));
        versions.push((0, 0, root));
        let mut variables: Vec<(String, String)> = Vec::new();
        for (_, _, dir) in versions {
            let Ok(bytes) = solidcraft_io::vfs::read(&dir.join("kicad_common.json").to_string_lossy(), 16 << 20) else { continue };
            for (key, value) in kicad_variables_of(&bytes) {
                if !variables.iter().any(|(name, _)| name.eq_ignore_ascii_case(&key)) {
                    variables.push((key, value));
                }
            }
        }
        if !variables.is_empty() {
            return variables;
        }
    }
    Vec::new()
}

/// The `environment.vars` table of a `kicad_common.json`, as text. Anything unexpected in the
/// file (a missing table, a number or `null` where a path belongs) simply is not a variable.
/// (The browser reads no KiCad settings, so there this is only the tests' entry point.)
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn kicad_variables_of(bytes: &[u8]) -> Vec<(String, String)> {
    let Ok(json) = serde_json::from_slice::<Value>(bytes) else { return Vec::new() };
    let Some(vars) = json.get("environment").and_then(|e| e.get("vars")).and_then(Value::as_object) else { return Vec::new() };
    vars.iter()
        .filter_map(|(name, value)| value.as_str().filter(|text| !text.is_empty()).map(|text| (name.clone(), text.to_string())))
        .take(256)
        .collect()
}

/// Read a footprint's model. KiCad's 3D library ships each model in one format at a time — the
/// KiCad 10 packages have no VRML at all, while a board drawn with older footprints still names
/// `….wrl` — so a reference to a file that is not here is answered by the model of the same name
/// in another format we can read, which is what KiCad's own 3D viewer does.
fn read_kicad_model(path: &str, access: &KicadModelAccess) -> std::io::Result<solidcraft_io::KicadModelFile> {
    let named = std::path::Path::new(path);
    let missing = match read_kicad_model_file(named, access) {
        Ok(bytes) => return Ok(solidcraft_io::KicadModelFile { path: path.to_string(), bytes }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => error,
        Err(error) => return Err(error),
    };
    let Some(stem) = named.file_stem() else { return Err(missing) };
    let Some(dir) = named.parent() else { return Err(missing) };
    let format = named.extension().and_then(|e| e.to_str()).unwrap_or("");
    // KiCad 10's zipped STEP comes after VRML, so a board that already found a `….wrl` keeps it,
    // and in both spellings, as the file system may tell `….stpZ` from `….stpz`.
    for other in ["step", "stp", "wrl", "stpZ", "stpz"] {
        if other == format {
            continue;
        }
        // Not `with_extension`: a model named `DIP-14_W7.62mm` has `62mm` as its extension.
        let mut name = stem.to_os_string();
        name.push(".");
        name.push(other);
        let candidate = dir.join(name);
        if let Ok(bytes) = read_kicad_model_file(&candidate, access) {
            return Ok(solidcraft_io::KicadModelFile { path: candidate.to_string_lossy().into_owned(), bytes });
        }
    }
    Err(missing)
}

/// What a board's model files may be read from, beyond the folders an agent's scope holds.
struct KicadModelAccess<'a> {
    /// The board the models belong to: the network location it came from counts as allowed.
    board: &'a str,
    /// KiCad's 3D model library folders ([`KicadPaths::libraries`]).
    libraries: &'a [std::path::PathBuf],
}

/// The file extensions of the models KiCad's 3D library holds (any case).
const KICAD_MODEL_EXTENSIONS: &[&str] = &["wrl", "wrz", "step", "stp", "stpz"];

fn read_kicad_model_file(path: &std::path::Path, access: &KicadModelAccess) -> std::io::Result<Vec<u8>> {
    let text = path.to_string_lossy();
    let limit = if solidcraft_io::is_vrml_path(&text) { solidcraft_io::MAX_VRML_BYTES } else { solidcraft_io::MAX_STEP_BYTES };
    // A board names its models; they follow the same rule as any other path a document names,
    // except that a model of KiCad's own 3D library is readable when the agent opened the board:
    // the agent was handed the board, the library is public and read-only, and nothing but model
    // files can be reached that way. Any other folder stays refused (`--allow-path` adds it).
    match solidcraft_io::vfs::check_design_path(&text, Some(access.board)) {
        Ok(()) => solidcraft_io::vfs::read(&text, limit),
        Err(refused) => solidcraft_io::vfs::read_in_library(&text, access.libraries, KICAD_MODEL_EXTENSIONS, limit).unwrap_or(Err(refused)),
    }
}

fn is_kicad_3dmodel_variable(name: &str) -> bool {
    if name == "KISYS3DMOD" {
        return true;
    }
    name.strip_prefix("KICAD")
        .and_then(|version| version.strip_suffix("_3DMODEL_DIR"))
        .is_some_and(|version| !version.is_empty() && version.bytes().all(|byte| byte.is_ascii_digit()))
}

fn installed_kicad_3dmodel_dir() -> Option<std::path::PathBuf> {
    // Told, not inferred: none of the platforms below is the browser, and there it stays empty.
    let mut candidates: Vec<((u32, u32), std::path::PathBuf)> = Vec::new();
    #[cfg(target_os = "windows")]
    {
        for variable in ["ProgramFiles", "ProgramFiles(x86)"] {
            let Some(program_files) = std::env::var_os(variable) else { continue };
            let install_root = std::path::PathBuf::from(program_files).join("KiCad");
            let direct = install_root.join("share").join("kicad").join("3dmodels");
            if direct.is_dir() {
                candidates.push(((0_u32, 0_u32), direct));
            }
            let Ok(entries) = std::fs::read_dir(&install_root) else { continue };
            for entry in entries.flatten() {
                let name = entry.file_name();
                let version_text = name.to_string_lossy();
                let mut pieces = version_text.split('.').map(|piece| piece.parse::<u32>().unwrap_or(0));
                let version = (pieces.next().unwrap_or(0), pieces.next().unwrap_or(0));
                let models = entry.path().join("share").join("kicad").join("3dmodels");
                if version.0 > 0 && models.is_dir() {
                    candidates.push((version, models));
                }
            }
        }
    }
    #[cfg(target_os = "macos")]
    candidates.extend([((0, 0), std::path::PathBuf::from("/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels"))]);
    #[cfg(all(unix, not(target_os = "macos")))]
    candidates.extend([
        ((0, 0), std::path::PathBuf::from("/usr/share/kicad/3dmodels")),
        ((0, 0), std::path::PathBuf::from("/usr/local/share/kicad/3dmodels")),
    ]);
    candidates.sort_by_key(|(version, _)| *version);
    candidates.into_iter().rev().map(|(_, path)| path).find(|path| path.is_dir())
}

fn read_kicad_env_name(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, delimiter: char) -> std::io::Result<String> {
    let mut name = String::new();
    for ch in chars.by_ref() {
        if ch == delimiter {
            if name.is_empty() {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "empty environment variable in model path"));
            }
            return Ok(name);
        }
        name.push(ch);
    }
    Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "unterminated environment variable in model path"))
}

fn open(s: &mut Session, p: &Value) -> Result<Value> {
    // The window opens the tab and takes the option off before this runs (see `new_doc`).
    if p.get("new_tab").and_then(Value::as_bool) == Some(true) {
        return Err(bad("doc.open", NEW_TAB_NEEDS_TABS));
    }
    let path = path_arg(p, "doc.open")?;
    if p.get("body_index").is_some_and(|v| !v.is_null())
        && (!solidcraft_io::StepReader::SolidCraft.supports_body_selection(path) || str_(p, "format").is_some())
    {
        return Err(bad("doc.open", BODY_INDEX_FILE_MESSAGE));
    }
    if p.get("tab").is_some_and(|v| !v.is_null() && v.as_u64().is_none()) {
        return Err(bad("doc.open", "`tab` must be a whole number, 0 or more"));
    }
    // A file SolidCraft does not read itself opens with the installed importer that claims its
    // extension; `format` picks an importer even for a file SolidCraft reads.
    let format = str_(p, "format");
    let drawing = super::drawing_import_command(path);
    let svg_placement = p.get("svg_placement").filter(|v| !v.is_null());
    if svg_placement.is_some() && (drawing != Some("sketch.insert_svg") || format.is_some()) {
        return Err(bad("doc.open", "`svg_placement` applies to SolidCraft's SVG reader only"));
    }
    if format.is_some() || !reads_natively(path) {
        if let Some(importer) = crate::plugin::importer_for(s, path, format)? {
            let options = p.get("options").filter(|o| !o.is_null()).cloned().unwrap_or_else(|| json!({}));
            return reply(OpenResult::Imported(crate::plugin::import_file(s, &importer, path, &options)?));
        }
        if let Some(why) = solidcraft_io::step_package::unread_kind(path) {
            return Err(bad("doc.open", format!("{path}: {why}")));
        }
    } else if p.get("options").is_some_and(|v| !v.is_null()) {
        return Err(bad("doc.open", "`options` applies to files an importer plugin opens"));
    }
    if !formats::takes(path, "names") && p.get("names").is_some_and(|v| !v.is_null()) {
        return Err(bad("doc.open", "`names` applies to STEP and IGES files only"));
    }
    if !formats::takes(path, "up") && p.get("up").is_some_and(|v| !v.is_null()) {
        return Err(bad("doc.open", "`up` applies to STEP, IGES, glTF and OpenUSD files only"));
    }
    if !solidcraft_io::is_mesh_path(path) && p.get("origin").is_some_and(|v| !v.is_null()) {
        return Err(bad("doc.open", "`origin` applies to 3MF, STL, OBJ and glTF files only"));
    }
    let geometry = usd_geometry(p, path, "doc.open")?;
    if solidcraft_io::is_drawing_path(path) {
        return open_drawing_file(s, p, path);
    }
    if let Some(command) = drawing {
        let stem = std::path::Path::new(path).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| "Untitled".into());
        let mut fresh = Session::new(Document::new(&stem));
        fresh.set_validation(s.validation());
        let mut params = json!({"path": path});
        if let Some(placement) = svg_placement {
            let placement = placement.as_object().ok_or_else(|| bad("doc.open", "`svg_placement` must be an object"))?;
            for key in ["at", "scale", "angle", "align", "dpi", "simplify"] {
                if let Some(value) = placement.get(key).filter(|v| !v.is_null()) {
                    params[key] = value.clone();
                }
            }
        }
        let made: DrawingInserted = reply_from(fresh.execute(command, &params)?, command)?;
        fresh.undo.clear();
        s.replace_design(fresh);
        return reply(OpenResult::Drawing(OpenedDrawing {
            sketch: made.sketch,
            created_sketch: made.created_sketch,
            curves: made.curves,
            texts: made.texts,
            info: made.info,
            path: path.to_string(),
            name: s.doc.name.clone(),
            features: s.doc.features.len(),
            errors: s.model.results.iter().filter(|r| r.error.is_some()).count(),
            param_warnings: Vec::new(),
        }));
    }
    if solidcraft_io::is_point_cloud_path(path) {
        // A new, unsaved design holding the points.
        let stem = std::path::Path::new(path).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| "Untitled".into());
        let mut fresh = Session::new(Document::new(&stem));
        let mut q = serde_json::Map::new();
        q.insert("path".into(), json!(path));
        for k in ["units", "max_points"] {
            if let Some(v) = p.get(k) {
                q.insert(k.into(), v.clone());
            }
        }
        let r: CloudInserted = reply_from(fresh.execute("pointcloud.insert", &Value::Object(q))?, "pointcloud.insert")?;
        fresh.undo.clear();
        s.replace_design(fresh);
        return reply(OpenResult::PointCloud(OpenedPointCloud {
            path: path.to_string(),
            features: 0,
            errors: 0,
            cloud: r.cloud,
            points: r.points,
            source_points: r.source_points,
            bounds: r.bounds,
            warnings: r.warnings,
            param_warnings: Vec::new(),
        }));
    }
    if solidcraft_io::is_step_path(path) || solidcraft_io::is_mesh_path(path) || solidcraft_io::is_kicad_path(path) {
        // Split a STEP assembly to linked `.sc` files, then open the top assembly as a design.
        if split_step::is_step_file(path) {
            let mut options = step_options(p, "doc.open")?;
            if split_step::read_split_flags(p, "doc.open", &mut options)? {
                let folder = split_step::split_folder_of(path, &options)?;
                let overwrite = split_step::read_overwrite(p, "doc.open")?;
                let written = split_step::write(path, &options, &folder, overwrite, s.validation())?;
                let mut open_again = json!({"path": written.root.to_string_lossy()});
                for key in ["read_only", "verify", "linked_bodies", "new_tab", "tab"] {
                    if let Some(v) = p.get(key).filter(|v| !v.is_null()) {
                        open_again[key] = v.clone();
                    }
                }
                let mut result = match open(s, &open_again) {
                    Ok(result) => result,
                    Err(e) => return Err(split_step::rollback_after(&written, e)),
                };
                split_step::annotate(&mut result, &written);
                return Ok(result);
            }
        }
        // A new, unsaved design holding the file's bodies.
        let stem = import::file_stem_name(std::path::Path::new(path)).unwrap_or_else(|| "Untitled".into());
        let (mut fresh, mut r) = if solidcraft_io::is_kicad_path(path) {
            // KiCad is read into a fresh design here, as a mesh file is.
            let mut fresh = Session::new(Document::new(&stem));
            fresh.set_validation(s.validation());
            let r = add_kicad(&mut fresh, path, None, &kicad_options(p, "doc.open")?, true)?;
            // The caller named this board: Update Links may read it again in this session.
            if let Some(board) = r["board_path"].as_str() {
                super::component_link::allow_linked_file(s, std::path::Path::new(board));
            }
            (fresh, r)
        } else if solidcraft_io::is_step_path(path) {
            open_step(path, p, import_cache().as_ref(), s.validation())?
        } else {
            let mut fresh = Session::new(Document::new(&stem));
            fresh.set_validation(s.validation());
            // `units` is checked on either route: an OpenUSD file states its own.
            let units = mesh_units(p, path, "doc.open")?;
            let r = if geometry == solidcraft_io::UsdGeometry::Exact {
                add_usd_exact(&mut fresh, path, None, mesh_up(p, path, "doc.open")?, mesh_origin(p, "doc.open")?)?
            } else {
                add_mesh(&mut fresh, path, None, mesh_up(p, path, "doc.open")?, units, mesh_origin(p, "doc.open")?, None)?
            };
            (fresh, r)
        };
        // A script's next command works on the parts as their check left them, whether the file was
        // read now or its import was kept (#38276). Before the design is replaced: that stops the
        // session's token, which the wait polls.
        if s.answers_import_checks() {
            add_import_check_warnings(&mut fresh, &s.stop_token(), &mut r);
        }
        // The design is the file: its component is the one being worked in.
        if let Some(c) = r["component"].as_u64() {
            fresh.active_component = c;
            fresh.active_occurrence_path = Some(fresh.doc.first_path(c));
        }
        fresh.undo.clear();
        fresh.opened_from_import();
        s.replace_design(fresh);
        let errors = s.model.results.iter().filter(|r| r.error.is_some()).count();
        let r: ImportedFile = reply_from(r, "the import")?;
        return reply(OpenResult::File(OpenedFile {
            path: path.to_string(),
            features: s.doc.features.len(),
            errors,
            bodies: r.bodies,
            warnings: r.warnings,
            component: r.component,
            component_name: r.component_name,
            occurrence: r.occurrence,
            subcomponents: r.subcomponents,
            rigid_members: r.rigid_members,
            stand_up: r.stand_up,
            system: r.system,
            exporter: r.exporter,
            exporter_up: r.exporter_up,
            moved_to_origin: r.moved_to_origin,
            content_sha256: r.content_sha256,
            import_reused: r.import_reused,
            representations: r.representations,
            pmi: r.pmi,
            history: r.history,
            features_added: r.features_added,
            board_path: r.board_path,
            board_solid: r.board_solid,
            param_warnings: Vec::new(),
        }));
    }
    let read_only = bool_(p, "read_only").unwrap_or(false);
    let verify = bool_(p, "verify").unwrap_or(false);
    // One reading of the file gives the document, the model (none for a signed file: it is
    // evaluated from its timeline, never from a cache the signature does not cover), the
    // provenance records and the signature check.
    // A window (which is given a stale model to show) opens another build's model at once, and
    // is shown a signed file's.
    let windowed = s.open_stale.is_some();
    let (mut file, mut unread) = read_design(s, path, verify, windowed)?;
    let disk = file.disk;
    let mut doc = file.doc;
    // The model this build kept the last time it had to rebuild this design, when the file keeps
    // none it can take ([`OpenedEvaluation`]).
    let has_model = file.model.is_some() || file.signed || !reuse_kept(p)?;
    let checked = OpenChecks {
        report: if verify { file.report } else { None },
        chain: file.chain,
        link_warning: super::design_link::component_link_open_warning(&doc, path),
    };
    let which = super::component_link::LinkedRead::read(p, "doc.open")?;
    let mut linked = restore_linked_inputs(&mut doc, Some(path), s.validation(), which);
    let kept = OpenedEvaluation::find(path, file.content.as_deref(), has_model, windowed, &mut doc, s.validation());
    let kept_current = kept.as_ref().is_some_and(|k| k.model.is_some() && k.current);
    // The file's cache from another build is used below only when this build kept no model for
    // the design, or did not take it: it is read then (#29815).
    if !kept_current {
        read_stale(&mut file.stale, &mut unread, &mut file.unread);
    }
    // Bodies whose saved shape cannot be read: the design keeps the bytes and the open tells of
    // them. Before the design becomes a session's, so keeping them is no edit.
    solidcraft_doc::unread_body::add(&mut doc.unread_bodies, &file.unread);
    // Leap before you look: in a window, the model another build computed for this design (its
    // file's cache, else one an earlier build kept here) is the design's model at once, and this
    // build rebuilds it beside the window when the window is idle ([`stale_model_taken`]).
    let leap = windowed && file.model.is_none() && !kept_current && stale_model_taken();
    let another = file.stale.as_ref().or_else(|| kept.as_ref().and_then(|k| k.model.as_ref())).filter(|_| leap);
    let from_file = another.is_some() && file.stale.is_some();
    // A model too large for its file has states left out (#3220), whose features are evaluated again
    // before it is the design's, whichever build saved it. Where that takes long, a window shows the
    // design as saved meanwhile, view-only (#41291).
    let long = file.model.as_ref().or(another).filter(|model| windowed && model.left_out_ms() >= SHOWN_MEANWHILE_MS);
    if let Some(provisional) = long.and_then(|model| Session::provisional_showing(doc.clone(), model)) {
        show_meanwhile(s, provisional, path, &checked, disk);
    }
    let (leapt, doc) = match another {
        Some(model) => match Session::opened_from_another_build(doc, model, s.validation()) {
            Ok(session) => (Some(session), None),
            Err(doc) => (None, Some(*doc)),
        },
        None => (None, Some(doc)),
    };
    let rebuild = leapt.is_some();
    let mut opened = match (leapt, doc) {
        (Some(session), _) => session,
        (None, Some(doc)) => {
            // Otherwise another build's model is shown view-only while this build evaluates the
            // design, when the caller asked to be given it. Not when this build kept its own. A
            // signed file's final state likewise: its signature does not cover it, so it is only
            // shown.
            let provisional = match (file.stale.as_ref(), file.shown.as_ref()) {
                _ if kept_current => None,
                (Some(stale), _) => Session::provisional_from(doc.clone(), stale),
                (None, Some(shown)) => Session::provisional_showing(doc.clone(), shown),
                (None, None) => None,
            };
            if let Some(provisional) = provisional {
                show_meanwhile(s, provisional, path, &checked, disk);
            }
            let saved = file.model.as_ref().or_else(|| kept.as_ref().filter(|k| k.current).and_then(|k| k.model.as_ref()));
            Session::opened_validating(doc, saved, s.validation())
        }
        (None, None) => return Err(EngineError::Other(format!("{path}: the design could not be opened"))),
    };
    // A kept model this open did not take (one kept under another check mode) is no reason to
    // leave the file's model uncompared: the design was evaluated here.
    let kept_taken = kept_current && opened.model.recomputed == 0;
    // As for a STEP file above, before the design is replaced, kept or compared.
    if s.answers_import_checks() && !settle_opened_imports(&mut opened, &s.stop_token()) {
        linked.push(IMPORT_CHECK_WAIT_STOPPED.to_string());
    }
    if !kept_taken && unread.is_some() {
        read_stale(&mut file.stale, &mut unread, &mut file.unread);
        opened.keep_unread_bodies(&file.unread);
    }
    // Another build's model taken as it is is never kept as this build's, even when it evaluated
    // the features whose state a thinned file left out: its rebuild beside the window decides.
    // Nor one of a design with a body that could not be read: the next open must tell of it again.
    let kept = kept.filter(|_| file.unread.is_empty());
    let keep = if rebuild { None } else { OpenedEvaluation::settle(&mut opened, kept) };
    let mut opened = opened.located_with(Some(path), checked.chain.clone());
    // The pieces a join of an older design split a body into, named as that design has them, and the
    // faces of its rounds, named as today. One taken as saved is looked at when its rebuild ends.
    if !rebuild && (opened.doc.pieces_named_before || opened.doc.rounds_named_before) {
        read_stale(&mut file.stale, &mut unread, &mut file.unread);
        linked.extend(super::piece_names::settle_pieces(&mut opened, file.stale.as_ref()));
    }
    // A kept model was kept only where the rebuild matched the file's stale model: nothing to
    // compare again. A model taken as it is is compared when its rebuild ends
    // ([`Session::settle_recheck`]).
    let compare = !rebuild && !kept_taken;
    // Nor with a model saved while its checks ran ([`solidcraft_doc::SavedModel::is_unchecked`]).
    linked.extend(solidcraft_doc::occurrence_mirror::moving_after_open(&opened.doc, Some(&opened.model.state())));
    // A signed file's model is only shown: what it shows is always rebuilt.
    let unread = if file.signed { &[][..] } else { &file.unread };
    let saved = file.stale.as_ref().filter(|m| compare && !m.is_unchecked());
    // Without one, the sketches are compared with those the file stores; not before the rebuild, which
    // compares them itself.
    if saved.is_none() && !rebuild {
        linked.extend(super::open_saved_model::stored_sketches_differing(&opened));
    }
    let (reply, compared) = opened_design(s, opened, path, read_only, disk, checked, linked, saved, unread)?;
    super::component_link::settle_old_links(s);
    if let Some(keep) = keep.filter(|_| compared == Compared::Same) {
        keep.write(s);
    }
    if rebuild {
        s.recheck = match file.stale {
            Some(saved) if from_file && !saved.is_unchecked() => {
                super::open_saved_model::Recheck::start(s.doc.clone(), Some(saved), s.model.state(), s.validation())
            }
            // A model saved while its checks ran is no model to keep a body as, but still says how the
            // design's pieces were named (#37253). One kept here doesn't: the build that kept it may
            // have had to guess too.
            stale => {
                let names = stale.map(std::sync::Arc::new);
                super::open_saved_model::Recheck::start_named(s.doc.clone(), names, s.model.state(), s.validation())
            }
        };
    }
    Ok(reply)
}

/// A design whose left-out features took this long to evaluate is shown while they are evaluated again.
const SHOWN_MEANWHILE_MS: f64 = 1000.0;

/// Give the window that asked for it ([`Session::open_stale`]) the view-only design to show while the
/// design at `path` is evaluated: once for each open.
fn show_meanwhile(s: &mut Session, provisional: Session, path: &str, checked: &OpenChecks, disk: Option<solidcraft_io::design_lock::FileStamp>) {
    let Some(show) = s.open_stale.take() else { return };
    let mut provisional = provisional.located_with(Some(path), checked.chain.clone());
    provisional.disk = disk;
    show(provisional);
}

/// Whether a window opens a design from the model another build computed for it (its
/// file's cache from another version, or the same version on another operating system, with the
/// same kernel by name, for exactly this document; or a model an earlier build kept here) as it
/// is, ready to edit, while this build rebuilds it beside the window once the window is idle
/// ([`Session::settle_recheck`]). Nothing in what decides it changes from one daily build to the
/// next: the cache's format and producer, the kernel's name, the document. A feature that failed
/// in that build is tried again by that rebuild. A design with an imported file too: this
/// version's reader may number its bodies otherwise (#13382), which the rebuild settles before it
/// evaluates, as an open that rebuilds first does. `SOLIDCRAFT_NO_MODEL_CACHE` takes none.
pub(super) fn stale_model_taken() -> bool {
    solidcraft_geom::env::var_os("NO_MODEL_CACHE").is_none()
}

/// `doc.open`'s `reuse_import` for a design: false neither takes nor keeps the model this build
/// kept for it ([`OpenedEvaluation`]).
pub(super) fn reuse_kept(p: &Value) -> Result<bool> {
    match p.get("reuse_import") {
        None | Some(Value::Null) => Ok(true),
        Some(Value::Bool(reuse)) => Ok(*reuse),
        _ => Err(bad("doc.open", "`reuse_import` must be a boolean")),
    }
}

/// Restore omitted imports before matching picks against a kept model. Their inputs are
/// part of the feature fingerprints checked by [`OpenedEvaluation::find`].
fn restore_linked_inputs(
    doc: &mut Document,
    path: Option<&str>,
    validation: solidcraft_kernel::Validation,
    which: super::component_link::LinkedRead,
) -> Vec<String> {
    super::component_link::resolve_design_links(doc, path);
    super::component_link::read_left_out_bodies(doc, path, validation, which)
}

/// The folder in the local import cache ([`import_cache`]) that keeps the models of designs
/// opened here ([`OpenedEvaluation`]), so they never push the imports out, nor these them.
const OPENED_DESIGNS: &str = "opened-designs";

/// The model this build evaluated for a design whose file keeps none it can take (another
/// version saved it, or saved it without one): kept in the local import cache ([`import_cache`],
/// disposable application data) the first time an open rebuilds the design, so every later open
/// of the same design in this build takes it instead of rebuilding again. The design file is
/// never written and the design is not changed: a save writes the model cache into the file as
/// it always has. `SOLIDCRAFT_NO_MODEL_CACHE` keeps and takes none.
pub(super) struct OpenedEvaluation {
    cache: solidcraft_io::ImportCache,
    key: String,
    /// The model kept, when there is one the open takes.
    pub(super) model: Option<solidcraft_doc::SavedModel>,
    /// Whether this build computed it; else an earlier one did, and a window takes it while
    /// this build rebuilds the design beside it ([`Session::settle_recheck`]).
    pub(super) current: bool,
}

impl OpenedEvaluation {
    /// The kept evaluation of the design read from `path`, named by what its file holds
    /// (`content`, [`solidcraft_io::DesignFile::content`]): the design is never written out
    /// again for it, an imported file with it (#29795). `None` when the file keeps a model this
    /// build takes (`has_model`, or a signed file, whose signature covers no cache), or no local
    /// cache is kept. One an earlier build kept is taken only in a window (`windowed`) and as
    /// [`stale_model_taken`] says: a script's open evaluates with this build.
    pub(super) fn find(
        path: &str,
        content: Option<&str>,
        has_model: bool,
        windowed: bool,
        doc: &mut Document,
        validation: solidcraft_kernel::Validation,
    ) -> Option<Self> {
        if has_model {
            return None;
        }
        let cache = import_cache().filter(|_| solidcraft_geom::env::var_os("NO_MODEL_CACHE").is_none())?.within(OPENED_DESIGNS).keep_other_builds();
        let file = super::design_link::absolute(std::path::Path::new(path));
        let key = solidcraft_io::ImportCache::design_key(content?, &file.to_string_lossy());
        let (model, current) = match cache.read_design_with_model(&key) {
            Some((model, _, _)) if super::kept_body::holds_both(doc, &model) => (None, false),
            Some((model, true, checked)) => {
                // The file still has the old picks. Resolve them on the kept states and take
                // the new names only if this build already evaluated exactly that design.
                if checked.validation() == validation
                    && checked.heals() == solidcraft_kernel::heals_tolerance_defects()
                    && let Some(renamed) = solidcraft_doc::old_cap_names::renamed(doc, &checked)
                {
                    if checked.is_current(&renamed) {
                        *doc = renamed;
                    } else {
                        // The first open also pinned names absent from the file, e.g. the
                        // second body of a cut. Check against the original fingerprints,
                        // since pinning updates the working model's fingerprints.
                        let mut pinned = Session::with_model(std::sync::Arc::new(renamed), Default::default(), checked.clone());
                        pinned.pin_body_names();
                        if checked.is_current(&pinned.doc) {
                            doc.clone_from(&pinned.doc);
                        }
                    }
                }
                (Some(model), true)
            }
            Some((model, false, _)) if windowed && stale_model_taken() => (Some(model), false),
            _ => (None, false),
        };
        Some(OpenedEvaluation { cache, key, model, current })
    }

    /// Settle the cap names of `opened` and give the model to keep with them (#40124). A join's
    /// pieces still need the file's own saved names and warnings on every open (#37253):
    /// [`super::piece_names::settle_pieces`], after [`Session::located_with`].
    pub(super) fn settle(opened: &mut Session, kept: Option<Self>) -> Option<KeepOpened> {
        let caps_settled = super::cap_names::settle(opened);
        kept.and_then(|k| k.prepare(opened, caps_settled))
    }

    /// Keep a model evaluated here, unless cancelled partway through its timeline. `opened` is not
    /// [`Session::located_with`] yet: that stores body names an older design lacks in the design,
    /// and a model kept for the design with them is not taken for the one its file has, so every
    /// open rebuilt it (#38967). The next open stores them again.
    fn prepare(self, opened: &Session, caps_settled: bool) -> Option<KeepOpened> {
        // A model this build kept before settlement still has the old fingerprints.
        // The stepped open takes the model out of the entry, leaving `current` set.
        let keep = if self.current { caps_settled } else { self.model.is_none() };
        if !keep || opened.model.recomputed == 0 || solidcraft_doc::progress::cancelled() {
            return None;
        }
        // Which piece of a body a cut first split here kept its name, and which one has it after a
        // join that stores no record yet, is stored from this evaluation alone: a kept model does
        // not say it.
        let decides_piece = |r: &solidcraft_doc::FeatureResult| {
            r.state.name_kept_by(r.id).is_some()
                && opened.doc.feature(r.id).is_some_and(|f| {
                    f.name_kept_by.as_ref().is_some_and(Vec::is_empty) || super::piece_names::first_record(&opened.doc, f, &r.state).is_some()
                })
        };
        if opened.model.results.iter().any(decides_piece) {
            return None;
        }
        let (saved, pending) = saved_geometry_now(opened, &opened.doc)?;
        Some(KeepOpened { cache: self.cache, key: self.key, doc: (*opened.doc).clone(), saved, pending })
    }
}

/// A model an open evaluated, to keep ([`OpenedEvaluation::prepare`]).
pub(super) struct KeepOpened {
    cache: solidcraft_io::ImportCache,
    key: String,
    doc: Document,
    saved: solidcraft_doc::SavedModel,
    pending: solidcraft_doc::PendingChecks,
}

impl KeepOpened {
    /// Keep it once the design is open in `s`, on a thread of its own once its imports' checks
    /// end: the open does not wait for it. The caller asks only when no body came out otherwise
    /// than the file has it ([`opened_design`]), or the next open would not say so. And only when
    /// the open left the design as it was read: one that changed it (a rebuild that differs from
    /// the file's stale model keeps the saved bodies in new features, an unsaved change) is opened
    /// as before the next time. A read-only design changed so has nothing unsaved, but its change
    /// is an undo step ([`super::open_saved_model::keep_saved_model`]): the rebuild kept here is
    /// not what it shows. Nor an older design whose sheets' facing may have to be told each time
    /// it is opened.
    pub(super) fn write(self, s: &Session) {
        if s.is_dirty() || !s.undo.is_empty() || super::open_saved_facing::may_be_told(&s.doc, &s.model) {
            return;
        }
        let pending = self.pending;
        self.cache.write_after(self.key, self.doc, self.saved, json!({}), move |saved| pending.settle(saved));
    }
}

/// Wait for the models kept for designs this process opened to be written ([`OpenedEvaluation`]):
/// a command-line run that ends at once still leaves them for the next one.
pub fn wait_for_kept_designs() {
    if let Some(cache) = import_cache() {
        cache.within(OPENED_DESIGNS).wait_for_writes();
    }
}

/// `doc.open` with a drawing file (`.scdwg`): the design it draws opens as `doc.open` opens it,
/// with the drawing in it and open (`drawing.open_file`); the reply says so as `drawing_file`.
fn open_drawing_file(s: &mut Session, p: &Value, path: &str) -> Result<Value> {
    let cmd = "doc.open";
    let drawing = super::drawing_file::read(cmd, path)?;
    let design = super::drawing_file::drawn_design(&drawing, path)
        .filter(|design| solidcraft_io::is_design_path(design))
        .ok_or_else(|| bad(cmd, format!("{path}: the drawing names no design file to draw")))?;
    super::drawing_file::check_drawn(&drawing, &design, path).map_err(|e| bad(cmd, format!("{path}: the design it draws: {e}")))?;
    let mut again = p.clone();
    if let Some(params) = again.as_object_mut() {
        params.insert("path".into(), json!(design));
    }
    let mut result = open(s, &again)?;
    let joined = super::drawing_file::attach(cmd, s, path, drawing)?;
    if let Some(reply) = result.as_object_mut() {
        reply.insert("drawing_file".into(), serde_json::to_value(joined).map_err(|e| bad(cmd, e.to_string()))?);
    }
    Ok(result)
}

/// Whether running `command` with `params` runs an installed importer plugin's code:
/// `file.import` always does; `doc.open` does for a file an installed, enabled importer opens
/// (one SolidCraft doesn't read itself, or any file with `format`). Reads manifests only.
pub fn runs_plugin_importer(s: &Session, command: &str, params: &Value) -> bool {
    if command.eq_ignore_ascii_case("file.import") {
        return true;
    }
    if command.eq_ignore_ascii_case("file.insert_step") {
        let Some(path) = params.get("path").and_then(Value::as_str) else { return false };
        return !solidcraft_io::is_step_path(path) && !matches!(crate::plugin::importer_for(s, path, str_(params, "format")), Ok(None));
    }
    if command.eq_ignore_ascii_case("component.insert_design") {
        let Some(path) = params.get("path").and_then(Value::as_str) else { return false };
        return !matches!(super::component_link::insert_importer(s, params, path), Ok(None));
    }
    if command.eq_ignore_ascii_case("component.update_links") {
        // Update Links reads again with the importer a link recorded, so it runs that plugin.
        return s.doc.links.values().any(|link| link.importer.as_ref().is_some_and(|i| !i.is_kicad()));
    }
    if !command.eq_ignore_ascii_case("doc.open") {
        return false;
    }
    let Some(path) = params.get("path").and_then(Value::as_str) else { return false };
    let format = params.get("format").and_then(Value::as_str);
    // An ambiguous claim is refused before any plugin runs; anything else that names an
    // importer would run it.
    (format.is_some() || !reads_natively(path)) && !matches!(crate::plugin::importer_for(s, path, format), Ok(None))
}

/// Whether `file.export` selects an installed exporter plugin instead of a native writer.
/// Reads manifests only, using the same explicit-format and extension precedence as export.
pub fn runs_plugin_exporter(s: &Session, command: &str, params: &Value) -> bool {
    if !command.eq_ignore_ascii_case("file.export") {
        return false;
    }
    let Some(path) = params.get("path").and_then(Value::as_str) else { return false };
    match params.get("format").and_then(Value::as_str) {
        Some(format) if format.contains('.') => crate::plugin::exporters(s).iter().any(|e| e.id == format),
        None if Format::from_name(path).is_err() => !matches!(crate::plugin::exporter_for(s, path, None), Ok(None)),
        _ => false,
    }
}

/// SolidCraft opens this file with its own readers (a design, drawing, CAD, mesh or point cloud file).
fn reads_natively(path: &str) -> bool {
    let extension = std::path::Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    super::drawing_import_command(path).is_some()
        || solidcraft_io::is_kicad_path(path)
        // Before the lists of single extensions: a STEP file packed with GZip ends in two.
        || solidcraft_io::is_step_file_path(path)
        || solidcraft_io::formats::open_extensions(true).iter().any(|e| e.eq_ignore_ascii_case(&extension))
        || extension == "json"
        || solidcraft_io::is_design_ext(&extension)
        || solidcraft_io::is_drawing_path(path)
}

/// For SolidCraft's own lock file (`.~<design>.lock`, #5467): what it is and which design to open,
/// with the computer that has that design open while the lock is fresh (#22924). `None` for any
/// other file, one only named like a lock, or a path this caller may not read.
fn lock_file_advice(path: &str) -> Option<EngineError> {
    solidcraft_io::vfs::check(path).ok()?;
    let file = std::path::Path::new(path);
    let name = file.file_name()?.to_str()?.strip_prefix(".~")?.strip_suffix(".lock")?;
    let lock = solidcraft_io::design_lock::read(&file.with_file_name(name))?;
    let now = solidcraft_io::design_lock::now_secs();
    let held = !lock.is_stale(now) && !matches!(lock.status(now), solidcraft_io::design_lock::LockStatus::Stale(_));
    let holder = if held { format!(" (open in SolidCraft on {})", lock.host) } else { String::new() };
    Some(EngineError::Other(format!("{path}: this is SolidCraft's lock file for {name}{holder}. Open {name} instead.")))
}

/// For an OBJ's material library (`.mtl`, written beside every OBJ export): that it holds only the
/// materials of an OBJ model and that the `.obj` is the file to open, naming the one beside it
/// when the caller may see it there (#34300). Outside the caller's folders, the scope's refusal
/// (which says how to allow the folder) instead. `None` for any other extension.
fn material_library_advice(path: &str) -> Option<EngineError> {
    let file = std::path::Path::new(path);
    if !file.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("mtl")) {
        return None;
    }
    if let Err(refusal) = solidcraft_io::vfs::check(path) {
        return Some(EngineError::Other(refusal.to_string()));
    }
    // A folder named like the model is not it: only a file counts, so `plane.OBJ` is still found.
    let beside = ["obj", "OBJ"].into_iter().map(|ext| file.with_extension(ext)).find(|obj| solidcraft_io::vfs::is_file(&obj.to_string_lossy()));
    let open = match beside.as_ref().and_then(|obj| obj.file_name()) {
        Some(name) => format!("Open {} beside it instead.", name.to_string_lossy()),
        None => "Open the .obj file it goes with instead.".to_string(),
    };
    Some(EngineError::Other(format!("{path}: this is a material library, which holds only the materials of an OBJ model. {open}")))
}

/// Whether `path`, one the caller may read, names nothing at all: not a file that is there and
/// cannot be reached.
fn nothing_at(path: &str) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return matches!(std::fs::metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound);
    #[cfg(target_arch = "wasm32")]
    return !solidcraft_io::vfs::exists(path);
}

/// Why a file read as a design could not be: with a design's own extension, what the reader said;
/// with any other, that SolidCraft does not open that kind of file (#18465). A file of another
/// CAD program reaches the design reader because nothing else claims it, and its words about a
/// "design container" or an environment resource say nothing of that. An importer plugin can add
/// support for the format (Preferences › Plugins) (#19238). A path that names no file is said to
/// be not found, whatever its extension (#28160). The reader's words follow only where they say
/// something of the file: not for one that is no design at all (#33751).
fn unreadable_design(path: &str, error: &solidcraft_io::IoError) -> EngineError {
    if let Some(error) = lock_file_advice(path) {
        return error;
    }
    // A path with nothing at it is not a file of an unknown kind (#28160). Only said of a path
    // this caller may read: outside its folders the reader's refusal stands, and inside them a
    // folder that is not there is named by the check. A file that is there and cannot be
    // reached (no permission) keeps the reader's words.
    match solidcraft_io::vfs::check(path) {
        Ok(()) if nothing_at(path) => return EngineError::Other(format!("{path}: file not found")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return EngineError::Other(error.to_string()),
        _ => {}
    }
    if let Some(error) = material_library_advice(path) {
        return error;
    }
    let extension = std::path::Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or_default();
    if solidcraft_io::is_design_path(path) || solidcraft_io::is_drawing_path(path) {
        return EngineError::Other(format!("{path}: {error}"));
    }
    let reason = if matches!(error, solidcraft_io::IoError::NotADesign(_)) { String::new() } else { format!(" ({error})") };
    let kind = if extension.is_empty() { "this file".to_string() } else { format!(".{extension} files") };
    EngineError::Other(format!(
        "{path}: SolidCraft can't open {kind}; export STEP (or another format it opens) from the program that made it, or an importer plugin can add this format (Preferences › Plugins){reason}"
    ))
}

/// Read the design file at `path` for `doc.open`, under its file's name if it has none of its own.
/// With `show`, for a window: a signed file's model cache is read too, to show
/// ([`solidcraft_io::DesignFile::shown`]). Another build's model cache comes unread, for the open
/// to read where it uses it ([`read_stale`]).
fn read_design(s: &mut Session, path: &str, verify: bool, show: bool) -> Result<(solidcraft_io::DesignFile, Option<solidcraft_io::UnreadStale>)> {
    let preview = s.open_preview.take();
    let file = solidcraft_io::read_design_file_to_open(path, preview, verify, show);
    let (mut file, unread) = file.map_err(|e| unreadable_design(path, &e))?;
    if let Some(stem) = default_name_for(&file.doc.name, path) {
        file.doc.name = stem;
    }
    // A kept rebuild lets both doc.open and the stepped open skip comparing it with the
    // file's saved model. Key that decision by the comparison code too (#39355), without
    // reading the stale bodies on a hit. With no saved model, keep the shared key with --in.
    if (unread.is_some() || file.stale.is_some())
        && let Some(content) = &mut file.content
    {
        *content = format!("compared:{}:{content}", env!("SOLIDCRAFT_OPEN_COMPARISON"));
    }
    Ok((file, unread))
}

/// Read another build's model cache the open left unread into `stale`, as reading the file at
/// once would have given it (#29815).
/// The bodies of it that cannot be read go into `lost`.
fn read_stale(
    stale: &mut Option<solidcraft_doc::SavedModel>,
    unread: &mut Option<solidcraft_io::UnreadStale>,
    lost: &mut Vec<solidcraft_doc::unread_body::UnreadBody>,
) {
    if let Some(unread) = unread.take() {
        #[cfg(test)]
        STALE_READS.with(|n| n.set(n.get() + 1));
        (*stale, *lost) = unread.read();
    }
}

#[cfg(test)]
thread_local! {
    // How many stale model caches opens read (`read_stale`).
    static STALE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What came of comparing an opened design with the model saved in its file.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Compared {
    /// Nothing to say: every body is as it was saved, or there was nothing to compare.
    Same,
    /// The open said something of it. The rebuild is then not kept for the next open
    /// ([`KeepOpened::write`]), which would take it without comparing and say nothing: a linked
    /// component's body is shown as rebuilt and leaves the design as it was read.
    Told,
}

/// The checks performed on the staged open worker before the design lands in the session.
struct OpenChecks {
    report: Option<solidcraft_io::ProvenanceReport>,
    chain: Option<solidcraft_io::ProvenanceChain>,
    link_warning: Option<String>,
}

/// `doc.open` of a design: `opened`, the design read from `path` and evaluated, takes `s`'s
/// place, and the reply says what it is. With it, whether the design came out as in `saved`, the
/// model it is compared with: one that did not is compared, and said, the next time too, so its
/// model is not kept ([`KeepOpened`]).
#[allow(clippy::too_many_arguments)]
fn opened_design(
    s: &mut Session,
    opened: Session,
    path: &str,
    read_only: bool,
    disk: Option<solidcraft_io::design_lock::FileStamp>,
    checked: OpenChecks,
    linked: Vec<String>,
    saved: Option<&solidcraft_doc::SavedModel>,
    unread: &[solidcraft_doc::unread_body::UnreadBody],
) -> Result<(Value, Compared)> {
    // A file read-only on disk (a PDM marks checked-in files so) opens as `read_only` does: Save
    // asks for a new file instead of replacing it.
    let on_disk = !read_only && solidcraft_io::safe_write::is_read_only_on_disk(std::path::Path::new(path));
    let read_only = read_only || on_disk;
    s.replace_design(opened);
    s.disk = disk;
    s.read_only = read_only;
    // Both from the reading the design came from (`read_design`): the signature check, when it
    // was asked for, is the check of these bytes.
    s.provenance_chain = checked.chain;
    s.provenance = checked.report;
    // A design saved with print faces (by an older version, or with them kept) opens without
    // them when they are not kept (#11512). The rest of it opens as saved, and dropping them is
    // neither an unsaved change nor a step to undo.
    let print_faces_left_out: Vec<String> = if !s.keep_print_faces && !s.doc.print_faces.is_empty() {
        let left_out = super::print_face::bodies_with_print_faces(s);
        s.doc_mut().print_faces.clear();
        s.mark_saved();
        left_out
    } else {
        Vec::new()
    };
    // A saved model another build computed: a body the rebuild changed is kept as it was saved.
    let kept = saved.map(|saved| super::open_saved_model::keep_saved_model(s, saved)).unwrap_or_default();
    let compared = if kept.is_empty() { Compared::Same } else { Compared::Told };
    let unread = super::unread_saved::notices(s, unread);
    // Built on another kernel route than this run's: what differs here (`kernel_stamp`). It opens
    // all the same.
    let kernel = solidcraft_doc::kernel_stamp::differences(s.doc.kernel.as_ref(), &s.model);
    let errors = s.model.results.iter().filter(|r| r.error.is_some()).count();
    let now = solidcraft_io::design_lock::now_secs();
    // A lock left behind by an app that is gone is cleared before the question of who has the
    // design open, and the reply says so (#24214).
    let stale_lock = stale_lock_warning(path, read_only, now);
    let open_elsewhere = solidcraft_io::design_lock::held_elsewhere(std::path::Path::new(path), now).map(|lock| OpenElsewhere {
        host: lock.host,
        user: lock.user,
        app: lock.app,
        opened: lock.opened,
    });
    let reply = reply(OpenResult::Design(OpenedDesign {
        path: path.to_string(),
        features: s.doc.features.len(),
        errors,
        name: s.doc.name.clone(),
        read_only: read_only.then_some(true),
        read_only_on_disk: on_disk.then_some(true),
        open_elsewhere,
        newer_file: s.doc.newer_file.as_ref().map(|file| NewerFileReport {
            format: file.format,
            reads_up_to: file.reads_up_to,
            unknown_changes: file.unknown_changes.clone(),
            not_understood: file.not_understood.clone(),
            notice: file.notice(),
        }),
        warnings: opened_warnings(
            checked.link_warning.as_ref(),
            s.doc.newer_file.as_ref().map(|file| file.warnings()),
            s.doc
                .load_warnings
                .iter()
                .cloned()
                .chain(s.doc.plugin_data.warnings())
                .chain(linked)
                .chain(lost_imported_bodies(s, s.doc.links.values().map(|link| link.feature)))
                .chain(unread)
                .chain(kept)
                .chain(kernel)
                .collect(),
            stale_lock,
        ),
        link_warning: checked.link_warning,
        print_faces_left_out,
        signature: s.provenance.as_ref().map(signature_report),
        drawing_file: None,
        param_warnings: Vec::new(),
    }))?;
    Ok((reply, compared))
}

/// `doc.open`'s warnings: what the design's links say, a newer file's, then what reading the
/// bodies of linked designs said (`linked`, of a design saved without them), then what became
/// of a stale lock (`stale`).
fn opened_warnings(link: Option<&String>, newer: Option<Vec<String>>, linked: Vec<String>, stale: Option<String>) -> Option<Vec<String>> {
    let warnings: Vec<String> = link.cloned().into_iter().chain(newer.into_iter().flatten()).chain(linked).chain(stale).collect();
    (!warnings.is_empty()).then_some(warnings)
}

/// Current import refusals for the given features, with each feature's name and the import's
/// own body and reason. Historical read notices are not losses on this evaluation. A host open
/// asks for its linked Imports; evaluating a linked source asks for every Import in that source,
/// since a body lost there never reaches the host's records or import report.
pub(super) fn lost_imported_bodies(s: &Session, features: impl IntoIterator<Item = u64>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for feature in features {
        let Some(report) = s.model.result(feature).and_then(|r| r.import_report.as_deref()) else { continue };
        let name = s.doc.feature(feature).map_or("", |f| f.name.as_str());
        for issue in report.issues.iter().filter(|i| solidcraft_doc::import_defects::lost_kind(i.kind)) {
            let said = format!("{name}: {}", issue.detail);
            if !out.contains(&said) {
                out.push(said);
            }
        }
    }
    out
}

/// What `doc.open` says about a stale lock file beside the design at `path` (the app that wrote it
/// is gone: its process ended, its pid now belongs to another program, or it was not refreshed
/// for too long), `None` when there is none. A live lock, one that can't be judged, and this
/// app's own are never touched. The stale lock is removed, unless the design is opened read-only
/// or the caller may not change that file; the desktop app writes its own lock next, replacing a
/// file atomically.
fn stale_lock_warning(path: &str, read_only: bool, now: u64) -> Option<String> {
    use solidcraft_io::design_lock as lock;
    let design = std::path::Path::new(path);
    let (found, reason) = lock::stale_lock(design, now)?;
    let who = if found.user.is_empty() { found.host.clone() } else { format!("{} ({})", found.host, found.user) };
    let description = format!("A stale lock on {path} was left by {who}, pid {}: {}", found.pid, reason.describe());
    if read_only {
        return Some(format!("{description}; it was left in place because the design is open read-only"));
    }
    let lock_file = lock::lock_path(design);
    if let Err(e) = solidcraft_io::vfs::check_design_path(&lock_file.to_string_lossy(), Some(path)) {
        return Some(format!("{description}; it was not removed ({e})"));
    }
    match lock::reclaim_stale(design, now) {
        Ok(Some(_)) => Some(format!("{description}; it was removed")),
        // Refreshed or replaced since: it is no longer stale, and was left alone.
        Ok(None) => None,
        Err(e) => Some(format!("{description}; it could not be removed ({e})")),
    }
}

/// `doc.open`'s reply, as JSON.
fn reply(result: OpenResult) -> Result<Value> {
    serde_json::to_value(result).map_err(|e| EngineError::Other(format!("doc.open: {e}")))
}

/// What a command takes from the reply of the command that did the work (`from`).
pub(super) fn reply_from<T: serde::de::DeserializeOwned>(reply: Value, from: &str) -> Result<T> {
    serde_json::from_value(reply).map_err(|e| EngineError::Other(format!("the reply of {from} cannot be read: {e}")))
}

/// What `sketch.insert_dxf` and `sketch.insert_svg` reply, as far as `doc.open` passes it on.
#[derive(serde::Deserialize)]
struct DrawingInserted {
    sketch: u64,
    #[serde(default)]
    created_sketch: Option<u64>,
    curves: usize,
    texts: usize,
    #[serde(default)]
    info: Value,
}

/// What `pointcloud.insert` replies, as far as `doc.open` passes it on.
#[derive(serde::Deserialize)]
struct CloudInserted {
    cloud: solidcraft_doc::ids::ObjectId,
    points: usize,
    source_points: u64,
    #[serde(default)]
    bounds: Option<[[f64; 3]; 2]>,
    warnings: Vec<String>,
}

/// What an import (`add_step`, `add_mesh`) replies, as far as `doc.open` passes it on.
#[derive(serde::Deserialize)]
struct ImportedFile {
    bodies: Vec<String>,
    warnings: Vec<String>,
    component: u64,
    component_name: String,
    #[serde(default)]
    occurrence: Option<u64>,
    #[serde(default)]
    subcomponents: Option<usize>,
    #[serde(default)]
    rigid_members: Option<usize>,
    #[serde(default)]
    stand_up: Option<u64>,
    #[serde(default)]
    system: Option<String>,
    #[serde(default)]
    exporter: Option<String>,
    #[serde(default)]
    exporter_up: Option<String>,
    #[serde(default)]
    moved_to_origin: Option<Vec<f64>>,
    #[serde(default)]
    content_sha256: Option<String>,
    #[serde(default)]
    import_reused: Option<bool>,
    #[serde(default)]
    representations: Vec<crate::schema::insert_step::StepRepresentation>,
    #[serde(default)]
    pmi: Option<crate::schema::insert_step::PmiRead>,
    /// FreeCAD only: the rebuilt history (`features`) or the sketches (`sketches`) came in.
    #[serde(default)]
    history: Option<String>,
    /// With `history`: the ids of the features it added.
    #[serde(default)]
    features_added: Option<Vec<u64>>,
    #[serde(default)]
    board_path: Option<String>,
    #[serde(default)]
    board_solid: Option<bool>,
}

/// The name a design never given one by its user is shown under.
const DEFAULT_NAME: &str = "Untitled";

/// A design still under the default name takes its file's name (`bracket.sc` →
/// "bracket"); a name the user chose is kept. `None` when nothing changes.
fn default_name_for(name: &str, path: &str) -> Option<String> {
    let name = name.trim();
    if !name.is_empty() && name != DEFAULT_NAME {
        return None;
    }
    let stem = std::path::Path::new(path).file_stem()?.to_string_lossy().trim().to_string();
    (!stem.is_empty()).then_some(stem)
}

/// The name a design takes when saved to `path`, if it changes. A design with no name of its
/// own takes the file's ([`default_name_for`]). Otherwise a name the user chose is kept, while
/// a borrowed one — taken from the file it was saved as before (#1710), from a sample, or from
/// a file that stored another design's name — follows a Save As to the new file's name, so
/// after Save As the open design *is* the new file (#4907). A plain Save to the same file
/// never renames, however its path is spelt (`dir/./part.sc`, #27594).
fn saved_name(name: &str, old_path: Option<&str>, path: &str, user_named: bool) -> Option<String> {
    if let Some(stem) = default_name_for(name, path) {
        return Some(stem);
    }
    if user_named {
        return None;
    }
    let stem = |p: &str| std::path::Path::new(p).file_stem().map(|x| x.to_string_lossy().trim().to_string()).filter(|x| !x.is_empty());
    let new = stem(path)?;
    let own_file = old_path.is_some_and(|old| solidcraft_io::vfs::same_path_text(old, path));
    (!own_file && name.trim() != new).then_some(new)
}

/// Rename the design, and the undo and redo states that still carry the old name, so undo
/// does not bring the default name back and leave the design looking changed.
fn rename_design(s: &mut Session, from: &str, to: &str) {
    let token_current = s.design_token_is_current();
    // A prepared world is keyed by the document's Arc. Changing only its name
    // must not make an opted-in save lose warm geometry and display caches.
    // Retag only a cache that already matches: cold or stale placements stay so.
    let model = s.model.state();
    let keep_world = s.world_cache.lock().ok().is_some_and(|cache| cache.as_ref().is_some_and(|cache| cache.matches(s, &model)));
    s.doc_mut().name = to.to_string();
    // An open sketch's entry finds its place in the history by these states' addresses
    // (Finish folds the edit, Cancel checks the history): it follows the renamed copies.
    let mut renamed: Vec<(*const solidcraft_doc::Document, std::sync::Arc<solidcraft_doc::Document>)> = Vec::new();
    for snap in s.undo.iter_mut().chain(s.redo.iter_mut()) {
        if snap.doc.name == from {
            let old = std::sync::Arc::as_ptr(&snap.doc);
            if let Some((_, new)) = renamed.iter().find(|(known, _)| *known == old) {
                snap.doc = new.clone();
            } else {
                std::sync::Arc::make_mut(&mut snap.doc).name = to.to_string();
                renamed.push((old, snap.doc.clone()));
            }
        }
    }
    let follow = |doc: &mut std::sync::Arc<solidcraft_doc::Document>| match renamed.iter().find(|(old, _)| *old == std::sync::Arc::as_ptr(doc)) {
        Some((_, new)) => *doc = new.clone(),
        None if doc.name == from => std::sync::Arc::make_mut(doc).name = to.to_string(),
        None => {}
    };
    for entry in s.undo.iter_mut().chain(s.redo.iter_mut()).filter_map(|snap| snap.sketch_entry.as_mut()).chain(s.sketch_entry.as_mut()) {
        follow(&mut entry.doc);
        if let Some(top) = entry.undo_top.as_mut() {
            follow(top);
        }
    }
    // Annotate mode's entry finds its place the same way.
    if let Some(entry) = s.mode.as_mut() {
        follow(&mut entry.doc);
        if let Some(top) = entry.undo_top.as_mut() {
            follow(top);
        }
    }
    if keep_world
        && let Ok(mut cache) = s.world_cache.lock()
        && let Some(cache) = cache.as_mut()
    {
        cache.doc = std::sync::Arc::clone(&s.doc);
    }
    if token_current {
        s.follow_design_token();
    }
}

/// The kind of file `doc.open` reads `path` as when that is not a design, by its extension. A
/// design saved under such a name would not open again as the design (#9745).
fn other_file_kind(path: &str) -> Option<&'static str> {
    if solidcraft_io::is_template_path(path) && !solidcraft_io::is_drawing_path(path) {
        return Some("a SolidCraft drawing template");
    }
    match formats::target_of(path)? {
        ImportTarget::Brep => Some("a STEP or other CAD exchange file"),
        ImportTarget::Mesh => Some("a mesh"),
        ImportTarget::Sketch => Some("a 2D drawing"),
        ImportTarget::PointCloud => Some("a point cloud"),
        ImportTarget::Drawing => Some("a SolidCraft drawing"),
        ImportTarget::Design | ImportTarget::Kicad => None,
    }
}

/// Refuse to save a design under a name [`other_file_kind`] opens as another kind of file,
/// pointing to `file.export` when that writes the format.
fn check_design_name(cmd: &str, path: &str) -> Result<()> {
    let Some(kind) = other_file_kind(path) else { return Ok(()) };
    let ext = std::path::Path::new(path).extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
    let export = if solidcraft_io::Format::from_name(&ext).is_ok() { format!(", or write a .{ext} file with file.export") } else { String::new() };
    Err(bad(cmd, format!("{path}: a .{ext} file opens as {kind}, not as a design; save the design as .{}{export}", solidcraft_io::DESIGN_EXT)))
}

/// The folder a save of `path` would write into when it is gone, else `None`. A design path that
/// is a link is followed to where the write lands, so a link into a deleted folder is named
/// too; only a folder the system reports as not found counts, never one it refuses to show
/// (a permission error is left to the write's own error). A scoped save is refused first by
/// `vfs::check`, which names the folder (#33816).
#[cfg(not(target_arch = "wasm32"))]
fn missing_save_folder(path: &str) -> Option<String> {
    let given = std::path::Path::new(path);
    let mut target = given.to_path_buf();
    if std::fs::symlink_metadata(given).is_ok_and(|m| m.file_type().is_symlink())
        && let Ok(link) = std::fs::read_link(given)
    {
        target = if link.is_absolute() { link } else { given.parent().map_or(link.clone(), |parent| parent.join(&link)) };
    }
    let folder = target.parent().filter(|p| !p.as_os_str().is_empty())?;
    match std::fs::metadata(folder) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => folder.to_str().map(str::to_string),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn write(
    s: &mut Session,
    cmd: &str,
    path: &str,
    format: &str,
    compression: &str,
    cache_level: Option<u8>,
    preview: bool,
    cache: bool,
    linked_bodies: Option<bool>,
    overwrite: bool,
    sign: bool,
    signing_key: Option<&str>,
) -> Result<Value> {
    // A path outside the agent's folders says so first, whatever its name.
    solidcraft_io::vfs::check(path).map_err(|e| EngineError::Other(e.to_string()))?;
    if s.forms_prototype.is_some() {
        return Err(bad(cmd, "finish or cancel the active Form before saving the design"));
    }
    check_design_name(cmd, path)?;
    // A folder that is gone (a scratch folder the system cleared, a drive taken away) is named,
    // rather than answered with the bare operating-system error of the write (#33816). A host's
    // save (a browser's) writes nothing here: its folders are the host's own, not this disk's.
    #[cfg(not(target_arch = "wasm32"))]
    if !host_saving(s)
        && let Some(folder) = missing_save_folder(path)
    {
        return Err(bad(cmd, format!("the folder {folder} no longer exists: give another `path` (file.save_as), or create the folder")));
    }
    // Worked out once, for every part of the save.
    let own_file = s.saves_own_file(path);
    s.own_file_save = Some(own_file);
    let save = OwnFileSave(&mut *s);
    let saved = write_design(save.0, path, format, compression, cache_level, preview, cache, linked_bodies, overwrite, sign, signing_key);
    drop(save);
    if saved.is_ok() {
        s.saved_to_another_file = !own_file;
    }
    saved
}

/// A running save's hold on [`Session::own_file_save`]: let go of however the save ends, also by a
/// panic, after which the session is used on.
pub(super) struct OwnFileSave<'a>(pub(super) &'a mut Session);

impl Drop for OwnFileSave<'_> {
    fn drop(&mut self) {
        self.0.own_file_save = None;
    }
}

/// [`write`] once the path and the folder are fine and [`Session::own_file_save`] is set.
#[allow(clippy::too_many_arguments)]
fn write_design(
    s: &mut Session,
    path: &str,
    format: &str,
    compression: &str,
    cache_level: Option<u8>,
    preview: bool,
    cache: bool,
    linked_bodies: Option<bool>,
    overwrite: bool,
    sign: bool,
    signing_key: Option<&str>,
) -> Result<Value> {
    check_plugin_data_destination(s, path, true)?;
    // A move not captured yet isn't in the document a file holds: refuse, rather than write the
    // file without it and say nothing (#9736). The app asks the Capture Position question first.
    // An exploded view shown saves as before: its placements aren't the design's.
    if s.moved_uncaptured() {
        // Not the parts a shown view moves beside them.
        let own = s.uncaptured_moves();
        let moved: Vec<&str> = s.doc.occurrences.iter().filter(|o| own.contains_key(&o.id)).map(|o| o.name.as_str()).collect();
        return Err(EngineError::Other(format!(
            "{path}: {} moved and not captured yet; component.capture_position keeps the move and component.revert_position puts it back, then save",
            moved.join(", ")
        )));
    }
    // The version of the design's own file this save may replace: checked here, before the work of
    // making the bytes, and again by the write itself.
    let mut expected = None;
    // The design's own file however it is spelt (`dir/./part.sc`, `PART.sc` where case is ignored).
    if s.path.as_deref().is_some_and(|own| solidcraft_io::vfs::same_file(own, path)) {
        if s.read_only {
            return Err(EngineError::Other(format!("{path}: the design was opened read-only; save it to another file with file.save_as")));
        }
        if !overwrite && s.disk_changed() {
            return Err(EngineError::FileChangedOnDisk(path.to_owned()));
        }
        expected = s.disk.filter(|_| !overwrite);
    }
    // A file marked read-only on disk (a PDM marks checked-in files so) is never replaced: Unix
    // would let the rename through. Refused before the drawings or the backup are written.
    if !host_saving(s) && solidcraft_io::safe_write::is_read_only_on_disk(std::path::Path::new(path)) {
        return Err(EngineError::Other(format!("{path}: the file is read-only on disk; save it to another file with file.save_as")));
    }
    // A check that stops at a link graph limit does not refuse the save; the reply says so, as
    // opening the saved file will.
    let mut link_warning = None;
    if s.path.as_deref() != Some(path)
        && !s.doc.links.is_empty()
        && !super::design_link::check_written_component_cycles(
            path,
            s.doc.links.values().map(|link| super::design_link::rebase(&link.path, s.path.as_deref(), path)).collect(),
            None,
        )?
    {
        let name = std::path::Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or(path);
        link_warning = Some(solidcraft_ui_text::format_with_shared_english("document.link_check_incomplete", &[("name", name)]));
    }
    // Saving an unnamed or borrowed-named design to a new file names it after that file
    // (not an undoable edit); a name the user chose is kept (#4907).
    let renamed = saved_name(&s.doc.name, s.path.as_deref(), path, s.user_named).map(|stem| (s.doc.name.clone(), stem));
    if let Some((from, to)) = &renamed {
        rename_design(s, from, to);
    }
    // The design keeps the choice for its later saves; a save that fails leaves it as it was.
    let kept = s.linked_bodies;
    s.linked_bodies = linked_bodies.unwrap_or(kept);
    // The save's own level, else the design's, else the default; a level given here is this
    // save's alone, and nothing is shown or asked about it (#19988).
    let level = solidcraft_io::saved_model_level(cache_level, s.doc.metadata.cache_level(), None);
    let mut r =
        solidcraft_io::with_saved_model_level(Some(level), || write_file(s, path, format, compression, preview, cache, sign, signing_key, expected));
    // The full check of each body (with the face pairs the per-feature check leaves out): a
    // failure warns, naming what it found, and the save stands (the owner's ruling of 2026-12-09).
    // With Certify Geometry off the save writes the model as built, its unchecked faces marked,
    // and runs no full check: the per-feature check ran on each feature (decision 35).
    if let Ok(reply) = r.as_mut()
        && let Some(reply) = reply.as_object_mut()
        && s.doc.certify_geometry
    {
        let checks = full_checks(s, &[]);
        let undecided: Vec<Value> = checks.iter().filter_map(|(name, found)| undecided_line(name, found.as_ref())).map(Value::String).collect();
        if !undecided.is_empty() {
            reply.insert("full_check_undecided".into(), Value::Array(undecided));
        }
        let found: Vec<String> = checks.iter().filter_map(|(name, found)| full_check_line(name, found.as_ref())).collect();
        if !found.is_empty() {
            if let Value::Array(warnings) = reply.entry("warnings").or_insert_with(|| Value::Array(Vec::new())) {
                warnings.extend(found.iter().cloned().map(Value::String));
            }
            reply.insert("full_check".into(), Value::Array(found.into_iter().map(Value::String).collect()));
        }
    }
    if let (Ok(reply), Some(warning)) = (r.as_mut(), link_warning)
        && let Some(reply) = reply.as_object_mut()
    {
        // Last among the warnings: the desktop shows the first other warning as an error.
        match reply.entry("warnings").or_insert_with(|| Value::Array(Vec::new())) {
            Value::Array(warnings) => warnings.push(Value::String(warning.clone())),
            other => *other = Value::Array(vec![Value::String(warning.clone())]),
        }
        reply.insert("link_warning".into(), Value::String(warning));
    }
    if r.is_err() {
        s.linked_bodies = kept;
    }
    if r.is_err()
        && let Some((from, to)) = &renamed
    {
        rename_design(s, to, from);
    }
    r
}

fn write_file(
    s: &mut Session,
    path: &str,
    format: &str,
    compression: &str,
    preview: bool,
    cache: bool,
    sign: bool,
    signing_key: Option<&str>,
    expected: Option<solidcraft_io::design_lock::FileStamp>,
) -> Result<Value> {
    let compression = match compression {
        "fast" => solidcraft_io::DesignCompression::Fast,
        "compact" => solidcraft_io::DesignCompression::Compact,
        _ => return Err(bad("file.save", "compression must be fast or compact")),
    };
    write_bytes(s, path, format, compression, preview, cache, sign, signing_key, expected)
}

/// Report a requested model cache missing from the file just written. Inspecting the
/// container directory avoids decoding the large model a second time (#18815). `skip_reason`:
/// why [`solidcraft_doc::Model::saved_if_checked`] skipped building a cache when the save began
/// (taken beforehand, since a background check may have ended since, #20133).
fn missing_save_cache(
    s: &Session,
    cache: bool,
    skip_reason: Option<&'static str>,
    reader: Option<&DesignContainerReader<Cursor<&[u8]>>>,
) -> Option<String> {
    if !cache || s.doc.features.is_empty() || reader?.has_model_cache() {
        return None;
    }
    let first_error = || {
        let result = s.model.results.iter().find(|r| r.error.is_some())?;
        let feature = s.doc.feature(result.id).map_or("a timeline feature", |f| f.name.as_str());
        Some(format!("feature {feature} has an error"))
    };
    // An evaluated design without bodies has nothing to cache, also while its sketch is open or
    // when a feature has an error (the timeline shows that error, as it does with bodies, #36718).
    // Editing an earlier sketch moves the marker, which can hide bodies of later features.
    // Cancellation also leaves bodyless results, but the active features after it were skipped.
    let evaluated = s.model.results.len() == s.doc.features.len()
        && s.doc
            .features
            .iter()
            .zip(&s.model.results)
            .enumerate()
            .all(|(i, (f, r))| r.id == f.id && (!r.skipped || f.suppressed || i >= s.doc.marker.unwrap_or(usize::MAX)));
    if evaluated && s.model.state().bodies.is_empty() && (s.active_sketch.is_none() || s.doc.marker.is_none()) {
        return None;
    }
    let reason = if s.active_sketch.is_some() {
        "a sketch is being edited".into()
    } else if s.moved_uncaptured() {
        "a component was moved and its position not captured yet".into()
    } else if s.model.state().bodies.is_empty() {
        // The evaluation was cut short: that is the reason, whatever error came before it.
        "there are no evaluated bodies to cache".into()
    } else if let Some(refusal) = solidcraft_io::take_last_cache_refusal() {
        refusal
    } else if !s.model.final_sketches_fit(solidcraft_io::max_model_records()) {
        format!("its sketches alone are over the {} MB allowed", solidcraft_io::max_model_records() >> 20)
    } else if let Some(reason) = skip_reason.or_else(|| s.model.cache_skip_reason(&s.doc)) {
        reason.into()
    } else if !s.model.results.iter().any(|r| !r.skipped && r.error.is_none())
        && let Some(err) = first_error()
    {
        err
    } else {
        "the cache could not fit or be encoded within the design file budget".into()
    };
    Some(format!("Model cache not saved: {reason}; opening this design will rebuild its model."))
}

/// Note when a partial model cache was saved around failing features: valid features are kept in
/// the cache, and only the failing features were left out so reopening re-evaluates them (#18815).
fn partial_save_cache_note(s: &Session, cache: bool, reader: Option<&DesignContainerReader<Cursor<&[u8]>>>) -> Option<String> {
    // Also taken when no note is due, so one never outlives its save.
    let unstorable = solidcraft_io::take_last_cache_partial();
    if !cache || !reader.is_some_and(DesignContainerReader::has_model_cache) {
        return None;
    }
    // Bodies that did not survive the cache's round-trip: named with their feature and the reason,
    // not a size budget (#21610).
    let unstorable = unstorable.map(|note| format!("Model cache saved partially: {note}."));
    match (errored_cache_note(s), unstorable) {
        (Some(errored), Some(unstorable)) => {
            Some(format!("{unstorable} {}", errored.strip_prefix("Model cache saved partially: ").unwrap_or(&errored)))
        }
        (note, other) => note.or(other),
    }
}

/// The part of [`partial_save_cache_note`] for features with errors left out of the cache: a
/// failing feature is kept with its error ([`solidcraft_doc::FeatureResult::failure_saved`]), except
/// a kernel panic, a repair's report and a refusal that lists its faces.
fn errored_cache_note(s: &Session) -> Option<String> {
    let mut errored = s.model.results.iter().filter(|r| r.error.is_some() && !r.failure_saved());
    let first = errored.next()?;
    let count = 1 + errored.count();
    let feature = s.doc.feature(first.id).map_or("a timeline feature", |f| f.name.as_str());
    if count == 1 {
        Some(format!(
            "Model cache saved partially: feature {feature} has an error and was left out of the cache; opening this design will re-evaluate only that feature."
        ))
    } else {
        Some(format!(
            "Model cache saved partially: {count} features with errors (including {feature}) were left out of the cache; opening this design will re-evaluate only those features."
        ))
    }
}

/// An agent's save into the system's temporary folder (#35583): the design is saved, but it is
/// not safe there, and the agent should say so and save it in one of the user's folders.
fn temp_folder_save_warning(temp: &std::path::Path) -> String {
    format!(
        "Saved in the system's temporary folder ({}), where it is not kept safe: the system may delete files there \
         (on Windows, Storage Sense and Disk Cleanup do), and a later agent session cannot reach this server's own folder in it. \
         Save the design in a folder of the user's to keep it: one this server was started with `--allow-path DIR`, \
         or the folder of a design the user opened.",
        temp.display()
    )
}

/// A successful save can exceed the opening limit on disk or when its contents are unpacked.
fn save_limit_warning(bytes: usize, over_expanded_limit: bool) -> Option<String> {
    let limit = solidcraft_io::limits::max_design_bytes();
    let reason = if bytes > limit {
        format!("Saved, but the design is {} MB, over the {} MB design file limit.", bytes >> 20, limit >> 20)
    } else if over_expanded_limit {
        "Design saved. Reopening it requires a higher file-size limit for its unpacked contents.".to_owned()
    } else {
        return None;
    };
    Some(format!("{reason} {}", solidcraft_io::limits::how_to_raise()))
}

/// Whether a host's save of `s` (a browser's) is under way: the host writes the bytes.
fn host_saving(s: &Session) -> bool {
    HOST_SAVE.with(|slot| slot.borrow().as_ref().is_some_and(|save| save.uid == s.uid))
}

/// The files a save of the design to `path` writes, so that the digests cached for the other
/// linked files can stay ([`super::component_link::forget_file_digests`]): the drawings kept in
/// files of their own and the design, each also where a symbolic link at its path leads, and the
/// version the design replaces (its `.bak`). Worked out before anything is written, since the
/// `.bak` can replace a link one of them is. `None` when a link can't be followed.
pub(super) fn files_to_write(s: &Session, path: &str) -> Option<Vec<std::path::PathBuf>> {
    let writes = s.writes_drawing_files(path);
    let drawings = s.drawing_files.iter().filter(|(id, _)| writes && s.doc.drawing(**id).is_some()).map(|(_, file)| file.as_str());
    let mut files = Vec::new();
    for given in drawings.chain([path]) {
        let given = std::path::Path::new(given);
        files.push(given.to_path_buf());
        files.push(solidcraft_io::safe_write::atomic_write_path(given).ok()?);
    }
    // The design's own file came last.
    let backup = solidcraft_io::safe_write::backup_path(files.last()?);
    files.push(backup);
    Some(files)
}

/// Recovery and Save As keep the readable design, but may not replace unread source data.
/// Include symlink targets and sidecar writes: a backup or drawing can replace the source too.
fn check_plugin_data_destination(s: &Session, path: &str, design_save: bool) -> Result<()> {
    let Some(why) = s.doc.plugin_data.save_error() else { return Ok(()) };
    let files = if design_save && !host_saving(s) {
        let mut files = files_to_write(s, path).ok_or_else(|| EngineError::Other(format!("{path}: could not resolve the save paths")))?;
        // A new file has no previous version to back up. Match the atomic writer, rather
        // than refusing an otherwise safe first save because that unused backup is the source.
        if let Some(backup) = files.pop()
            && files.last().is_some_and(|target| target.is_file())
        {
            files.push(backup);
        }
        files
    } else {
        let given = std::path::Path::new(path);
        vec![given.to_path_buf(), solidcraft_io::safe_write::atomic_write_path(given).map_err(|e| EngineError::Other(e.to_string()))?]
    };
    // Only resolve write targets. Persisted origins are untrusted metadata: looking them up
    // could access an unrelated file or network share. The opening binder records absolute and
    // canonical identities; compare their serialized path representation without source I/O.
    let mut identities = std::collections::BTreeSet::new();
    for file in files {
        identities.insert(super::design_link::absolute(&file));
        if let Ok(canonical) = file.canonicalize() {
            identities.insert(std::path::PathBuf::from(canonical.to_string_lossy().as_ref()));
        }
    }
    if s.doc.plugin_data.protected_sources().any(|source| identities.contains(std::path::Path::new(source))) {
        return Err(EngineError::Other(format!("{path}: {why}; use Save As to save your work to a different file")));
    }
    Ok(())
}

/// Bind the source before the first edit/undo snapshot. Keep the given absolute path and its
/// physical target, so reopening a partial copy never relies on the old symlink still existing.
fn protect_plugin_data_source(session: &mut Session, path: Option<&str>) {
    if let Some(path) = path.filter(|_| session.doc.plugin_data.save_error().is_some()) {
        let given = std::path::Path::new(path);
        let mut paths = vec![super::design_link::absolute(given).to_string_lossy().into_owned()];
        if let Ok(physical) = given.canonicalize().or_else(|_| solidcraft_io::safe_write::atomic_write_path(given)) {
            paths.push(super::design_link::absolute(&physical).to_string_lossy().into_owned());
        }
        session.doc_mut().plugin_data.protect_sources(paths);
    }
}

/// `files` ([`files_to_write`]) with their lengths now that the save wrote them. `None` when one
/// can't be measured, as for the first save of a new file, which has no `.bak` yet: then every
/// digest is forgotten.
pub(super) fn measure_written(files: Option<Vec<std::path::PathBuf>>) -> Option<Vec<(std::path::PathBuf, u64)>> {
    files?.into_iter().map(|file| solidcraft_io::vfs::len(&file.to_string_lossy()).ok().map(|len| (file, len))).collect()
}

fn write_bytes(
    s: &mut Session,
    path: &str,
    format: &str,
    compression: solidcraft_io::DesignCompression,
    preview: bool,
    cache: bool,
    sign: bool,
    signing_key: Option<&str>,
    expected: Option<solidcraft_io::design_lock::FileStamp>,
) -> Result<Value> {
    // A design still rebuilt beside the window (it opened as another build's saved model) is
    // saved as this build computes it: its rebuild ends first.
    let mut notes: Vec<String> = s.settle_recheck(true);
    // No rebuild settled the names of the pieces its joins split bodies into (it was dropped): the
    // file would pass for one whose names are.
    if !s.rechecking() && super::piece_names::unsettled(&s.doc) {
        s.recheck = super::open_saved_model::Recheck::start_named(s.doc.clone(), None, s.model.state(), s.validation());
        notes.extend(s.settle_recheck(true));
    }
    // Finalize pending document normalizations (body-name pinning and dropped sketch link names)
    // before serializing bytes and calling `mark_saved`, so the written file matches the final
    // document and post-command execution cannot dirty the session after a successful save.
    if !s.model.is_stale() {
        s.pin_body_names();
        s.pin_dropped_link_names();
    }
    // A rebuild still pending (a live link edit holds it): the model shown is another build's,
    // which a save never keeps as this build's. The design is saved without it, and opening it
    // evaluates the design.
    let cache = cache && !s.rechecking();
    // Before the bytes are made: a check that ends meanwhile leaves this save without the cache.
    let skip_reason = cache.then(|| s.model.cache_skip_reason(&s.design_saved(Some(path)))).flatten();
    let chain = s.provenance_chain.clone().unwrap_or_default();
    let mut signature = None;
    // Signing never refuses a save: whatever stops it (no GnuPG, no key, a wrong passphrase, a
    // cancelled prompt, a script that may not sign), the design is saved unsigned and the save
    // says why. Only a failure of the save itself stops it.
    let mut signed_bytes = None;
    if sign {
        let why = if !s.signing_allowed {
            Some("signing is only available from the app's Save, with the key chosen in Preferences; a script or agent cannot sign".to_owned())
        } else if format != "container" {
            Some("only a container can carry a signature: save as .sc (format container), not json".to_owned())
        } else {
            match write_signed_container(s, &chain, path, compression, preview, cache, signing_key) {
                Ok(Ok((bytes, signed))) => {
                    signature = signed;
                    signed_bytes = Some(bytes);
                    None
                }
                Ok(Err(why)) => Some(why),
                Err(e) => Some(e.to_string()),
            }
        };
        if let Some(why) = why {
            notes.push(format!("Saved without a signature, because it could not be signed: {why}"));
        }
    }
    let bytes = if let Some(bytes) = signed_bytes {
        bytes
    } else if !chain.records.is_empty() {
        // A save without a key keeps the history it opened with, so the newest record is reported
        // as covering an earlier version instead of the chain being destroyed.
        if format != "container" {
            match format {
                "json" => solidcraft_io::write_design(&s.design_saved(Some(path))).map_err(|e| EngineError::Other(format!("{path}: {e}")))?,
                _ => return Err(bad("file.save", "format must be container or json")),
            }
        } else {
            let save =
                solidcraft_io::ProvenanceSave { source: None, chain: &chain, author: None, tool: Some("SolidCraft"), note: None, created: None };
            s.design_container_signed(Some(path), compression, preview, cache, &save).map_err(|e| EngineError::Other(format!("{path}: {e}")))?
        }
    } else {
        match format {
            "container" => s.container_bytes(Some(path), compression, preview, cache, None, true)?,
            "json" => solidcraft_io::write_design(&s.design_saved(Some(path))).map_err(|e| EngineError::Other(format!("{path}: {e}")))?,
            _ => return Err(bad("file.save", "format must be container or json")),
        }
    };
    // The linked bodies were deliberately left out with their cache.
    let cache = cache && (s.linked_bodies || s.doc.links.is_empty());
    if !s.linked_bodies {
        notes.extend(super::component_link::kept_linked_bodies(s));
    }
    // Cancelled while the design was being prepared (a watched save): nothing is written.
    if solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled()) {
        return Err(EngineError::Other(format!("{path}: save cancelled")));
    }
    // Atomic, keeping the version being replaced as `<file>.bak`; a watched save reports how far
    // the write is and stops on Cancel until the file is replaced.
    let host_save = host_saving(s);
    // What a host writes later is not known here: every cached digest is forgotten.
    let to_write = if host_save { None } else { files_to_write(s, path) };
    // Another file than the one the drawing files draw: they stay the original's.
    let to_another_file = !s.drawing_files.is_empty() && !s.writes_drawing_files(path);
    // The drawings kept in files of their own go first: a drawing file that can't be written
    // stops the save, so the design's file never leaves out a drawing that is nowhere.
    // If the design's file is then not written, they are put back.
    let disk = if host_save {
        None
    } else {
        let drawings = super::drawing_file::write_all(s, path)?;
        match solidcraft_io::safe_write::write_design_atomic(std::path::Path::new(path), &bytes, expected.as_ref()) {
            Ok(disk) => disk,
            Err(e) => {
                let left = drawings.put_back();
                if left.is_empty() && solidcraft_io::safe_write::is_changed_on_disk(&e) {
                    return Err(EngineError::FileChangedOnDisk(path.to_owned()));
                }
                // A refused write already names the file.
                let why = if solidcraft_io::safe_write::is_write_denied(&e) { e.to_string() } else { format!("{path}: {e}") };
                return Err(EngineError::Other(format!("{why}{left}")));
            }
        }
    };
    super::component_link::forget_file_digests(measure_written(to_write).as_deref());
    // The new file holds the drawings from now on.
    let mut drawings_moved_in = Vec::new();
    if to_another_file {
        let files = std::mem::take(&mut s.drawing_files);
        drawings_moved_in.extend(files.keys().filter_map(|id| s.doc.drawing(*id)).map(|drawing| drawing.name.clone()));
    }
    s.path = Some(path.to_string());
    s.disk = disk;
    s.read_only = false;
    // Inspect the directory once. A save over the opening limit keeps its history for the next save.
    let reader = if format == "container" { DesignContainerReader::from_written_bytes(&bytes).ok() } else { None };
    let limit_warning = save_limit_warning(bytes.len(), reader.as_ref().is_some_and(DesignContainerReader::exceeds_expanded_open_limit));
    let cache_not_saved = missing_save_cache(s, cache, skip_reason, reader.as_ref());
    if let Some(note) = partial_save_cache_note(s, cache, reader.as_ref()) {
        notes.push(note);
    }
    s.provenance_chain = reader.and_then(|mut r| r.provenance_chain());
    s.provenance = None;
    s.mark_saved();
    let mut out = SaveResult {
        path: path.to_string(),
        bytes: bytes.len(),
        name: s.doc.name.clone(),
        kept_format: None,
        // Leaving the cache out while a sketch is open is expected and loses nothing, so it is
        // reported in `cache_not_saved` alone and the save reads as the success it is (#37243).
        warnings: cache_not_saved.as_ref().filter(|_| s.active_sketch.is_none()).map(|message| vec![message.clone()]),
        link_warning: None,
        full_check: None,
        full_check_undecided: None,
        cache_not_saved,
        drawings_moved_in,
        // The file's copy left them out (`design_at`); the session keeps them (#11512).
        print_faces_left_out: if s.keep_print_faces { Vec::new() } else { super::print_face::bodies_with_print_faces(s) },
        not_kept: None,
        param_warnings: Vec::new(),
        signature,
        also_exported: None,
    };
    // A newer SolidCraft's file keeps what this version can't read, and its format number. What
    // couldn't go back, because the design was changed around it, is said.
    if s.doc.newer_file.is_some() {
        let mut lost = solidcraft_doc::newer_file::not_kept(&s.doc);
        if format == "json" && s.doc.newer_file.as_ref().is_some_and(|file| file.needs_container()) {
            lost.push("the parts of the file beside the design, which plain JSON has no room for: save as .sc to keep them".to_string());
        }
        out.kept_format = Some(s.doc.format.clone());
        if !lost.is_empty() {
            out.warnings.get_or_insert_with(Vec::new).extend(
                lost.iter().map(|what| {
                    if host_save { format!("Not kept: {what}.") } else { format!("Not kept: {what}. The previous file is `{path}.bak`.") }
                }),
            );
            out.not_kept = Some(lost);
        }
    }
    notes.extend(s.doc.plugin_data.summary_warning());
    if !host_save && let Some(temp) = solidcraft_io::vfs::agent_path_in_temp_dir(path) {
        notes.insert(0, temp_folder_save_warning(&temp));
    }
    if !notes.is_empty() {
        out.warnings.get_or_insert_with(Vec::new).extend(notes);
    }
    // The desktop shows the first warning in its status line.
    if let Some(warning) = limit_warning {
        out.warnings.get_or_insert_with(Vec::new).insert(0, warning);
    }
    let reply = serde_json::to_value(out).map_err(|e| bad("file.save", e.to_string()))?;
    if host_save {
        HOST_SAVE.with(|slot| {
            if let Some(save) = slot.borrow_mut().as_mut() {
                save.bytes = Some(bytes);
            }
        });
    }
    Ok(reply)
}

/// Write the container with one GnuPG-signed provenance record appended to the session's chain.
#[cfg(not(target_arch = "wasm32"))]
fn write_signed_container(
    s: &Session,
    chain: &solidcraft_io::ProvenanceChain,
    path: &str,
    compression: solidcraft_io::DesignCompression,
    preview: bool,
    cache: bool,
    signing_key: Option<&str>,
) -> Result<std::result::Result<(Vec<u8>, Option<SignedSave>), String>> {
    let Some(gpg) = crate::gpg::Gpg::find() else { return Ok(Err("GnuPG was not found on this computer".to_owned())) };
    let signer = crate::gpg::Signer::new(&gpg, signing_key.map(str::trim).filter(|key| !key.is_empty()));
    let save = solidcraft_io::ProvenanceSave {
        source: Some(solidcraft_io::SignatureSource::OpenPgp(&signer)),
        chain,
        author: None,
        tool: Some("SolidCraft"),
        note: None,
        created: Some(solidcraft_io::design_lock::now_secs()),
    };
    let bytes = s.design_container_signed(Some(path), compression, preview, cache, &save).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    let info = signer.signing_info().ok_or_else(|| EngineError::Other(format!("{path}: GnuPG signed the design but named no key")))?;
    Ok(Ok((bytes, Some(SignedSave { method: "gpg".to_owned(), fingerprint: info.fingerprint, user_id: info.user_id }))))
}

/// The browser cannot run GnuPG.
#[cfg(target_arch = "wasm32")]
fn write_signed_container(
    _s: &Session,
    _chain: &solidcraft_io::ProvenanceChain,
    _path: &str,
    _compression: solidcraft_io::DesignCompression,
    _preview: bool,
    _cache: bool,
    _signing_key: Option<&str>,
) -> Result<std::result::Result<(Vec<u8>, Option<SignedSave>), String>> {
    Ok(Err("the browser cannot sign; signing needs the desktop app and GnuPG".to_owned()))
}

/// `file.verify`: check a saved design's signature.
fn verify(s: &mut Session, p: &Value) -> Result<Value> {
    let path = match str_(p, "path") {
        Some(path) if !path.trim().is_empty() => path.to_owned(),
        _ => s.path.clone().ok_or_else(|| bad("file.verify", "the design has no file yet: give a `path`"))?,
    };
    let report = solidcraft_io::read_design_provenance_file_checked(&path).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    // An explicit file that is not the design in front is checked without replacing the active
    // design's report: a tab must not show another file's verification as its own.
    if s.path.as_deref().is_some_and(|own| super::design_link::same_file(std::path::Path::new(own), std::path::Path::new(&path))) {
        s.provenance = report.clone();
    }
    let signature = match &report {
        Some(report) => signature_report(report),
        None => SignatureReport { status: "unsigned".to_owned(), reason: None, truncated: false, records: Vec::new() },
    };
    serde_json::to_value(VerifyResult { path, signature }).map_err(|e| bad("file.verify", e.to_string()))
}

/// `file.gpg_keys`: the GnuPG keys a signed save can use.
fn gpg_keys(_s: &mut Session, _p: &Value) -> Result<Value> {
    gpg_keys_result()
}

#[cfg(not(target_arch = "wasm32"))]
fn gpg_keys_result() -> Result<Value> {
    let Some(gpg) = crate::gpg::Gpg::find() else {
        return serde_json::to_value(GpgKeysResult { available: false, keys: Vec::new() }).map_err(|e| bad("file.gpg_keys", e.to_string()));
    };
    let keys = gpg.secret_keys().map_err(|e| EngineError::Other(format!("GnuPG: {e}")))?;
    let keys = keys
        .into_iter()
        .map(|key| GpgKeyInfo { fingerprint: key.fingerprint, key_id: key.key_id, user_id: key.user_id, on_card: key.on_card })
        .collect();
    serde_json::to_value(GpgKeysResult { available: true, keys }).map_err(|e| bad("file.gpg_keys", e.to_string()))
}

#[cfg(target_arch = "wasm32")]
fn gpg_keys_result() -> Result<Value> {
    serde_json::to_value(GpgKeysResult { available: false, keys: Vec::new() }).map_err(|e| bad("file.gpg_keys", e.to_string()))
}

/// [`signature_report`] for `file.verify_export`.
pub(super) fn signature_report_for(report: &solidcraft_io::ProvenanceReport) -> SignatureReport {
    signature_report(report)
}

/// A provenance report as the UI and scripts read it.
fn signature_report(report: &solidcraft_io::ProvenanceReport) -> SignatureReport {
    let (status, reason) = match &report.status {
        solidcraft_io::ProvenanceStatus::Valid => ("valid", None),
        solidcraft_io::ProvenanceStatus::NotCovered => ("not_covered", None),
        solidcraft_io::ProvenanceStatus::Invalid(why) => ("invalid", Some(why.clone())),
        solidcraft_io::ProvenanceStatus::Unsupported(version) => {
            ("unsupported", Some(format!("a newer SolidCraft wrote this signature (format {version})")))
        }
    };
    let records = report
        .records
        .iter()
        .map(|record| {
            let (method, key_id, user_id) = match &record.signer {
                solidcraft_io::ProvenanceSigner::Ed25519 { key_id, .. } => ("ed25519", hex(key_id), None),
                solidcraft_io::ProvenanceSigner::OpenPgp { fingerprint, user_id } => ("openpgp", fingerprint.clone(), user_id.clone()),
            };
            SignatureRecord {
                method: method.to_owned(),
                key_id,
                user_id,
                author: record.author.clone(),
                created: record.created,
                format: record.format.clone(),
                covered: record.covered,
            }
        })
        .collect();
    SignatureReport { status: status.to_owned(), reason, truncated: report.chain.truncated, records }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // Writing to a `String` cannot fail.
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

impl Session {
    /// Prepare a Save on a scratch session. The caller persists the bytes and only then adopts
    /// this session's saved state. No file is published while preparing.
    pub fn prepare_host_save(&mut self, command: &str, params: &Value) -> Result<(Value, Vec<u8>)> {
        if !self.is_copy || !matches!(command, "file.save" | "file.save_as") {
            return Err(bad(command, "a host save requires a scratch session and a save command"));
        }
        let started = HOST_SAVE.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.is_some() {
                return false;
            }
            *slot = Some(HostSave { uid: self.uid, bytes: None });
            true
        });
        if !started {
            return Err(bad(command, "a host save is already preparing"));
        }
        struct ClearHostSave;
        impl Drop for ClearHostSave {
            fn drop(&mut self) {
                HOST_SAVE.with(|slot| slot.replace(None));
            }
        }
        let _scope = ClearHostSave;
        let result = self.execute(command, params)?;
        let bytes = HOST_SAVE.with(|slot| slot.borrow_mut().as_mut().and_then(|save| save.bytes.take()));
        Ok((result, bytes.ok_or_else(|| bad(command, "no design bytes were prepared"))?))
    }

    /// Open a design with its file location, resolving component links before history keeps
    /// them. Absolute in-memory targets survive Save As, undo, redo and recovery unchanged.
    pub fn opened_at(doc: Document, saved: Option<&solidcraft_doc::SavedModel>, path: Option<&str>) -> Self {
        Self::opened_at_validating(doc, saved, path, solidcraft_kernel::Validation::default())
    }

    /// [`Self::opened_at`], its features evaluated under `validation` ([`Session::set_validation`]).
    pub fn opened_at_validating(
        doc: Document,
        saved: Option<&solidcraft_doc::SavedModel>,
        path: Option<&str>,
        validation: solidcraft_kernel::Validation,
    ) -> Self {
        Self::opened_at_validating_with_repairs(doc, saved, path, validation).0
    }

    /// Open the design bytes read by a headless caller (`--in`). Unlike a window,
    /// this always uses this build's result, even if an older build saved other bodies.
    /// A caller measuring evaluation passes `reuse: false`.
    pub fn opened_container_at(
        bytes: &[u8],
        path: &str,
        validation: solidcraft_kernel::Validation,
        reuse: bool,
    ) -> solidcraft_io::Result<(Self, Vec<String>)> {
        Self::opened_container_with(bytes, path, validation, reuse, &solidcraft_io::StaleModel::of(bytes))
    }

    /// [`Self::opened_container_at`] for a caller that asks for the model an older build saved in
    /// `bytes` too: `stale`, read once for both.
    pub fn opened_container_with(
        bytes: &[u8],
        path: &str,
        validation: solidcraft_kernel::Validation,
        reuse: bool,
        stale: &solidcraft_io::StaleModel<'_>,
    ) -> solidcraft_io::Result<(Self, Vec<String>)> {
        let reuse = reuse && solidcraft_geom::env::var_os("NO_MODEL_CACHE").is_none();
        let (mut doc, saved, key) = solidcraft_io::read_design_for_rebuild(bytes, reuse)?;
        let mut warnings: Vec<String> = super::design_link::component_link_open_warning(&doc, path)
            .into_iter()
            .chain(doc.newer_file.iter().flat_map(|file| file.warnings()))
            .collect();
        for warning in restore_linked_inputs(&mut doc, Some(path), validation, super::component_link::LinkedRead::All) {
            log::warn!("{path}: {warning}");
        }
        let kept = key.as_deref().and_then(|key| OpenedEvaluation::find(path, Some(key), false, false, &mut doc, validation));
        let model = saved.as_ref().filter(|_| reuse).or_else(|| kept.as_ref()?.model.as_ref());
        // As [`Self::opened_at_validating`], the model to keep taken before the names are stored.
        let mut opened = Self::opened_validating(doc, model, validation);
        let keep = OpenedEvaluation::settle(&mut opened, kept);
        let mut opened = opened.located(Some(path));
        if let Some(keep) = keep {
            keep.write(&opened);
        }
        if opened.doc.pieces_named_before || opened.doc.rounds_named_before {
            // Only the names of its pieces and of its rounds' faces are taken from an older build's
            // model (#37253, #36528).
            warnings.extend(super::piece_names::settle_pieces(&mut opened, stale.get()));
        }
        // With a model of the older build in the file, the caller compares the two
        // ([`Session::rebuilt_differently`]), but not one saved while its checks ran.
        let moved = super::open_saved_model::stored_sketches_differing(&opened);
        if !moved.is_empty() && stale.get().is_none_or(|model| model.is_unchecked()) {
            warnings.extend(moved);
        }
        Ok((opened, warnings))
    }

    /// Open while returning only linked source repairs; other warnings remain logged.
    pub(crate) fn opened_at_validating_with_repairs(
        doc: Document,
        saved: Option<&solidcraft_doc::SavedModel>,
        path: Option<&str>,
        validation: solidcraft_kernel::Validation,
    ) -> (Self, Vec<String>) {
        Self::opened_at_validating_inner(doc, saved, path, validation, false, true)
    }

    /// Read-only linked-design open: adopts a thinned cache's final state without re-evaluating
    /// omitted intermediate states when the final state is already cached and valid (#27286),
    /// and skips provenance chain disk reads that linked-design loading does not use.
    pub(crate) fn opened_at_validating_with_repairs_final_only(
        doc: Document,
        saved: Option<&solidcraft_doc::SavedModel>,
        path: Option<&str>,
        validation: solidcraft_kernel::Validation,
    ) -> (Self, Vec<String>) {
        Self::opened_at_validating_inner(doc, saved, path, validation, true, false)
    }

    /// [`Self::opened_at_validating_with_repairs`] without re-opening the container on disk to read
    /// `provenance_chain`, for transient read-only evaluations (e.g. linked design evaluation)
    /// whose session is discarded without saving.
    pub(crate) fn opened_at_validating_with_repairs_no_provenance(
        doc: Document,
        saved: Option<&solidcraft_doc::SavedModel>,
        path: Option<&str>,
        validation: solidcraft_kernel::Validation,
    ) -> (Self, Vec<String>) {
        Self::opened_at_validating_inner(doc, saved, path, validation, false, false)
    }

    fn opened_at_validating_inner(
        mut doc: Document,
        saved: Option<&solidcraft_doc::SavedModel>,
        path: Option<&str>,
        validation: solidcraft_kernel::Validation,
        final_only: bool,
        read_provenance: bool,
    ) -> (Self, Vec<String>) {
        // A design saved without linked bodies: what could not be read is said by its feature.
        super::component_link::resolve_design_links(&mut doc, path);
        let mut repairs = Vec::new();
        let warnings = super::component_link::read_left_out_bodies_with_repairs(
            &mut doc,
            path,
            validation,
            super::component_link::LinkedRead::All,
            &mut repairs,
        );
        // Body-name pinning and dropped-link-name pinning (`#17229`) inspect per-feature results, and
        // so does noting which bodies a Move with Copy copied (#41327); fall back to full validation
        // when the document statically needs any of them, or when the adopted final state reveals
        // unpinned/unreserved body names.
        let final_only = final_only && !Self::doc_copies_by_feature(&doc);
        let opened = if final_only && !Self::doc_needs_body_name_pinning(&doc) && !Self::doc_has_dropped_link_names(&doc) {
            let mut session = Self::opened_validating_final_only(doc, saved, validation);
            if session.model.has_unkept() {
                if session.final_state_needs_body_name_pinning() {
                    let fallback = Self::opened_validating((*session.doc).clone(), saved, validation);
                    if read_provenance { fallback.located(path) } else { fallback.located_with(path, None) }
                } else {
                    session.path = path.map(str::to_owned);
                    protect_plugin_data_source(&mut session, path);
                    // `follow_design_token` reads only `Arc::downgrade(&self.doc)` (no intermediate
                    // feature results); pinning checks already ran above or fell back.
                    session.follow_design_token();
                    session.saved = session.doc.clone();
                    session
                }
            } else if read_provenance {
                session.located(path)
            } else {
                session.located_with(path, None)
            }
        } else {
            let session = Self::opened_validating(doc, saved, validation);
            if read_provenance { session.located(path) } else { session.located_with(path, None) }
        };
        for warning in warnings {
            log::warn!("{}: {warning}", path.unwrap_or("design"));
        }
        (opened, repairs)
    }

    /// [`Self::opened_at_validating`] for a caller that chooses which linked design files a
    /// design saved without linked bodies reads as it opens (`which`), with what to tell the
    /// user of the links not read.
    pub(crate) fn opened_at_reading(
        mut doc: Document,
        saved: Option<&solidcraft_doc::SavedModel>,
        path: Option<&str>,
        validation: solidcraft_kernel::Validation,
        which: super::component_link::LinkedRead,
    ) -> (Self, Vec<String>) {
        let warnings = restore_linked_inputs(&mut doc, path, validation, which);
        (Self::opened_validating(doc, saved, validation).located(path), warnings)
    }

    /// This session, just opened, as the design in the file at `path`.
    pub(crate) fn located(self, path: Option<&str>) -> Self {
        // A saved design keeps its provenance for the next save to append to, whichever path
        // opened it (the UI, the CLI, recovery, a linked design).
        let chain = path.and_then(solidcraft_io::read_design_provenance_chain_file);
        self.located_with(path, chain)
    }

    /// [`Self::located`] with the provenance records `chain` already read with the design.
    pub(crate) fn located_with(self, path: Option<&str>, chain: Option<solidcraft_io::ProvenanceChain>) -> Self {
        let mut session = self;
        session.path = path.map(str::to_owned);
        protect_plugin_data_source(&mut session, path);
        session.provenance_chain = chain;
        // A design saved before body names were pinned (#6403) is pinned now, as its first
        // command would pin it: that command pinned them as part of itself, so undoing it went
        // back to the unpinned design, whose fingerprints no evaluated result matched, and the
        // first undo after opening evaluated the whole timeline again (82-93 s in a
        // 5,484-feature design). The pinned names are the ones the file's bodies have, so
        // opening is no change: the pinned design is the saved one.
        let unpinned = session.doc.reserved_body_names.is_empty() && session.doc.features.iter().all(|f| f.body_names.is_empty());
        // Before `before`: read from the results, it is nothing opening changed.
        session.note_copied_bodies();
        let before = session.doc.clone();
        session.pin_body_names();
        // Links whose design dropped a guessed name as it opened keep the name of what they were
        // found on, before a change can move it (#17229).
        session.pin_dropped_link_names();
        let dropped = session.has_dropped_link_names();
        if unpinned || dropped || session.pinned_more_than_places(before.clone()) || session.needs_rolled_back_body_name_pinning() {
            session.pin_rolled_back_body_names();
        }
        if !std::sync::Arc::ptr_eq(&before, &session.doc)
            && session.kept_as_saved().iter().any(|k| super::kept_body::rebuilt_not_removed(&session.doc, k))
        {
            session.names_in_file = Some((before, session.doc.clone()));
        }
        session.follow_design_token();
        session.saved = session.doc.clone();
        // With the names just pinned: opening is no change.
        session.assume_rows_checked();
        session
    }

    /// Whether opening changed `before`, the design as its file has it, in a way the features past
    /// the timeline marker need their names pinned for ([`Self::pin_rolled_back_body_names`]). The
    /// mark that a joined pattern stores its names by place (`Feature::pattern_names_by_place`)
    /// changes no name, so on its own it is no reason to evaluate the rolled-back features
    /// (#38967). It is one while a joined pattern past the marker has stored names without the
    /// mark: if an edit makes its copies touch before the marker passes it, only the mark keeps
    /// each name in its place.
    fn pinned_more_than_places(&self, mut before: std::sync::Arc<Document>) -> bool {
        let Some(marker) = self.doc.marker.filter(|_| !std::sync::Arc::ptr_eq(&before, &self.doc)) else {
            return false;
        };
        let unmarked = |f: &solidcraft_doc::Feature| {
            matches!(f.kind, solidcraft_doc::FeatureKind::Pattern { join: true, .. })
                && !f.suppressed
                && !f.pattern_names_by_place
                && f.body_names.iter().any(|n| !n.trim().is_empty())
        };
        if self.doc.features.iter().skip(marker).any(unmarked) {
            return true;
        }
        for (was, now) in std::sync::Arc::make_mut(&mut before).features.iter_mut().zip(&self.doc.features) {
            was.pattern_names_by_place |= now.pattern_names_by_place;
        }
        *before != *self.doc
    }

    /// Whether a rolled-back design has unpinned or colliding body names past the marker (e.g.
    /// linked or imported bodies saved with empty or un-disambiguated `body_names`, or
    /// body-producing features past the marker whose stored names are still empty), so
    /// [`Self::pin_rolled_back_body_names`] should pin their evaluated names.
    fn needs_rolled_back_body_name_pinning(&self) -> bool {
        let Some(marker) = self.doc.marker.filter(|&m| m < self.doc.features.len()) else {
            return false;
        };
        let state = self.model.state();
        let mut seen: std::collections::HashSet<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
        for (i, f) in self.doc.features.iter().enumerate() {
            if f.suppressed {
                continue;
            }
            if i >= marker && rolled_back_feature_needs_body_names(f) {
                return true;
            }
            let skip: Option<&[u64]> = match &f.kind {
                solidcraft_doc::FeatureKind::Import { skip, .. } if !skip.is_empty() => Some(skip.as_slice()),
                _ => None,
            };
            for (slot, name) in f.body_names.iter().enumerate() {
                if skip.is_some_and(|s| s.contains(&(slot as u64))) {
                    continue;
                }
                let trimmed = name.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if !seen.insert(trimmed) && i >= marker {
                    return true;
                }
            }
        }
        false
    }

    /// Pin the names of the bodies the features after the timeline marker make, in a design
    /// saved rolled back before names were pinned (#14008). Those features were never evaluated,
    /// so [`Session::pin_body_names`] left them unpinned: a body then made at the marker took the
    /// number of a later body, every later counted body shifted, and a combine that names them
    /// failed or joined another body. The names are the ones the whole timeline gives, which is
    /// what the design called those bodies when it was saved. The design stays rolled back.
    ///
    /// The whole timeline is evaluated on a scratch copy, and only the names it pins come back:
    /// refreshing this session there would also work out what the design reads from the later
    /// geometry (a gear's ratio from a face after the marker, joint placements) and keep it.
    fn pin_rolled_back_body_names(&mut self) {
        if !self.doc.marker.is_some_and(|m| m < self.doc.features.len()) {
            return;
        }
        let mut whole = self.scratch();
        whole.doc_mut().marker = None;
        whole.model.evaluate_shared(&whole.doc);
        whole.pin_body_names();
        // The links of a sketch rolled back or skipped here, whose guessed names their design
        // dropped as it opened (#17229): the whole timeline finds what each is on, and the name
        // is the one it had at the geometry the design opened with, before an edit moves it.
        whole.pin_dropped_link_names();
        let link_pins = self.dropped_link_pins(&whole);
        let pins: Vec<(u64, Vec<String>, Vec<String>, [bool; 2])> = whole
            .doc
            .features
            .iter()
            .filter(|f| {
                self.doc.feature(f.id).is_some_and(|mine| {
                    mine.body_names != f.body_names
                        || mine.kept_names != f.kept_names
                        || mine.pattern_names_in_order != f.pattern_names_in_order
                        || mine.pattern_names_by_place != f.pattern_names_by_place
                })
            })
            .map(|f| (f.id, f.body_names.clone(), f.kept_names.clone(), [f.pattern_names_in_order, f.pattern_names_by_place]))
            .collect();
        // What a cut past the marker decided the first time it split bodies (#29302), the piece
        // that kept the name or the face order (`None`), stored only in a record still empty here.
        let piece_pins: Vec<(u64, Option<Vec<(u64, String)>>)> = whole
            .doc
            .features
            .iter()
            .filter(|f| self.doc.feature(f.id).is_some_and(|mine| mine.name_kept_by.as_ref().is_some_and(Vec::is_empty)))
            .filter(|f| f.name_kept_by.as_ref().is_none_or(|kept_by| !kept_by.is_empty()))
            .map(|f| (f.id, f.name_kept_by.clone()))
            .collect();
        let reserve: Vec<String> = whole.doc.reserved_body_names.difference(&self.doc.reserved_body_names).cloned().collect();
        if pins.is_empty() && piece_pins.is_empty() && reserve.is_empty() && link_pins.is_empty() {
            return;
        }
        // As `pin_body_names` stores names: the bodies keep the names they have, so no result
        // changes and none is evaluated again.
        let renamed: Vec<u64> =
            pins.iter().map(|(id, ..)| *id).chain(piece_pins.iter().map(|(id, _)| *id)).chain(link_pins.iter().map(|(id, ..)| *id)).collect();
        let keep = self.model.pinned_prefix(&self.doc, &renamed);
        let doc = self.doc_mut();
        for (id, names, kept, [in_order, by_place]) in pins {
            if let Some(f) = doc.feature_mut(id) {
                f.body_names = names;
                f.kept_names = kept;
                f.pattern_names_in_order = in_order;
                f.pattern_names_by_place = by_place;
            }
        }
        for (id, kept_by) in piece_pins {
            if let Some(f) = doc.feature_mut(id) {
                f.name_kept_by = kept_by;
            }
        }
        store_link_names(doc, link_pins);
        doc.reserved_body_names.extend(reserve);
        self.model.refingerprint_shared(&self.doc, keep);
    }

    /// Pin evaluated body names across the timeline before a history reorder or move, including
    /// rolled-back features when any active name needed pinning or any rolled-back feature past
    /// the marker has unpinned or colliding stored names. Already-pinned sessions hit the O(1)
    /// `names_pinned` fast path.
    pub(crate) fn pin_timeline_body_names(&mut self) {
        let unpinned = self.doc.reserved_body_names.is_empty() && self.doc.features.iter().all(|f| f.body_names.is_empty());
        let before = self.doc.clone();
        self.pin_body_names();
        if self.doc.marker.is_some_and(|m| m < self.doc.features.len())
            && (unpinned || !std::sync::Arc::ptr_eq(&before, &self.doc) || self.needs_rolled_back_body_name_pinning())
        {
            self.pin_rolled_back_body_names();
        }
    }

    /// Prepare only the file's copy with relative paths; saving never rewrites live history.
    pub(crate) fn design_at(&self, path: Option<&str>) -> std::borrow::Cow<'_, Document> {
        let mut design = crate::as_saved(&self.doc, &self.visibility, &self.dimension_values);
        if let Some(path) = path {
            super::design_link::filed(&mut design, self.path.as_deref(), path);
        }
        // Print faces not kept stay with this session: the file is saved without them (#11512).
        if !self.keep_print_faces && !design.print_faces.is_empty() {
            design.to_mut().print_faces.clear();
        }
        // The body behind a kept one, as it was before this session's edits, is in no file: what
        // is on the saved faces is noted against it here.
        let kept_faces = self.kept_faces_to_save();
        if !kept_faces.is_empty() {
            design.to_mut().kept_faces.extend(kept_faces);
        }
        // A sketch edited with the timeline rolled to it: the file holds the position the edit
        // returns to, not the temporary rollback (#14010).
        if let Some(marker) = self.sketch_restore_marker() {
            let marker = marker.filter(|m| *m < design.features.len());
            if design.marker != marker {
                let saved = design.to_mut();
                saved.marker = marker;
                // Only the editing session needs the pieces hidden by this rollback.
                let end = marker.unwrap_or(saved.features.len());
                for f in saved.features.iter_mut().take(end).filter(|f| !f.suppressed) {
                    f.inactive_pattern_pieces = None;
                }
            }
        }
        design
    }

    /// Why plain JSON cannot carry the design this save would write.
    pub fn json_save_refusal(&self, path: &str) -> Option<String> {
        solidcraft_io::json_refusal(&self.design_saved(Some(path)))
    }

    /// [`Self::design_at`] as `file.save` and `file.save_as` write it: without the bodies of
    /// linked designs when the design is saved without them ([`Session::linked_bodies`]). Only
    /// the file's copy: the session, its history and its recovery copies keep the bodies.
    pub(crate) fn design_saved(&self, path: Option<&str>) -> std::borrow::Cow<'_, Document> {
        let mut design = self.design_at(path);
        if !self.linked_bodies {
            super::component_link::leave_out_linked_bodies(&mut design, &self.doc, self.path.as_deref());
        }
        // A drawing kept in a drawing file of its own is written there, not here, unless this is
        // a copy saved to another file. A browser's save writes the design alone, so the design
        // keeps it there.
        if !host_saving(self)
            && path.is_none_or(|path| self.writes_drawing_files(path))
            && design.drawings.iter().any(|d| self.drawing_files.contains_key(&d.id))
        {
            design.to_mut().drawings.retain(|d| !self.drawing_files.contains_key(&d.id));
        }
        // The kernel route it is saved on, when not all solidcore (`kernel_stamp`): what the
        // design records, never what it was opened with.
        let kernel = solidcraft_doc::kernel_stamp::stamp(&self.model);
        if design.kernel != kernel {
            design.to_mut().kernel = kernel;
        }
        design
    }

    /// Take up a save that ran on `done`, a [`Session::scratch`] copy of this session that
    /// `file.save` or `file.save_as` ran on (on another thread, so the window keeps drawing):
    /// the name the save gave the design, its file, and its saved state, as running the command
    /// here would have left them. What is saved is the design the file holds, `done`'s, not this
    /// one's: a change made here while the save was written is not in the file, so it stays
    /// unsaved (#6003).
    pub fn adopt_save(&mut self, done: &Session) {
        self.adopt_save_state(done, true);
    }

    /// Apply a host save while allowing edits made after it began to stay unsaved.
    pub fn adopt_host_save(&mut self, done: &Session, original_name: &str) {
        self.adopt_save_state(done, self.doc.name == original_name);
    }

    fn adopt_save_state(&mut self, done: &Session, adopt_name: bool) {
        // Taking up what the save wrote down leaves every configuration row building as it did.
        let _ = self.keeping_row_checks(false, |s| {
            s.adopt_saved(done, adopt_name);
            Ok(())
        });
    }

    fn adopt_saved(&mut self, done: &Session, adopt_name: bool) {
        let base_unmodified = done.scratch_doc.as_ref().is_some_and(|base| std::sync::Arc::ptr_eq(base, &self.doc));
        if adopt_name && done.doc.name != self.doc.name {
            let (from, to) = (self.doc.name.clone(), done.doc.name.clone());
            rename_design(self, &from, &to);
        }
        // The save's copy may differ only by what the save normalized (pinned body and link
        // names): take that up so the design is not left unsaved (#29330). A rebuild still pending
        // here (another build's saved model) is settled by this session itself (`settle_recheck`),
        // which realigns imports in the undo history and commits the design token; the copy
        // settled its own, so its document is not taken up then.
        if adopt_name && base_unmodified && self.recheck.is_none() && *self.doc != *done.doc {
            // The same names pinned here, on the same document and model, give the copy's
            // document without evaluating it: a refresh could change it again (prune the browser,
            // solve the joints), and the file would not hold that. Otherwise the copy's document
            // is taken and evaluated.
            self.pin_body_names();
            self.pin_dropped_link_names();
            if *self.doc != *done.doc {
                self.doc = done.doc.clone();
                self.refresh();
            }
        }
        // Saved to another file: the drawing files stay the original's, as the save itself had it.
        if done.saved_to_another_file {
            self.drawing_files.clear();
        }
        self.path.clone_from(&done.path);
        self.disk = done.disk;
        self.read_only = done.read_only;
        self.provenance_chain.clone_from(&done.provenance_chain);
        self.provenance.clone_from(&done.provenance);
        self.forget_dirty_answer();
        self.saved = done.saved.clone();
        self.saved_visibility = done.saved_visibility.clone();
        self.linked_bodies = done.linked_bodies;
    }

    /// The design's file was renamed (browser OPFS rename, or an equivalent host move): keep the
    /// open session on the new path, and when the design name was borrowed from the file, follow
    /// it so the tab title matches the file list (#11375). A name the user chose is kept, as on
    /// Save As.
    pub fn follow_file_rename(&mut self, old_path: &str, new_path: &str) {
        // A drawing kept in the renamed file is saved to its new name.
        for file in self.drawing_files.values_mut().filter(|file| *file == old_path) {
            new_path.clone_into(file);
        }
        if self.path.as_deref() != Some(old_path) || old_path == new_path {
            return;
        }
        if let Some(stem) = saved_name(&self.doc.name, Some(old_path), new_path, self.user_named) {
            let from = self.doc.name.clone();
            rename_design(self, &from, &stem);
        }
        self.path = Some(new_path.to_string());
    }

    /// Another program or computer wrote the design's file since it was opened or last saved:
    /// saving to it would replace that work (#5467). A file that is gone has not changed.
    pub fn disk_changed(&self) -> bool {
        match (&self.path, &self.disk) {
            (Some(path), Some(known)) => solidcraft_io::design_lock::changed_since(path, known),
            _ => false,
        }
    }

    /// Container bytes for desktop and browser saves. Only already evaluated bodies
    /// and warm meshes are eligible; saving never forces evaluation or tessellation.
    pub fn design_container(&self, compression: solidcraft_io::DesignCompression, preview: bool, cache: bool) -> solidcraft_io::Result<Vec<u8>> {
        self.design_container_at(self.path.as_deref(), compression, preview, cache)
    }

    fn design_container_at(
        &self,
        path: Option<&str>,
        compression: solidcraft_io::DesignCompression,
        preview: bool,
        cache: bool,
    ) -> solidcraft_io::Result<Vec<u8>> {
        self.container_bytes(path, compression, preview, cache, None, false)
    }

    /// The container bytes with one signed provenance record appended to `save.chain`.
    pub fn design_container_signed(
        &self,
        path: Option<&str>,
        compression: solidcraft_io::DesignCompression,
        preview: bool,
        cache: bool,
        save: &solidcraft_io::ProvenanceSave<'_>,
    ) -> solidcraft_io::Result<Vec<u8>> {
        self.container_bytes(path, compression, preview, cache, Some(save), true)
    }

    pub(crate) fn container_bytes(
        &self,
        path: Option<&str>,
        compression: solidcraft_io::DesignCompression,
        preview: bool,
        cache: bool,
        provenance: Option<&solidcraft_io::ProvenanceSave<'_>>,
        saving: bool,
    ) -> solidcraft_io::Result<Vec<u8>> {
        if self.forms_prototype.is_some() {
            return Err(solidcraft_io::IoError::Invalid("finish or cancel the active Form before saving the design".into()));
        }
        let design = if saving { self.design_saved(path) } else { self.design_at(path) };
        // The saved model and the thumbnail hold the linked bodies too: a file saved without
        // them has neither, and evaluates when it opens.
        let cache = cache && !(design.linked_bodies_left_out && !design.links.is_empty());
        let geometry = cache.then(|| saved_geometry(self, &design)).flatten();
        let preview = preview.then(|| saved_preview(self)).flatten();
        let thumbnail = cache.then(|| crate::thumbnail::png(self)).flatten();
        match provenance {
            Some(save) => solidcraft_io::write_design_container_with_provenance(
                &design,
                compression,
                preview.as_ref(),
                geometry.as_ref(),
                thumbnail.as_deref(),
                save,
            ),
            // The container the design was opened from: its blobs whose content has not changed
            // are copied as they are, instead of being encoded and compressed again. A part is
            // copied only when its name (the SHA-256 of its content), length and CRC-32 match what
            // this save writes, so the file reads back the same either way.
            None => match self.reuse_container().as_deref() {
                Some(bytes) => solidcraft_io::write_design_container_reusing(
                    &design,
                    compression,
                    preview.as_ref(),
                    geometry.as_ref(),
                    thumbnail.as_deref(),
                    bytes,
                ),
                None => solidcraft_io::write_design_container_with_thumbnail(
                    &design,
                    compression,
                    preview.as_ref(),
                    geometry.as_ref(),
                    thumbnail.as_deref(),
                ),
            },
        }
    }

    /// The container the design was opened from, read for a save to copy its unchanged blobs:
    /// `None` when the design has never been saved, the file is not a container (a design script),
    /// something else wrote the file since it was opened or saved here, or nothing is imported (an
    /// import's source text is the part a save cannot encode cheaply). Each copied part is checked
    /// against the content being saved as well, so a file replaced after this check is not copied
    /// from either. Read here and dropped when the save returns, so nothing is kept between saves.
    fn reuse_container(&self) -> Option<Vec<u8>> {
        let path = self.path.as_deref()?;
        let imported = self.doc.features.iter().any(|f| matches!(&f.kind, solidcraft_doc::FeatureKind::Import { .. }));
        if !imported {
            return None;
        }
        let known = self.disk.as_ref()?;
        if solidcraft_io::design_lock::changed_since(path, known) {
            return None;
        }
        solidcraft_io::read_container_bytes(path)
    }
}

/// Whether `nodes` mentions any body slot in the file's product tree.
fn step_nodes_have_bodies(nodes: &[solidcraft_kernel::StepNode]) -> bool {
    nodes.iter().any(|node| !node.bodies.is_empty() || step_nodes_have_bodies(&node.children))
}

/// Whether any non-skipped body slot in `nodes` is missing or blank in `body_names`.
fn step_node_has_unpinned_body(nodes: &[solidcraft_kernel::StepNode], skip: &[u64], body_names: &[String]) -> bool {
    nodes.iter().any(|node| {
        node.bodies.iter().any(|&slot| !skip.contains(&(slot as u64)) && body_names.get(slot).is_none_or(|n| n.trim().is_empty()))
            || step_node_has_unpinned_body(&node.children, skip, body_names)
    })
}

/// Whether a non-suppressed rolled-back feature past the history marker still lacks pinned
/// `body_names` for bodies it produces (e.g. an import saved with empty `body_names`).
fn rolled_back_feature_needs_body_names(f: &solidcraft_doc::Feature) -> bool {
    use solidcraft_doc::{FeatureKind, Operation};
    let has_no_names = f.body_names.iter().all(|n| n.trim().is_empty());
    match &f.kind {
        FeatureKind::Import { step, components, skip, records, .. } => {
            if step.is_empty() && records.is_none() {
                return false;
            }
            if let Some(records) = records {
                return (0..records.bodies.len())
                    .any(|slot| !skip.contains(&(slot as u64)) && f.body_names.get(slot).is_none_or(|n| n.trim().is_empty()));
            }
            if f.body_names.iter().enumerate().any(|(slot, n)| !skip.contains(&(slot as u64)) && n.trim().is_empty()) {
                return true;
            }
            if step_nodes_have_bodies(components) {
                step_node_has_unpinned_body(components, skip, &f.body_names)
            } else {
                !f.body_names.iter().enumerate().any(|(slot, n)| !skip.contains(&(slot as u64)) && !n.trim().is_empty())
            }
        }
        FeatureKind::MeshImport { meshes, .. } => (0..meshes.len()).any(|slot| f.body_names.get(slot).is_none_or(|n| n.trim().is_empty())),
        FeatureKind::Pattern { bodies, join: false, .. } if !bodies.is_empty() => {
            has_no_names || (f.pins_every_body_name() && f.pattern_names_in_order)
        }
        FeatureKind::Mirror { bodies, combine: false, .. } if !bodies.is_empty() => has_no_names,
        FeatureKind::Move { bodies, copy: true, .. } if !bodies.is_empty() => has_no_names,
        FeatureKind::Extrude { operation: Operation::NewBody, .. }
        | FeatureKind::Revolve { operation: Operation::NewBody, .. }
        | FeatureKind::Box { operation: Operation::NewBody, .. }
        | FeatureKind::Cylinder { operation: Operation::NewBody, .. }
        | FeatureKind::Sphere { operation: Operation::NewBody, .. }
        | FeatureKind::Torus { operation: Operation::NewBody, .. }
        | FeatureKind::Cone { operation: Operation::NewBody, .. }
        | FeatureKind::Wedge { operation: Operation::NewBody, .. }
        | FeatureKind::Loft { operation: Operation::NewBody, .. }
        | FeatureKind::Sweep { operation: Operation::NewBody, .. }
        | FeatureKind::Pipe { operation: Operation::NewBody, .. }
        | FeatureKind::SolidSweep { operation: Operation::NewBody, .. }
        | FeatureKind::CableBody { .. }
        | FeatureKind::Coil { operation: Operation::NewBody, .. }
        | FeatureKind::BoundaryFill { operation: Operation::NewBody, .. }
        | FeatureKind::Thicken { operation: Operation::NewBody, .. }
        | FeatureKind::SurfaceNetwork { operation: Operation::NewBody, .. } => has_no_names,
        _ => false,
    }
}

/// The evaluated model a save keeps, so opening need not rebuild it: only the finished evaluation
/// of `design`, the document saved (no sketch being edited, no uncaptured moves; valid features
/// are still kept when another feature has an error, #18815). Placements only shown, as an
/// exploded view shows them, are no such move: the model is evaluated from the design alone, so
/// they leave it the design's (#30315). While an import's check of
/// its parts or a feature's check still runs, the save does not wait for it (#20133): it keeps
/// the model as it stands, marked unchecked, which no build takes as the design's model but a
/// window shows at once while it rebuilds the design
/// ([`solidcraft_doc::Model::saved_unchecked`]).
fn saved_geometry(s: &Session, design: &Document) -> Option<solidcraft_doc::SavedModel> {
    saved_geometry_within(s, design, solidcraft_io::max_model_records())
}

/// [`saved_geometry`] for a model whose records can take `limit` bytes as text.
fn saved_geometry_within(s: &Session, design: &Document, limit: usize) -> Option<solidcraft_doc::SavedModel> {
    if s.active_sketch.is_some() || s.moved_uncaptured() || s.model.state().bodies.is_empty() {
        return None;
    }
    // Its sketches alone are more than a file's saved model holds: putting the model together took
    // many times the memory of the design, and then it was left out (#37011).
    if !s.model.final_sketches_fit(limit) {
        return None;
    }
    s.model.saved_if_checked(design).or_else(|| s.model.saved_unchecked(design))
}

/// The model of `design` to keep a copy of for the next open: [`saved_geometry`] without waiting
/// for the imports' checks ([`solidcraft_doc::Model::saved_now`]). None when the copy could not be
/// kept for its size.
pub(super) fn saved_geometry_now(s: &Session, design: &Document) -> Option<(solidcraft_doc::SavedModel, solidcraft_doc::PendingChecks)> {
    kept_copy(s, design, solidcraft_io::max_model_records())
}

/// [`saved_geometry_now`] for a copy whose records can take `limit` bytes as text.
fn kept_copy(s: &Session, design: &Document, limit: usize) -> Option<(solidcraft_doc::SavedModel, solidcraft_doc::PendingChecks)> {
    if s.active_sketch.is_some() || s.moved_uncaptured() || s.model.state().bodies.is_empty() {
        return None;
    }
    // Its sketches alone are more than a kept copy holds: making the copy took several times the
    // memory of opening the design, and then it was not kept (#37011).
    if !s.model.final_sketches_fit(limit) {
        log::info!("the opened design's model is too large to keep a copy of");
        return None;
    }
    s.model.saved_now(design)
}

/// Cache only warm display geometry. A save never waits for an unevaluated mesh.
fn saved_preview(s: &Session) -> Option<solidcraft_io::DesignPreview> {
    // Nor while a joint drag shows a frame, or a motion preview shows its poses: the world
    // placed for them is not the design's.
    if s.active_sketch.is_some()
        || !s.pending_moves.is_empty()
        || s.pending_poses.is_some()
        || !s.drag_moves().is_empty()
        || s.model.results.iter().any(|r| r.error.is_some())
    {
        return None;
    }
    let world = s.cached_world_state()?;
    if world.bodies.is_empty() || world.bodies.len() > 1024 {
        return None;
    }
    let mut preview = solidcraft_io::DesignPreview::default();
    let mut bytes = 0usize;
    let mut triangles = 0usize;
    // The bodies kept in full so far, by the feature that made them and their mesh's size: a part
    // placed again is one of them, moved, and is kept as its placement (#31607). The budget above
    // counts every body's whole mesh all the same, so the same designs keep a preview.
    type Full<'a> = (usize, &'a solidcraft_doc::ModelBody, std::sync::Arc<solidcraft_geom::Mesh>);
    let mut full: std::collections::HashMap<(u64, usize, usize), Vec<Full<'_>>> = std::collections::HashMap::new();
    for body in &world.bodies {
        let mesh = body.cached_mesh()?;
        bytes =
            bytes.saturating_add(mesh.positions.len().saturating_mul(24)).saturating_add(mesh.triangles.len().saturating_mul(84)).saturating_add(32);
        triangles = triangles.saturating_add(mesh.triangles.len());
        if bytes > 8 << 20 || triangles > 100_000 {
            return None;
        }
        let alike = full.entry((body.feature, mesh.positions.len(), mesh.triangle_count())).or_default();
        let copy = alike.iter().find_map(|(of, shown, shown_mesh)| placed_copy(*of, shown, shown_mesh, body, &mesh));
        match copy {
            Some(_) => preview.meshes.push(solidcraft_doc::MeshData {
                name: body.name.clone(),
                positions: Default::default(),
                triangles: Default::default(),
                color: s.doc.body_color(body),
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }),
            None => {
                alike.push((preview.meshes.len(), body, mesh.clone()));
                preview.meshes.push(mesh_data(&s.doc, body, &mesh));
            }
        }
        preview.instances.push(copy);
    }
    Some(preview)
}

/// `body` as the body `shown` (kept in full as mesh `of` of a preview) placed again: the placement
/// that takes `shown` to `body`, when `body`'s display mesh is `shown`'s moved by it. The two
/// frames say where the placement would be; the meshes say whether it is one, so two bodies that
/// only share a feature (a pattern's copies, a split's pieces) are each kept in full. So are two
/// whose vertices and triangles agree but whose shading normals or fan diagonals do not: a copy
/// is drawn as the body it shows.
fn placed_copy(
    of: usize,
    shown: &solidcraft_doc::ModelBody,
    shown_mesh: &solidcraft_geom::Mesh,
    body: &solidcraft_doc::ModelBody,
    mesh: &solidcraft_geom::Mesh,
) -> Option<solidcraft_io::PreviewInstance> {
    if shown.body.fan_diagonals() != body.body.fan_diagonals() {
        return None;
    }
    let back = solidcraft_doc::mat_inverse(&shown.source_transform)?;
    let placement = solidcraft_doc::mat_mul(&body.source_transform, &back);
    solidcraft_math::placed_copy::mesh_is_placed_copy(shown_mesh, mesh, &placement).then_some(solidcraft_io::PreviewInstance { of, placement })
}

/// `body`'s mesh `mesh`, in the design's coordinates, as mesh data with the body's name and colour.
pub(super) fn mesh_data(doc: &Document, body: &solidcraft_doc::ModelBody, mesh: &solidcraft_geom::Mesh) -> solidcraft_doc::MeshData {
    solidcraft_doc::MeshData {
        name: body.name.clone(),
        positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
        triangles: mesh.triangles.iter().flatten().copied().collect(),
        color: doc.body_color(body),
        corner_normals: mesh.triangles.iter().flatten().filter_map(|&i| mesh.normals.get(i as usize)).flat_map(|n| [n.x, n.y, n.z]).collect(),
        fan_diagonals: fan_diagonal_data(body, mesh),
    }
}

/// The body's fan diagonals as vertex indices into `mesh`, which is not the welded index space
/// the kernel's marks name: a display mesh repeats every welded vertex at each of its triangle
/// corners (a flatten's copy is one such). Each mark names two welded vertices; a corner of
/// `mesh` holding exactly those coordinates is the mark's end there. One corner per end is
/// enough: reopening welds a mesh by exact coordinates, so the pair converges onto the welded
/// vertices it named (#26924).
fn fan_diagonal_data(body: &solidcraft_doc::ModelBody, mesh: &solidcraft_geom::Mesh) -> std::sync::Arc<[u32]> {
    let Some(marks) = body.body.fan_diagonals().filter(|m| !m.is_empty()) else { return Default::default() };
    let Some((welded, _)) = body.body.triangle_mesh() else { return Default::default() };
    let mut corner: std::collections::HashMap<[u64; 3], u32> = std::collections::HashMap::with_capacity(mesh.positions.len());
    for (k, p) in mesh.positions.iter().enumerate() {
        let Ok(k) = u32::try_from(k) else { continue };
        corner.entry([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).or_insert(k);
    }
    let end = |v: u32| welded.get(v as usize).map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).and_then(|key| corner.get(&key).copied());
    let mut out = Vec::with_capacity(marks.len().saturating_mul(2));
    for &[a, b] in marks {
        if let (Some(i), Some(j)) = (end(a), end(b)) {
            out.push(i.min(j));
            out.push(i.max(j));
        }
    }
    out.into()
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    let path = match str_(p, "path") {
        Some(x) if !x.trim().is_empty() => x.to_string(),
        _ => s.path.clone().ok_or_else(|| bad("file.save", "the design has no file yet: give a `path`"))?,
    };
    let also = super::also_export::formats("file.save", p, s)?;
    let saved = write(
        s,
        "file.save",
        &path,
        str_(p, "format").unwrap_or(default_design_format(&path)),
        str_(p, "compression").unwrap_or("fast"),
        cache_level(p)?,
        bool_(p, "preview").unwrap_or(false),
        bool_(p, "cache").unwrap_or(true),
        bool_(p, "linked_bodies"),
        bool_(p, "overwrite").unwrap_or(false),
        bool_(p, "sign").unwrap_or(false),
        str_(p, "signing_key"),
    )?;
    Ok(also_export(s, &path, &also, saved))
}

/// The reply of a save that wrote the design, with the files `also_export` asked for written
/// beside it ([`super::also_export::export_beside`]). Called once the design file is written: an
/// export that fails is listed with its error in `also_exported`, and the save still succeeded.
fn also_export(s: &mut Session, path: &str, formats: &[&str], mut reply: Value) -> Value {
    if formats.is_empty() {
        return reply;
    }
    let written = super::also_export::export_beside(s, path, formats, None, None);
    if let (Some(fields), Ok(list)) = (reply.as_object_mut(), serde_json::to_value(written)) {
        fields.insert("also_exported".into(), list);
    }
    reply
}

/// A save's `cache_level`: the Deflate level of the saved model, for that save. Left out, the
/// save uses the design's own level, else the default. Like the other words of a save, the message names `file.save`.
fn cache_level(p: &Value) -> Result<Option<u8>> {
    let levels = solidcraft_io::SAVED_MODEL_LEVELS;
    match p.get("cache_level") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|level| u8::try_from(level).ok())
            .filter(|level| levels.contains(level))
            .map(Some)
            .ok_or_else(|| bad("file.save", format!("`cache_level` must be a whole number from {} to {}, not {v}", levels.start(), levels.end()))),
    }
}

fn default_design_format(path: &str) -> &'static str {
    if std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json")) { "json" } else { "container" }
}

fn save_as(s: &mut Session, p: &Value) -> Result<Value> {
    let path = path_arg(p, "file.save_as")?.to_string();
    let also = super::also_export::formats("file.save_as", p, s)?;
    let saved = write(
        s,
        "file.save_as",
        &path,
        str_(p, "format").unwrap_or(default_design_format(&path)),
        str_(p, "compression").unwrap_or("fast"),
        cache_level(p)?,
        bool_(p, "preview").unwrap_or(false),
        bool_(p, "cache").unwrap_or(true),
        bool_(p, "linked_bodies"),
        bool_(p, "overwrite").unwrap_or(false),
        bool_(p, "sign").unwrap_or(false),
        str_(p, "signing_key"),
    )?;
    Ok(also_export(s, &path, &also, saved))
}

/// `file.package` (#23178): the design with every link broken
/// ([`super::component_link::unlinked`]), written to a new file without the rebuild cache. The
/// session's own design and file stay as they are.
fn package(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.package";
    let path = path_arg(p, cmd)?.to_string();
    let format = str_(p, "format").unwrap_or(default_design_format(&path));
    let compression = str_(p, "compression").unwrap_or("compact");
    let keep_history = bool_(p, "keep_history").unwrap_or(true);
    let as_mesh: std::collections::BTreeSet<String> = string_list(cmd, p, "as_mesh")?.into_iter().collect();
    if keep_history && !as_mesh.is_empty() {
        return Err(bad(cmd, "`as_mesh` needs `keep_history: false`: a package with history keeps every body as its features build it"));
    }
    let quality = mesh_quality(p, cmd)?;
    // A package's meshes (for `as_mesh` bodies) are shaped: a compact one is refused, not ignored (#24520).
    refuse_compact(p, cmd)?;
    // The package is a new file: never the design it is made from, nor a file that design links.
    let target = std::path::Path::new(&path);
    if s.path.as_deref().is_some_and(|own| super::design_link::same_file(std::path::Path::new(own), target)) {
        return Err(bad(cmd, format!("{path} is this design's own file: package it to a new file, so the design stays as it is")));
    }
    if let Some(link) = s.doc.links.values().find(|l| super::design_link::same_file(&super::design_link::resolve(s.path.as_deref(), &l.path), target))
    {
        return Err(bad(cmd, format!("{path} is a file this design links ({}): package it to a new file", link.path)));
    }
    let unlinked = super::component_link::unlinked(s)?;
    // Without history: the bodies only, each exact B-rep or a mesh (#23179).
    let (mut package, breps, meshes, left_out) = if keep_history {
        (unlinked.session, Vec::new(), Vec::new(), Vec::new())
    } else {
        use super::package_flatten::{BodyKind, FlattenOptions, flattened};
        let bodies = as_mesh.into_iter().map(|name| (name, BodyKind::Mesh)).collect();
        let flat = flattened(&unlinked.session, &FlattenOptions { default: BodyKind::Brep, bodies, quality: quality.quality, joints: None })?;
        (flat.session, flat.breps, flat.meshes, flat.left_out)
    };
    // The rebuild cache and display meshes stay out: opening the package rebuilds the model from
    // the history. No links are left, so every imported body is in the file.
    let saved = write(&mut package, cmd, &path, format, compression, None, false, false, Some(true), false, false, None)?;
    let mut warnings = unlinked.warnings;
    warnings.extend(saved["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
    serde_json::to_value(PackageResult {
        path,
        bytes: saved["bytes"].as_u64().and_then(|b| usize::try_from(b).ok()).unwrap_or(0),
        brought_in: unlinked.brought_in,
        not_included: unlinked.not_included,
        notices: unlinked.notices,
        breps,
        meshes,
        left_out,
        warnings,
        param_warnings: Vec::new(),
    })
    .map_err(|e| bad(cmd, e.to_string()))
}

/// Why `file.save_all` skips a dirty session without writing or prompting (`None`: eligible to save).
pub fn save_all_skip_reason(s: &Session) -> Option<&'static str> {
    let Some(path) = s.path.as_deref() else {
        return Some("untitled");
    };
    if solidcraft_io::vfs::check(path).is_err() {
        return Some("outside_allowed_paths");
    }
    if s.read_only {
        return Some("read_only");
    }
    if s.disk_changed() {
        return Some("changed_on_disk");
    }
    if s.forms_prototype.is_some() {
        return Some("active_form");
    }
    if s.moved_uncaptured() {
        return Some("uncaptured_position");
    }
    None
}

/// The `reason` and `error` `file.save_all` gives for a design whose save failed.
pub fn save_all_failure(e: &EngineError) -> (String, Option<String>) {
    match e {
        // As [`save_all_skip_reason`] has it: the file changed only once the save was under way.
        EngineError::FileChangedOnDisk(_) => ("changed_on_disk".to_owned(), None),
        e => ("error".to_owned(), Some(e.to_string())),
    }
}

fn save_all(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.save_all";
    if !p.is_null() && !p.is_object() {
        return Err(bad(cmd, "parameters must be a JSON object"));
    }
    let p = if p.is_null() { Value::Object(Default::default()) } else { p.clone() };
    let SaveAllParams {} = serde_json::from_value(p).map_err(|e| bad(cmd, e.to_string()))?;
    let mut saved = Vec::new();
    let mut skipped = Vec::new();
    if s.is_dirty() && !s.unchanged_import() {
        if let Some(reason) = save_all_skip_reason(s) {
            let path = s.path.clone().filter(|path| solidcraft_io::vfs::check(path).is_ok());
            skipped.push(SaveAllSkipped {
                document_id: s.document_id.clone(),
                name: s.doc.name.clone(),
                path,
                reason: reason.to_owned(),
                error: None,
            });
        } else {
            match save(s, &json!({})) {
                Ok(v) => {
                    let result: SaveResult = serde_json::from_value(v).map_err(|e| bad(cmd, e.to_string()))?;
                    saved.push(result);
                }
                Err(e) => {
                    let path = s.path.clone().filter(|path| solidcraft_io::vfs::check(path).is_ok());
                    let (reason, error) = save_all_failure(&e);
                    skipped.push(SaveAllSkipped { document_id: s.document_id.clone(), name: s.doc.name.clone(), path, reason, error });
                }
            }
        }
    }
    let reply = SaveAllResult { saved_count: saved.len(), skipped_count: skipped.len(), saved, skipped, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// A mesh export's `quality`: standard (as every export was) unless asked for (#4747), or one
/// chord tolerance in mm for every body when `chord` is given (#20393). Both given are refused.
fn chord_quality(p: &Value, cmd: &str) -> Result<solidcraft_io::MeshQuality> {
    let chord = match p.get("chord") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_f64().and_then(solidcraft_io::MeshQuality::from_chord).ok_or_else(|| {
            bad(cmd, format!("`chord` must be a number of mm from {} to {}, not {v}", solidcraft_io::MIN_CHORD, solidcraft_io::MAX_CHORD))
        })?),
    };
    match (p.get("quality"), chord) {
        (None | Some(Value::Null), Some(chord)) => Ok(chord),
        (None | Some(Value::Null), None) => Ok(solidcraft_io::MeshQuality::default()),
        (Some(_), Some(_)) => Err(bad(cmd, "give `quality` or `chord`, not both: `chord` sets the tolerance `quality` would")),
        (Some(v), None) => v
            .as_str()
            .and_then(solidcraft_io::MeshQuality::from_name)
            .ok_or_else(|| bad(cmd, format!("`quality` must be standard, fine or finest, not {v}"))),
    }
}

/// A mesh export's `flat_faces`: `shaped` (the default, as every export was) or `compact`, each
/// face on a plane meshed from its boundary alone, so a box is 12 triangles (#24520).
fn flat_faces(p: &Value, cmd: &str) -> Result<solidcraft_kernel::PlanarFaces> {
    match p.get("flat_faces") {
        None | Some(Value::Null) => Ok(solidcraft_kernel::PlanarFaces::Shaped),
        Some(v) => match v.as_str() {
            Some("shaped") => Ok(solidcraft_kernel::PlanarFaces::Shaped),
            Some("compact") => Ok(solidcraft_kernel::PlanarFaces::Compact),
            _ => Err(bad(cmd, format!("`flat_faces` must be shaped or compact, not {v}"))),
        },
    }
}

/// A mesh export's `curved_faces`: `shaped` (the default, as every export was) or `chord`, each
/// curved face refined to the chord alone, with no shaping to an angle (#25950).
fn curved_faces(p: &Value, cmd: &str) -> Result<solidcraft_kernel::CurvedFaces> {
    match p.get("curved_faces") {
        None | Some(Value::Null) => Ok(solidcraft_kernel::CurvedFaces::Shaped),
        Some(v) => match v.as_str() {
            Some("shaped") => Ok(solidcraft_kernel::CurvedFaces::Shaped),
            Some("chord") => Ok(solidcraft_kernel::CurvedFaces::Chord),
            _ => Err(bad(cmd, format!("`curved_faces` must be shaped or chord, not {v}"))),
        },
    }
}

/// `flat_faces: compact` and `curved_faces: chord` refused by an export that does not write that
/// mesh, rather than ignored (#24520, #25950): `file.export` for formats other than STL, 3MF and
/// OBJ, and the SDF and URDF exports, which `file.export_sdf` and `file.export_urdf` also reach.
fn refuse_compact(p: &Value, cmd: &str) -> Result<()> {
    if flat_faces(p, cmd)? == solidcraft_kernel::PlanarFaces::Compact {
        return Err(bad(cmd, "`flat_faces: compact` is for STL, 3MF and OBJ: the other formats do not write this mesh"));
    }
    if curved_faces(p, cmd)? == solidcraft_kernel::CurvedFaces::Chord {
        return Err(bad(cmd, "`curved_faces: chord` is for STL, 3MF and OBJ: the other formats do not write this mesh"));
    }
    Ok(())
}

/// A mesh export's [`chord_quality`], [`flat_faces`] and [`curved_faces`].
fn mesh_quality(p: &Value, cmd: &str) -> Result<solidcraft_io::MeshOptions> {
    Ok(solidcraft_io::MeshOptions { quality: chord_quality(p, cmd)?, planar: flat_faces(p, cmd)?, curved: curved_faces(p, cmd)? })
}

/// The 3MF parts a mesh export's `objects` asks for (#8139): none for `body` (the default, one
/// object per body), or for `component` one part per placement of a component with two or more
/// bodies ([`component_parts`]). Other formats have no parts, so `component` is refused there.
pub(super) fn mesh_parts(s: &Session, p: &Value, cmd: &str, format: Format) -> Result<Vec<(String, Vec<String>)>> {
    match p.get("objects") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(v) => match v.as_str() {
            Some("body") => Ok(Vec::new()),
            Some("component") if format.takes("objects") => Ok(component_parts(s)),
            Some("component") => Err(bad(cmd, "`objects: component` is for 3MF: other formats have no parts")),
            _ => Err(bad(cmd, format!("`objects` must be body or component, not {v}"))),
        },
    }
}

/// Each placement of a component that holds two or more bodies, by its occurrence's name, with
/// the names its bodies have where they are placed (as the export names them). The design's own
/// bodies and a component's single body are left out: they stay objects of their own.
fn component_parts(s: &Session) -> Vec<(String, Vec<String>)> {
    let doc = &s.doc;
    if doc.occurrences.is_empty() {
        return Vec::new();
    }
    let st = s.model.state();
    let owners = doc.model_body_components(&st);
    let names = solidcraft_doc::WorldNames::new(doc, &st);
    doc.placements()
        .into_iter()
        .filter(|(comp, _, _)| *comp != 0)
        .filter_map(|(comp, path, _)| {
            let bodies: Vec<String> =
                st.bodies.iter().zip(&owners).filter(|(_, owner)| **owner == comp).map(|(b, _)| names.name(&b.name, comp, &path)).collect();
            let name = path.last().and_then(|id| doc.occurrences.iter().find(|o| o.id == *id)).map(|o| o.name.clone()).unwrap_or_default();
            (bodies.len() >= 2).then_some((name, bodies))
        })
        .collect()
}

/// The bodies named `bodies`, by the names the export gives them where they are placed
/// ([`solidcraft_doc::WorldNames`]), as the placements and model bodies that
/// [`solidcraft_io::step_assembly_of`] keeps. A name that no placed body has is skipped, as a
/// STEP of bodies skips it.
fn chosen_placements(s: &Session, bodies: &[String]) -> std::collections::HashMap<solidcraft_io::ChosenBody, String> {
    let doc = &s.doc;
    let st = s.model.state();
    let owners = doc.model_body_components(&st);
    let names = solidcraft_doc::WorldNames::new(doc, &st);
    let wanted: std::collections::HashSet<&str> = bodies.iter().map(String::as_str).collect();
    let mut chosen = std::collections::HashMap::new();
    for (comp, path, _) in doc.placements() {
        for (i, (b, owner)) in st.bodies.iter().zip(&owners).enumerate() {
            if *owner != comp {
                continue;
            }
            let world = names.name(&b.name, comp, &path);
            if wanted.contains(world.as_str()) {
                chosen.insert((path.clone(), i), world);
            }
        }
    }
    chosen
}

fn export_to(
    s: &Session,
    cmd: &str,
    path: &str,
    format: Format,
    bodies: &[String],
    parts: &[(String, Vec<String>)],
    quality: solidcraft_io::MeshOptions,
    hierarchy: bool,
) -> Result<Value> {
    let bodies = Written { bodies, only_curves: false, curves: None };
    export_to_stamped(s, cmd, path, format, &bodies, parts, quality, hierarchy, false, true)
}

/// What an export writes of the design.
struct Written<'a> {
    /// The placed bodies, by name: every body when empty.
    bodies: &'a [String],
    /// No body at all: `visible_only` with none shown, and curves to write.
    only_curves: bool,
    /// The sketches whose curves go beside the bodies (STEP and IGES).
    curves: Option<export_curves::Request>,
}

/// The painted world an exact export writes, with the curves asked for and what they say.
struct WrittenState {
    state: solidcraft_doc::ModelState,
    sets: Vec<solidcraft_kernel::CurveSet>,
    warnings: Vec<String>,
}

impl Written<'_> {
    /// The placed bodies, painted, without any where only curves are written, and the curves.
    fn world(&self, s: &Session, cmd: &str) -> Result<WrittenState> {
        let mut state = solidcraft_profile::scope("export", "world_state", || s.world_state()).map(|world| s.doc.painted(&world))?;
        if self.only_curves {
            state.bodies.clear();
        }
        let Some(asked) = &self.curves else { return Ok(WrittenState { state, sets: Vec::new(), warnings: Vec::new() }) };
        let export_curves::Curves { sets, mut warnings } = asked.placed(s, cmd)?;
        some_curves(cmd, sets.is_empty(), state.bodies.is_empty(), &mut warnings)?;
        Ok(WrittenState { state, sets, warnings })
    }
}

/// Says that curves were asked for and no sketch gave any: a warning beside bodies, a refusal where
/// the file would hold nothing.
fn some_curves(cmd: &str, no_curves: bool, no_bodies: bool, warnings: &mut Vec<String>) -> Result<()> {
    if !no_curves {
        return Ok(());
    }
    let why = "`sketch_curves`: no visible sketch has curves to export; show one, or name it";
    if no_bodies {
        warnings.push(format!("{why}. There are no bodies either, so nothing was written"));
        return Err(bad(cmd, warnings.join("; ")));
    }
    warnings.push(why.into());
    Ok(())
}

/// The STEP text `bytes` with the design's provenance stamp in its FILE_DESCRIPTION
/// (`solidcraft_io::export_stamp`), and the stamp as the reply reports it.
fn stamp_step(s: &Session, cmd: &str, bytes: Vec<u8>) -> Result<(Vec<u8>, Option<crate::schema::export_stamp::StampReport>)> {
    // a copy exporting for its design carries the design's stamp (`Session::stamp_as`)
    let stamp = match &s.stamp_as {
        Some(stamp) => stamp.clone(),
        None => super::export_stamp::design_stamp(s).map_err(|why| bad(cmd, format!("the provenance stamp could not be made: {why}")))?,
    };
    let text = String::from_utf8(bytes).map_err(|e| EngineError::Other(e.to_string()))?;
    let stamped = stamp.into_step(&text).map_err(|why| bad(cmd, why))?;
    Ok((stamped.into_bytes(), Some(super::export_stamp::report(&stamp, None))))
}

fn export_step_assembly(
    s: &Session,
    cmd: &str,
    path: &str,
    stamp: bool,
    root: StepAssemblyRoot,
    options: StepAssemblyOptions,
    curves: Option<&export_curves::Request>,
) -> Result<Value> {
    let name = std::path::Path::new(path).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| s.doc.name.clone());
    let proof_notes = prove_for_export(s, &[])?;
    let painted = solidcraft_profile::scope("export", "painted", || s.doc.painted(&s.model.state()));
    let mut said = Vec::new();
    let sets = match curves {
        Some(asked) => {
            let found = asked.by_component(s, cmd, root)?;
            said = found.warnings;
            some_curves(cmd, found.sets.is_empty(), painted.bodies.is_empty(), &mut said)?;
            found.sets
        }
        None => solidcraft_io::ComponentCurves::new(),
    };
    let (bytes, mut warnings) =
        solidcraft_profile::scope("export", "write", || solidcraft_io::step_assembly_from(&s.doc, &painted, &sets, &name, root, options))?;
    warnings.extend(said);
    if s.moved_uncaptured() {
        warnings.push("a moved component is written where it was before the move: component.capture_position keeps the move".into());
    }
    let (bytes, stamped) = if stamp { stamp_step(s, cmd, bytes)? } else { (bytes, None) };
    write_export_reply(path, Format::STEP, &bytes, warnings, proof_notes, stamped)
}

/// The STEP of `bodies`, chosen in a design with components: they keep the components they are
/// placed in, by name, as the whole design's assembly does (#31156). The poses are those the view
/// shows (a previewed motion's), as the bodies of a design without components are written; an
/// occurrence moved and not captured stays where it was, with a warning. `curves` are at the
/// placements they are asked for at, in the product of their component there.
fn export_chosen_step(
    s: &Session,
    cmd: &str,
    path: &str,
    stamp: bool,
    bodies: &[String],
    options: StepAssemblyOptions,
    curves: Option<&export_curves::Request>,
) -> Result<Value> {
    let name = std::path::Path::new(path).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| s.doc.name.clone());
    let proof_notes = prove_for_export(s, bodies)?;
    let posed;
    let doc: &solidcraft_doc::Document = if s.pending_poses.is_some() {
        let mut shown = (*s.doc).clone();
        shown.assembly.poses = s.shown_poses().into_owned();
        posed = shown;
        &posed
    } else {
        &s.doc
    };
    let chosen = chosen_placements(s, bodies);
    let mut said = Vec::new();
    let sets = match curves {
        Some(asked) => {
            let found = asked.by_placement(s, cmd, doc)?;
            said = found.warnings;
            some_curves(cmd, found.sets.is_empty(), chosen.is_empty(), &mut said)?;
            found.sets
        }
        None => solidcraft_io::PlacedCurves::default(),
    };
    let (bytes, mut warnings) = solidcraft_io::step_assembly_of(doc, &s.doc.painted(&s.model.state()), &name, &chosen, &sets, options)?;
    warnings.extend(said);
    if s.moved_uncaptured() {
        warnings.push("a moved component is written where it was before the move: component.capture_position keeps the move".into());
    }
    let (bytes, stamped) = if stamp { stamp_step(s, cmd, bytes)? } else { (bytes, None) };
    write_export_reply(path, Format::STEP, &bytes, warnings, proof_notes, stamped)
}

/// [`export_to`]; a STEP file with `stamp` carries the design's provenance stamp in its header.
#[allow(clippy::too_many_arguments)]
fn export_to_stamped(
    s: &Session,
    cmd: &str,
    path: &str,
    format: Format,
    written: &Written<'_>,
    parts: &[(String, Vec<String>)],
    quality: solidcraft_io::MeshOptions,
    hierarchy: bool,
    stamp: bool,
    instance_suffix: bool,
) -> Result<Value> {
    let bodies = written.bodies;
    if format == Format::OBJ {
        // The colours of the bodies go in a material library beside the mesh file.
        return export_obj(s, path, bodies, quality);
    }
    if format == Format::GLB {
        return export_glb(s, cmd, path, bodies, quality, hierarchy);
    }
    if format.only_by_cadmpeg() {
        return export_cadmpeg(s, cmd, path, bodies, quality, format, CadmpegChoices::default());
    }
    // A design with components exports as a STEP assembly; otherwise bodies as placed.
    if format == Format::STEP && !s.doc.occurrences.is_empty() && !written.only_curves {
        let options = StepAssemblyOptions { instance_suffix, ..Default::default() };
        if !bodies.is_empty() {
            return export_chosen_step(s, cmd, path, stamp, bodies, options, written.curves.as_ref());
        }
        return export_step_assembly(s, cmd, path, stamp, StepAssemblyRoot::Design, options, written.curves.as_ref());
    }
    let name = std::path::Path::new(path).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| s.doc.name.clone());
    // What meshing the bodies reported (STL and 3MF): each face the mesh path left short of the
    // smallest angle or the chord tolerance, as the reply's warnings.
    let mut warnings = Vec::new();
    // With Certify Geometry on, the blends are proved before the file is written ([`prove_for_export`]);
    // off, the bodies are written as built.
    let proof_notes = if format == Format::STEP && !written.only_curves { prove_for_export(s, bodies)? } else { Vec::new() };
    let bytes = if written.curves.is_some() {
        let WrittenState { state, sets, warnings: said } = written.world(s, cmd)?;
        let bytes;
        (bytes, warnings) = solidcraft_profile::scope("export", "write", || {
            solidcraft_io::export_with_curves_noted(&state, bodies, &sets, format, &name, &s.doc.metadata, quality)
        })?;
        warnings.extend(said);
        bytes
    } else if format == Format::DESIGN {
        check_plugin_data_destination(s, path, false)?;
        warnings.extend(s.doc.plugin_data.summary_warning());
        if !bodies.is_empty() {
            return Err(bad(cmd, "design JSON exports the complete document; omit bodies"));
        }
        solidcraft_io::write_design(&s.design()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?
    } else {
        // Bodies carry the colour they are shown in (appearance, material or imported), and the
        // file the design's properties where the format has a place for them.
        let bytes;
        let world = solidcraft_profile::scope("export", "world_state", || s.world_state())?;
        let painted = solidcraft_profile::scope("export", "painted", || s.doc.painted(&world));
        let thumbnail = export_thumbnail(s, format, bodies);
        (bytes, warnings) = solidcraft_profile::scope("export", "write", || {
            solidcraft_io::export_with_parts_noted(&painted, bodies, parts, format, &name, &s.doc.metadata, quality, thumbnail.as_deref())
        })?;
        bytes
    };
    let (bytes, stamped) = if stamp && format == Format::STEP { stamp_step(s, cmd, bytes)? } else { (bytes, None) };
    write_export_reply(path, format, &bytes, warnings, proof_notes, stamped)
}

/// Writes the file and replies; `proof_notes` are the blends an exact export could not prove
/// ([`prove_for_export`]), reported after what the exporter skipped.
fn write_export_reply(
    path: &str,
    format: Format,
    bytes: &[u8],
    mut warnings: Vec<String>,
    proof_notes: Vec<String>,
    stamp: Option<crate::schema::export_stamp::StampReport>,
) -> Result<Value> {
    write_export_file(path, bytes)?;
    let skipped = skipped_from_warnings(&warnings);
    warnings.extend(proof_notes);
    // The file says what in it is not certified (scx's Provenance, its `not certified` lines):
    // the reply says it too.
    let provenance = solidcraft_kernel::take_export_provenance();
    if !provenance.is_empty() {
        warnings.push(format!("the file is marked as holding geometry not certified: {}", provenance.join("; ")));
    }
    let reply = ExportResult {
        path: path.to_string(),
        bytes: bytes.len(),
        format: format!("{format:?}"),
        skipped,
        warnings,
        stamp,
        ..ExportResult::default()
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// The folder `path` is written into, made when it is missing: an export to `out/new/part.step`
/// makes `out/new` instead of failing with "No such file or directory" (#31724). It is
/// authorized as a new destination ([`solidcraft_io::vfs::create_new_dir_all`]), so a folder
/// outside the folders an agent may use is refused, as a file there is.
fn make_export_folder(path: &str) -> Result<()> {
    // A file that is already there, and a destination the scope allows (a link to an allowed file
    // included, which the writer replaces in place), has its folder: that folder is not one
    // the export has to make or authorize.
    if solidcraft_io::vfs::check_new(path).is_ok() && std::fs::symlink_metadata(path).is_ok() {
        return Ok(());
    }
    let Some(folder) = std::path::Path::new(path).parent().filter(|folder| !folder.as_os_str().is_empty()) else {
        return Ok(());
    };
    let at = folder.to_string_lossy();
    // Authorize the folder before asking the filesystem about it: on Windows a UNC path
    // would connect to the host before the VFS refuses it.
    solidcraft_io::vfs::check_new(&at).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(&at, &e)))?;
    if folder.is_dir() {
        return Ok(());
    }
    solidcraft_io::vfs::create_new_dir_all(&at).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(&at, &e)))
}

/// A cancelled mesh worker may have produced only some bodies. Check before replacing the file.
fn write_export_file(path: &str, bytes: &[u8]) -> Result<()> {
    let _span = solidcraft_profile::span("export", "write_file");
    refuse_cancelled_export()?;
    make_export_folder(path)?;
    solidcraft_io::vfs::check(path).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(path, &e)))?;
    solidcraft_io::write_atomic(std::path::Path::new(path), bytes, false).map_err(|e| {
        if e.kind() == std::io::ErrorKind::Interrupted && solidcraft_kernel::watch::cancelled() {
            EngineError::Cancelled("export".into())
        } else if solidcraft_io::safe_write::is_write_denied(&e) {
            EngineError::Other(e.to_string())
        } else {
            EngineError::Other(format!("{path}: {e}"))
        }
    })
}

/// An export cancelled while its files were made writes none of them: the reply says it was
/// cancelled, and nothing is left at the paths it was given.
fn refuse_cancelled_export() -> Result<()> {
    if solidcraft_doc::progress::cancelled() {
        return Err(EngineError::Cancelled("export".into()));
    }
    Ok(())
}

/// The full check of each of `bodies` (every body when empty), in body order: its name with the
/// report, or why the check could not run (`None` from a worker that failed). Save and STEP
/// export carry these as warnings and never refuse; a check on request gives them whole.
///
/// The bodies are checked at once on up to [`FULL_CHECK_THREADS`] threads, each under the
/// caller's rigor, validation and stop token (`kernel::map_on_threads`): a design's slowest body
/// bounds the check, not the sum of them all.
pub(super) fn full_checks(s: &Session, bodies: &[String]) -> Vec<(String, Option<FullCheck>)> {
    let state = s.model.state();
    let checked: Vec<&solidcraft_doc::ModelBody> = state.bodies.iter().filter(|b| bodies.is_empty() || bodies.contains(&b.name)).collect();
    let found = solidcraft_kernel::map_on_threads(&checked, FULL_CHECK_THREADS, |b| solidcraft_kernel::full_check_report(&b.body));
    checked.iter().zip(found).map(|(b, found)| (b.name.clone(), found)).collect()
}

/// One body's full check, or why it could not run.
pub(super) type FullCheck = solidcraft_kernel::Result<solidcraft_kernel::FullCheckReport>;

/// At most this many bodies' full checks run at once ([`full_checks`]).
const FULL_CHECK_THREADS: usize = 8;

/// The warning line for body `name`'s full check (`None` from a worker that failed: the check
/// could not run), naming what it found, or `None` when it found nothing.
fn full_check_line(name: &str, found: Option<&FullCheck>) -> Option<String> {
    match found {
        Some(Ok(report)) if report.findings.is_empty() => None,
        Some(Ok(report)) => Some(format!("{name}: the full check finds:\n{}", report.findings.join("\n"))),
        Some(Err(e)) => Some(format!("{name}: the full check could not run: {e}")),
        None => Some(format!("{name}: the full check could not run: it failed in the kernel")),
    }
}

/// The line saying which questions body `name`'s full check left undecided, or `None` when it
/// decided all of them. Such a body is not known to be wrong, nor to be right.
fn undecided_line(name: &str, found: Option<&FullCheck>) -> Option<String> {
    let undecided = &found?.as_ref().ok()?.undecided;
    (!undecided.is_empty()).then(|| format!("{name}: the full check could not decide:\n{}", undecided.join("\n")))
}

/// For a design with Certify Geometry on: proves the unchecked blend faces of the bodies an exact
/// export writes (`bodies`, or every body) ([`solidcraft_kernel::Body::prove`], which answers at
/// once for a body with none), with one warning for each body with faces the proof could not
/// hold, written as they were built, and one for each body two of whose faces cross
/// ([`solidcraft_kernel::crossing`]). Nothing is refused: the geometry is what was built either
/// way. With the setting off (the default) nothing is proved and the bodies are written as
/// built, as other CAD programs write theirs; a check on request (`diagnostics.validation` with
/// `prove`) still proves them.
fn prove_for_export(s: &Session, bodies: &[String]) -> Result<Vec<String>> {
    let _span = solidcraft_profile::span("export", "prove");
    // The STEP export's report carries the full check's failures, and the file is written.
    // Provenance left by an earlier write on this thread is not this file's.
    let _ = solidcraft_kernel::take_export_provenance();
    let checks = full_checks(s, bodies);
    let mut notes: Vec<String> =
        checks.iter().flat_map(|(name, found)| [full_check_line(name, found.as_ref()), undecided_line(name, found.as_ref())]).flatten().collect();
    let state = s.model.state();
    for b in state.bodies.iter().filter(|b| bodies.is_empty() || bodies.contains(&b.name)) {
        // Off, the faces built with Certify Geometry off are written as built (decision 8); on,
        // the export proves them first, and those it cannot are written as built too. Either way
        // the file marks them (scx's Provenance), and the reply names them.
        let unproved: Vec<usize> = if s.doc.certify_geometry {
            #[cfg(test)]
            EXPORT_PROOFS.with(|n| n.set(n.get() + 1));
            let proof = b.body.prove(None).map_err(|e| EngineError::Other(format!("{}: {e}", b.name)))?;
            proof.faces.iter().filter(|(_, c)| *c == solidcraft_kernel::rigor::Certainty::Unchecked).map(|(f, _)| *f).collect()
        } else {
            b.body.unchecked_faces()
        };
        if !unproved.is_empty() {
            let list = unproved.iter().map(|f| format!("face {}", f + 1)).collect::<Vec<_>>().join(", ");
            notes.push(format!("{}: {list} built with Certify Geometry off, not proved, written as built", b.name));
        }
        // (a check that could not run is a note too: the export refuses nothing but a cancel)
        match solidcraft_kernel::crossing(&b.body) {
            Ok(None) => {}
            Ok(Some(c)) => notes.push(format!("{}: two of its faces cross ({c}); it is written as built", b.name)),
            Err(_) if solidcraft_doc::progress::cancelled() => return Err(EngineError::Cancelled("export".into())),
            Err(e) => notes.push(format!("{}: whether two of its faces cross could not be checked ({e}); it is written as built", b.name)),
        }
    }
    Ok(notes)
}

#[cfg(test)]
thread_local! {
    /// How many bodies an export on this thread asked [`solidcraft_kernel::Body::prove`] about.
    static EXPORT_PROOFS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn skipped_from_warnings(warnings: &[String]) -> Vec<String> {
    warnings.iter().filter_map(|w| w.split_once(": skipped: ").map(|(b, _)| b.to_string())).collect()
}

/// A picture of the part, drawn only for a format that has a place for it.
fn export_thumbnail(s: &Session, format: Format, bodies: &[String]) -> Option<Vec<u8>> {
    format.has_thumbnail().then(|| crate::thumbnail::exported(s, bodies)).flatten()
}

/// `physics` as `file.export` reads it: true writes the joints, grounding and each component's
/// mass as OpenUSD physics. Only OpenUSD takes it; `false` is accepted for any format.
fn physics_flag(p: &Value, cmd: &str, format: Format) -> Result<bool> {
    match p.get("physics") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Ok(false),
        Some(Value::Bool(true)) if format.takes("physics") => Ok(true),
        Some(Value::Bool(true)) => {
            Err(bad(cmd, "`physics` is for OpenUSD: URDF and SDF always write their joints and masses, and the other formats hold none"))
        }
        Some(_) => Err(bad(cmd, "`physics` must be true or false")),
    }
}

/// OpenUSD's simulation choices as `file.export` reads them: `floating_base`, `physics_scene`
/// (default on), `couplings` (default joints), `follower_margin` (degrees for a revolute
/// follower, mm for a slider), `link_names` and `name`. Each is refused for another format, and the physics
/// ones without `physics`.
#[derive(Clone, Default)]
struct UsdChoices {
    simulation: solidcraft_io::Simulation,
    root_name: Option<String>,
    component_names: bool,
}

fn usd_choices(p: &Value, cmd: &str, format: Format, physics: bool) -> Result<UsdChoices> {
    let given = |key: &str| p.get(key).is_some_and(|v| !v.is_null());
    let physics_keys = ["floating_base", "physics_scene", "couplings", "follower_margin", "self_collision"];
    for key in physics_keys.iter().chain(&["link_names"]) {
        if given(key) && !format.takes(key) {
            return Err(bad(cmd, format!("`{key}` is for OpenUSD")));
        }
    }
    if let Some(key) = physics_keys.iter().find(|k| given(k)).filter(|_| !physics) {
        return Err(bad(cmd, format!("`{key}` sets how the physics is written: give `physics: true` too")));
    }
    let flag = |key: &str, default: bool| -> Result<bool> {
        match p.get(key) {
            None | Some(Value::Null) => Ok(default),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
        }
    };
    let mut simulation =
        solidcraft_io::Simulation { floating_base: flag("floating_base", false)?, scene: flag("physics_scene", true)?, ..Default::default() };
    simulation.couplings = match p.get("couplings") {
        None | Some(Value::Null) => solidcraft_io::CouplingForm::Joint,
        Some(Value::String(c)) if c == "mimic" => solidcraft_io::CouplingForm::Mimic,
        Some(Value::String(c)) if c == "joints" => solidcraft_io::CouplingForm::Joint,
        Some(_) => return Err(bad(cmd, "`couplings` must be mimic or joints")),
    };
    let margin = match p.get("follower_margin") {
        None | Some(Value::Null) => 0.0,
        Some(v) => match v.as_f64() {
            Some(m) if m.is_finite() && (0.0..=360.0).contains(&m) => m,
            _ => return Err(bad(cmd, "`follower_margin` must be a number from 0 to 360")),
        },
    };
    simulation.follower_margin = margin;
    simulation.self_collision = match p.get("self_collision") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(bad(cmd, "`self_collision` must be true or false")),
    };
    let component_names = match p.get("link_names") {
        None | Some(Value::Null) => false,
        Some(Value::String(n)) if n == "occurrence" => false,
        Some(Value::String(n)) if n == "component" => true,
        Some(_) => return Err(bad(cmd, "`link_names` must be occurrence or component")),
    };
    let root_name = match p.get("name") {
        _ if !format.takes("name") => None,
        None | Some(Value::Null) => None,
        Some(Value::String(n)) if !n.trim().is_empty() => Some(n.trim().to_string()),
        Some(_) => return Err(bad(cmd, "`name` must be text")),
    };
    Ok(UsdChoices { simulation, root_name, component_names })
}

/// `render_setup` as `file.export` reads it: the saved render setup whose image textures an
/// OpenUSD package holds. Only OpenUSD takes it.
fn render_setup_arg<'a>(p: &'a Value, cmd: &str, format: Format) -> Result<Option<&'a str>> {
    match p.get("render_setup") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) if format.takes("render_setup") && !name.trim().is_empty() => Ok(Some(name.as_str())),
        Some(Value::String(_)) if format.takes("render_setup") => Err(bad(cmd, "`render_setup` must name a render setup")),
        Some(Value::String(_)) => Err(bad(cmd, "`render_setup` is for OpenUSD: other formats written here hold no image textures")),
        Some(_) => Err(bad(cmd, "`render_setup` must be the name of a render setup")),
    }
}

/// `lay_on_print_faces` as the mesh exports read it: true writes each body with a print face laid
/// on it, as a slicer export does. Only STL and 3MF take it; `false` is accepted for any format.
fn lay_on_print_faces(p: &Value, cmd: &str, format: Format) -> Result<bool> {
    match p.get("lay_on_print_faces") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Ok(false),
        Some(Value::Bool(true)) if format.takes("lay_on_print_faces") => Ok(true),
        Some(Value::Bool(true)) => Err(bad(cmd, "`lay_on_print_faces` is for STL and 3MF: other formats are not printed")),
        Some(_) => Err(bad(cmd, "`lay_on_print_faces` must be true or false")),
    }
}

/// Write the bodies as a mesh file (STL or 3MF), each laid on its print face: the file's size, and
/// which bodies were laid and which were written as they lie, with what meshing them reported
/// among the warnings.
fn write_laid(
    s: &Session,
    path: &str,
    format: Format,
    bodies: &[String],
    parts: &[(String, Vec<String>)],
    quality: solidcraft_io::MeshOptions,
) -> Result<(usize, print_face::Laid)> {
    let name = std::path::Path::new(path).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| s.doc.name.clone());
    let mut state = s.doc.painted(&*s.world_state()?);
    let laid = print_face::lay_on_print_faces(s, &mut state, bodies, parts);
    let thumbnail = export_thumbnail(s, format, bodies);
    let mut laid = laid;
    let (bytes, notes) =
        solidcraft_io::export_with_parts_noted(&state, bodies, parts, format, &name, &s.doc.metadata, quality, thumbnail.as_deref())?;
    laid.warnings.extend(notes);
    write_export_file(path, &bytes)?;
    Ok((bytes.len(), laid))
}

/// [`export_to`] for `file.export`, `file.export_stl` and `file.export_3mf` with
/// `lay_on_print_faces`: each body laid on its print face.
fn export_laid(
    s: &Session,
    path: &str,
    format: Format,
    bodies: &[String],
    parts: &[(String, Vec<String>)],
    quality: solidcraft_io::MeshOptions,
) -> Result<Value> {
    let (bytes, laid) = write_laid(s, path, format, bodies, parts, quality)?;
    let skipped = skipped_from_warnings(&laid.warnings);
    let reply = ExportResult {
        path: path.to_string(),
        bytes,
        format: format!("{format:?}"),
        print_faces: laid.bodies,
        skipped,
        warnings: laid.warnings,
        ..ExportResult::default()
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// [`export_to`] for a mesh file a slicer is sent, or `file.save_mesh` with `lay_on_print_faces`
/// (STL or 3MF): each body laid on its print face.
fn export_laid_to(
    s: &Session,
    path: &str,
    format: Format,
    bodies: &[String],
    parts: &[(String, Vec<String>)],
    quality: solidcraft_io::MeshOptions,
) -> Result<Value> {
    let (bytes, laid) = write_laid(s, path, format, bodies, parts, quality)?;
    let reply = SaveMeshResult {
        path: path.to_string(),
        bytes,
        format: format!("{format:?}"),
        print_faces: laid.bodies,
        skipped: skipped_from_warnings(&laid.warnings),
        warnings: laid.warnings,
        delivery: SlicerDelivery::default(),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// The cosmetic threads and tapped holes `which` names, by feature name: every one for `All`.
/// A named feature that is not a thread or a tapped hole is refused, as is a name no feature has;
/// one already modelled is left as it is.
fn cosmetic_threads(s: &Session, which: &crate::schema::file::ModelThreads) -> Result<Vec<(u64, String)>> {
    use solidcraft_doc::FeatureKind;
    let thread = |k: &FeatureKind| match k {
        FeatureKind::Thread { modeled, .. } => Some(*modeled),
        FeatureKind::Hole { thread: Some(_), modeled, .. } => Some(*modeled),
        _ => None,
    };
    // Features the export builds: not suppressed and before the history marker.
    let end = s.doc.marker.unwrap_or(s.doc.features.len());
    let features = || s.doc.features.iter().take(end).filter(|f| !f.suppressed);
    let mut out: Vec<(u64, String)> = Vec::new();
    let mut add = |id: u64, name: &str| {
        if !out.iter().any(|(seen, _)| *seen == id) {
            out.push((id, name.to_string()));
        }
    };
    match which {
        crate::schema::file::ModelThreads::All => {
            for f in features().filter(|f| thread(&f.kind) == Some(false)) {
                add(f.id, &f.name);
            }
        }
        crate::schema::file::ModelThreads::Named(names) => {
            for name in names {
                // Every feature of that name, so same-named threads in two components both count.
                // The name is looked up in the whole timeline: a thread after the history marker
                // or suppressed exists but is not built, so it is left out, not unknown.
                let named: Vec<_> = s.doc.features.iter().enumerate().filter(|(_, f)| f.name == *name).collect();
                if named.is_empty() {
                    return Err(bad("file.export", format!("`model_threads`: no feature is named {name}")));
                }
                for (index, f) in named {
                    let built = index < end && !f.suppressed;
                    match thread(&f.kind) {
                        Some(false) if built => add(f.id, &f.name),
                        Some(_) => {}
                        None => return Err(bad("file.export", format!("`model_threads`: {name} is not a thread or a tapped hole"))),
                    }
                }
            }
        }
    }
    Ok(out)
}

/// `file.export` with the threads `which` names modelled in the file only (#24613): a scratch
/// copy of the session takes each of them as modelled and writes the file, and the design itself
/// is not touched. A thread the copy cannot model, or whose modelling makes a later feature fail,
/// stays cosmetic in the file, and a warning says which and why.
fn export_with_threads_modelled(s: &mut Session, p: &Value, which: &crate::schema::file::ModelThreads) -> Result<Value> {
    let cmd = "file.export";
    let threads = cosmetic_threads(s, which)?;
    // A STEP stamp names the design as saved, not the copy with its threads modelled: the copy
    // has no path and modelling edits it, so its content hash would make `file.verify_export`
    // report an unchanged design as changed. The stamp is made here and the copy's export carries
    // it (`Session::stamp_as`): the STEP bytes are stamped in memory and the destination written
    // once, never read back and never left unstamped, and no other file is touched.
    let format = Format::from_name(str_(p, "format").unwrap_or(path_arg(p, cmd)?)).ok();
    let stamped = match format {
        Some(format) => {
            let writer = crate::schema::file::export_writer(p.get("writer"), format).map_err(|e| bad(cmd, e))?;
            crate::schema::file::step_stamp(p.get("stamp"), format, writer).map_err(|e| bad(cmd, e))?.unwrap_or(false)
        }
        None => false,
    };
    let stamp = if stamped {
        Some(super::export_stamp::design_stamp(s).map_err(|why| bad(cmd, format!("the provenance stamp could not be made: {why}")))?)
    } else {
        None
    };
    let mut copy = s.scratch();
    let mut warnings = Vec::new();
    let mut modelled = 0usize;
    for (id, name) in &threads {
        match copy.execute("timeline.edit", &json!({"feature": id, "set": {"modeled": true}})) {
            Err(e) => warnings.push(Value::String(format!("{name} stays a cosmetic thread in the file: modelling it failed ({e})"))),
            Ok(reply) => {
                let broken: Vec<String> = reply
                    .get("failing")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter().filter_map(|f| f.get("feature").map(|n| n.as_str().map_or_else(|| n.to_string(), str::to_string))).collect()
                    })
                    .unwrap_or_default();
                if broken.is_empty() {
                    // The edit can build and still warn: a tapped hole moved off the material has no
                    // wall to thread, and a wall that cannot take the thread leaves the hole
                    // unthreaded, but a hole that removes no material over an existing bore can
                    // still thread it. A warned attempt is put back as a cosmetic thread, so the
                    // file never holds a thread the reply does not count, and the warning says why
                    // (#30145 review).
                    match copy.model.result(*id).and_then(|r| r.warning.clone()) {
                        Some(why) => {
                            if let Err(e) = copy.execute("timeline.edit", &json!({"feature": id, "set": {"modeled": false}})) {
                                return Err(bad(
                                    cmd,
                                    format!(
                                        "{name} could not be put back as a cosmetic thread after modelling it warned ({why}): {e}; no file was written"
                                    ),
                                ));
                            }
                            warnings.push(Value::String(format!("{name} stays a cosmetic thread in the file: {why}")));
                        }
                        None => modelled += 1,
                    }
                } else {
                    // Put the thread back, so the file holds the features as the design builds them.
                    // If it cannot be put back, the copy no longer holds what the design builds: stop
                    // before anything is written, rather than write a file the warning would misdescribe.
                    if let Err(e) = copy.execute("timeline.edit", &json!({"feature": id, "set": {"modeled": false}})) {
                        return Err(bad(
                            cmd,
                            format!(
                                "{name} could not be put back as a cosmetic thread after modelling it made {} fail ({e}); no file was written",
                                broken.join(", ")
                            ),
                        ));
                    }
                    warnings.push(Value::String(format!("{name} stays a cosmetic thread in the file: modelling it made {} fail", broken.join(", "))));
                }
            }
        }
    }
    let mut rest = p.clone();
    if let Some(m) = rest.as_object_mut() {
        m.remove("model_threads");
    }
    // The copy stamps its STEP bytes in memory with the design's stamp and writes the destination
    // once, as a plain stamped export does: no other file is made, read back or removed.
    copy.stamp_as = stamp;
    // The file shows the poses a previewed motion shows, as a plain export does (`scratch` drops them).
    copy.pending_poses = s.pending_poses.clone();
    // So does the frame a previewed study shows for ordinary joints (`drag_preview`, which `scratch`
    // drops too): its moves go over the copy's own, as `world_state` lays them. The frame itself is
    // not copied: it stands only for the design it was worked out for, and modelling changed the copy.
    copy.pending_moves.extend(s.drag_moves().iter().map(|(o, m)| (*o, *m)));
    let mut out = export(&mut copy, &rest)?;
    if let Some(m) = out.as_object_mut() {
        m.insert("modelled_threads".into(), json!(modelled));
        if !warnings.is_empty() {
            match m.get_mut("warnings").and_then(Value::as_array_mut) {
                Some(list) => list.extend(warnings),
                None => {
                    m.insert("warnings".into(), Value::Array(warnings));
                }
            }
        }
    }
    Ok(out)
}

/// The `bodies` an export or a send names (none: every body, or the selection where the command
/// says so). Each must be a body as the design places it, the names `inspect.measure` lists: one
/// that is none is refused, naming it, rather than left out of the file without a word.
fn named_bodies(s: &Session, cmd: &str, p: &Value) -> Result<Vec<String>> {
    let bodies = string_list(cmd, p, "bodies")?;
    if !bodies.is_empty() {
        let world = s.world_state()?;
        let known: std::collections::HashSet<&str> = world.bodies.iter().map(|b| b.name.as_str()).collect();
        if let Some(name) = bodies.iter().find(|name| !known.contains(name.as_str())) {
            return Err(bad(cmd, super::no_body(name, world.bodies.iter().map(|b| b.name.as_str()))));
        }
    }
    Ok(bodies)
}

/// Runs a mesh export at the rigor of `s`'s design ("Certify geometry", as the application
/// follows it): its meshes proved when it is on, sampled as the design was built when it is off
/// (behaviour decision 42). Proved meshes are made only for a certified export.
fn at_export_rigor<R>(s: &mut Session, f: impl FnOnce(&mut Session) -> R) -> R {
    let rigor = solidcraft_kernel::rigor::for_design(s.doc.certify_geometry);
    solidcraft_kernel::with_rigor(rigor, || f(s))
}

/// The bodies an export writes, by name: `bodies` as given, or with `visible_only: true` the bodies
/// the view shows (#26619). An empty list means every body, as with neither key. `visible_only`
/// also gives an empty list when no body is hidden, so a design with components still exports as
/// a STEP assembly then. `visible_only` with `bodies` is refused, and so is a design with no
/// visible body.
fn export_bodies(s: &Session, cmd: &str, p: &Value) -> Result<Vec<String>> {
    shown_bodies(s, cmd, p)?.ok_or_else(|| no_visible_body(cmd))
}

fn no_visible_body(cmd: &str) -> EngineError {
    bad(cmd, "no body is visible: show a body, or leave out `visible_only` to export every body")
}

/// [`export_bodies`], `None` where `visible_only` finds no visible body: an export that writes
/// curves too has something to write then.
fn shown_bodies(s: &Session, cmd: &str, p: &Value) -> Result<Option<Vec<String>>> {
    let bodies = named_bodies(s, cmd, p)?;
    if !visible_only(p, cmd)? {
        return Ok(Some(bodies));
    }
    if !bodies.is_empty() {
        return Err(bad(cmd, crate::schema::file::VISIBLE_ONLY_WITH_BODIES));
    }
    let world = s.world_state()?;
    let visible: Vec<String> = world.bodies.iter().filter(|b| s.body_visible(&b.name)).map(|b| b.name.clone()).collect();
    if visible.is_empty() {
        return Ok(None);
    }
    Ok(Some(if visible.len() == world.bodies.len() { Vec::new() } else { visible }))
}

/// `visible_only` as the export commands read it: left out or `null` is false.
fn visible_only(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("visible_only") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, "`visible_only` must be true or false")),
    }
}

/// `file.export`; also what a save's `also_export` writes beside the design ([`super::also_export`]).
pub(super) fn export(s: &mut Session, p: &Value) -> Result<Value> {
    at_export_rigor(s, |s| export_built(s, p))
}

fn export_built(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export";
    let path = path_arg(p, cmd)?;
    // Threads modelled for the file only (#24613): the export runs on a scratch copy whose chosen
    // cosmetic threads are modelled, so the design keeps them cosmetic. Without the key nothing
    // here runs.
    // An installed exporter's id may end like a native format (`smp.json`): it is resolved first,
    // and only a native design JSON is refused.
    let plugin_named = str_(p, "format").filter(|f| f.contains('.')).is_some_and(|f| crate::plugin::exporters(s).into_iter().any(|e| e.id == f));
    let format_named = if plugin_named { None } else { Format::from_name(str_(p, "format").unwrap_or(path)).ok() };
    if let Some(which) = crate::schema::file::model_threads(p.get("model_threads"), format_named).map_err(|e| bad(cmd, e))? {
        return export_with_threads_modelled(s, p, &which);
    }
    // An installed exporter id takes precedence over native file-name formats such as `part.step`.
    // Without a named format, only extensions SolidCraft does not write go to a plugin.
    let named = str_(p, "format");
    let exporter = match named {
        Some(format) if format.contains('.') => crate::plugin::exporters(s).into_iter().find(|e| e.id == format),
        None if Format::from_name(path).is_err() => crate::plugin::exporter_for(s, path, None)?,
        _ => None,
    };
    if let Some(exporter) = exporter {
        return export_with_plugin(s, cmd, path, &exporter, p);
    }
    if p.get("options").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`options` applies to formats an exporter plugin writes"));
    }
    let format = match Format::from_name(named.unwrap_or(path)) {
        // A trailing separator names a folder: `Path::extension` skips it and reads `my.dir/` as `dir`.
        Err(_) if named.is_none() && (path.ends_with(['/', '\\']) || std::path::Path::new(path).extension().is_none_or(|e| e.is_empty())) => {
            return Err(bad(cmd, no_extension(path)));
        }
        format => format?,
    };
    if format == Format::STEP {
        refuse_step_xml_path(path, cmd)?;
    }
    // The path's extension picks the OpenUSD encoding; a `format` naming another one is refused
    // rather than ignored.
    if format == Format::USD
        && let Some(f) = str_(p, "format")
        && !f.eq_ignore_ascii_case("usd")
        && solidcraft_io::is_usd_path(path)
        && usd_encoding(f) != usd_encoding(path)
    {
        return Err(bad("file.export", format!("`format: {f}` disagrees with the path's extension, which picks the OpenUSD encoding")));
    }
    // Checked first so URDF and SDF refuse `solids: face` too, rather than ignoring it.
    let face_solids = stl_solids(p, cmd, format)?;
    // Checked here too, so URDF, SDF and the other formats refuse a compact mesh they would not
    // write, rather than ignoring it (#24520).
    if !format.takes("flat_faces") {
        refuse_compact(p, cmd)?;
    }
    // A format asked for by name is written whatever the path's extension, as it always was
    // (`format: stl` writes STL to `part.usda`), but for one cadmpeg writes: a Rhino or OpenUSD
    // file asked for under another format's extension is refused, rather than written under
    // the wrong one (OpenUSD's own target check refused that before; Rhino and FreeCAD are new).
    if let Some(f) = str_(p, "format")
        && let Ok(by_path) = Format::from_name(path)
        && by_path != format
        && format.only_by_cadmpeg()
        && std::path::Path::new(path).extension().is_some()
    {
        return Err(bad("file.export", format!("`format: {f}` disagrees with the path's extension, which names {by_path:?}")));
    }
    // Read before URDF, SDF and laid-out prints go their own way, so none takes them silently.
    let physics = physics_flag(p, cmd, format)?;
    let setup = render_setup_arg(p, cmd, format)?;
    // OpenUSD's purpose sets the defaults of its exact shapes and pictures, which each given option
    // overrides, and which axis is up.
    let purpose = crate::schema::file::usd_purpose(p.get("purpose"), format).map_err(|e| bad(cmd, e))?.unwrap_or_default();
    let usd_flag = |key: &str| -> Result<Option<bool>> {
        match p.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(b)) if format.takes(key) => Ok(Some(*b)),
            Some(Value::Bool(_)) if key == "exact_brep" => Err(bad(cmd, "`exact_brep` is for OpenUSD: other formats written here choose their own")),
            Some(Value::Bool(_)) => Ok(None),
            Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
        }
    };
    let exact_brep = usd_flag("exact_brep")?;
    let usd = usd_choices(p, cmd, format, physics)?;
    // STEP and IGES: SolidCraft's own writer unless `writer: cadmpeg` asks for cadmpeg's.
    let writer = crate::schema::file::export_writer(p.get("writer"), format).map_err(|e| bad(cmd, e))?;
    let stamp = crate::schema::file::step_stamp(p.get("stamp"), format, writer).map_err(|e| bad(cmd, e))?.unwrap_or(false);
    let sketch_curves = crate::schema::file::sketch_curves(p.get("sketch_curves"), format, writer).map_err(|e| bad(cmd, e))?;
    let instance_suffix = step_instance_suffix(p, cmd, format)?;
    // Refused before URDF, MJCF and SDF go their own way, so none writes its file unlaid.
    let lay = lay_on_print_faces(p, cmd, format)?;
    // Refused before URDF, MJCF and SDF go their own way, as `bodies` is for URDF and MJCF.
    if visible_only(p, cmd)? && crate::schema::file::refuses_visible_only(format) {
        return Err(bad(cmd, crate::schema::file::VISIBLE_ONLY_NOT_AVAILABLE));
    }
    // Read before cadmpeg's writer, URDF, MJCF and SDF go their own way, so none drops it silently.
    let bodies_chosen = !string_list(cmd, p, "bodies")?.is_empty() || visible_only(p, cmd)?;
    let alone = crate::schema::file::curves_alone(p.get("sketch_curves_only"), sketch_curves.is_some(), bodies_chosen).map_err(|e| bad(cmd, e))?;
    if writer == Some(crate::schema::file::ExportWriter::Cadmpeg) {
        mesh_parts(s, p, cmd, format)?;
        return export_cadmpeg(
            s,
            cmd,
            path,
            &export_bodies(s, cmd, p)?,
            mesh_quality(p, cmd)?,
            format,
            CadmpegChoices { omit_instance_suffix: !instance_suffix, ..CadmpegChoices::default() },
        );
    }
    if format == Format::URDF {
        if !string_list(cmd, p, "bodies")?.is_empty() {
            return Err(bad(cmd, "urdf exports the whole assembly; omit bodies"));
        }
        return export_urdf(s, cmd, path, p);
    }
    if format == Format::MJCF {
        if !string_list(cmd, p, "bodies")?.is_empty() {
            return Err(bad(cmd, "mjcf exports the whole assembly; omit bodies"));
        }
        return export_mjcf(s, cmd, path, p);
    }
    if format == Format::SDF {
        return export_sdf(s, cmd, path, p);
    }
    let quality = mesh_quality(p, cmd)?;
    let parts = mesh_parts(s, p, cmd, format)?;
    let shown = if alone { None } else { shown_bodies(s, cmd, p)? };
    let only_curves = shown.is_none();
    if only_curves && sketch_curves.is_none() {
        return Err(no_visible_body(cmd));
    }
    let bodies = shown.unwrap_or_default();
    if face_solids {
        return export_face_solids(s, path, &bodies, quality, lay);
    }
    if lay {
        return export_laid(s, path, format, &bodies, &parts, quality);
    }
    // Pictures are written only when asked (or for distribution), as URDF's are.
    let distribution = purpose == crate::schema::file::UsdPurpose::Distribution;
    let images = format.takes("images") && usd_flag("images")?.unwrap_or(distribution);
    let meshes_only = format.takes("exact_brep") && !exact_brep.unwrap_or(!distribution);
    if format.only_by_cadmpeg() {
        return export_cadmpeg(
            s,
            cmd,
            path,
            &bodies,
            quality,
            format,
            CadmpegChoices { physics, setup, images, meshes_only, usd, viewer: distribution, omit_instance_suffix: !instance_suffix },
        );
    }
    let curves = curves_asked(p, cmd, sketch_curves, &bodies)?;
    let written = Written { bodies: &bodies, only_curves, curves };
    export_to_stamped(s, cmd, path, format, &written, &parts, quality, hierarchy(p, cmd, format)?, stamp, instance_suffix)
}

/// The sketches whose curves an export writes: `asked`, and beside the bodies given by name
/// (`bodies`) the ones placed with them. The bodies `visible_only` picks are none given by name:
/// a sketch the view shows is written then wherever it is.
fn curves_asked(p: &Value, cmd: &str, asked: Option<crate::schema::file::SketchCurves>, bodies: &[String]) -> Result<Option<export_curves::Request>> {
    let beside = if visible_only(p, cmd)? { &[] } else { bodies };
    Ok(asked.map(|asked| export_curves::Request::new(asked, beside)))
}

/// What `file.export` says of a path with no file extension (a folder, `part`, `part.`): the
/// format is not known. Before, it said `unsupported format` and named the whole path, or the
/// end of a folder's name (`my.dir/part` gave `dir/part`), as the format.
fn no_extension(path: &str) -> String {
    format!(
        "`{path}` has no file extension, so the format is not known: give a file name ending .stl, .obj, .step, .igs, .3mf, .glb, .usd or .3dm, or name the format with `format`"
    )
}

/// `hierarchy` (GLB only, not read for the other formats): true, the default, writes each
/// occurrence as a named node holding its part's bodies; false writes every body under the root
/// in world coordinates, as SolidCraft 0.40 did.
fn hierarchy(p: &Value, cmd: &str, format: Format) -> Result<bool> {
    match p.get("hierarchy") {
        _ if !format.takes("hierarchy") => Ok(true),
        None | Some(Value::Null) => Ok(true),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, "`hierarchy` must be true or false")),
    }
}

/// `instance_suffix` (STEP only, not read for the other formats): true, the default, keeps the
/// `:1`, `:2`, ... index suffix on exported assembly occurrence names; false omits the trailing
/// `:n` suffix so downstream tools see clean base names (#31153).
fn step_instance_suffix(p: &Value, cmd: &str, format: Format) -> Result<bool> {
    match p.get("instance_suffix") {
        _ if !format.takes("instance_suffix") => Ok(true),
        None | Some(Value::Null) => Ok(true),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, "`instance_suffix` must be true or false")),
    }
}

/// `file.export` through an exporter plugin: the whole design, with the slot's options.
fn export_with_plugin(s: &mut Session, cmd: &str, path: &str, exporter: &crate::plugin::FormatSlot, p: &Value) -> Result<Value> {
    for key in [
        "bodies",
        "visible_only",
        "quality",
        "chord",
        "flat_faces",
        "curved_faces",
        "objects",
        "lay_on_print_faces",
        "mesh_prefix",
        "effort",
        "velocity",
        "sketch_curves",
        "sketch_curves_only",
    ] {
        if p.get(key).is_some_and(|v| !v.is_null()) {
            return Err(bad(cmd, format!("`{key}` is for SolidCraft's own formats; an exporter plugin writes the whole design with its `options`")));
        }
    }
    let options = p.get("options").filter(|o| !o.is_null()).cloned().unwrap_or_else(|| json!({}));
    let overwrite = match p.get("overwrite") {
        None | Some(Value::Null) => false,
        Some(value) => value.as_bool().ok_or_else(|| bad(cmd, "`overwrite` must be true or false"))?,
    };
    let exported = crate::plugin::export_file(s, exporter, path, &options, overwrite)?;
    serde_json::to_value(exported).map_err(|e| EngineError::Other(e.to_string()))
}

fn export_step(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export_step";
    let asked = crate::schema::file::step_edition(p.get("ap242_edition")).map_err(|e| bad(cmd, e))?;
    let mut reply = export_step_edition(s, cmd, p, asked.unwrap_or_default())?;
    if let Some(edition) = asked {
        reply["ap242_edition"] = json!(edition.number());
    }
    Ok(reply)
}

/// [`export_step`], the file declaring `edition`.
fn export_step_edition(s: &mut Session, cmd: &str, p: &Value, edition: solidcraft_kernel::Ap242Edition) -> Result<Value> {
    let path = path_arg(p, cmd)?;
    refuse_step_xml_path(path, cmd)?;
    let sketch_curves = crate::schema::file::sketch_curves(p.get("sketch_curves"), Format::STEP, None).map_err(|e| bad(cmd, e))?;
    let shown = shown_bodies(s, cmd, p)?;
    // With no body shown, the curves asked for are the file, unless something else asked for needs
    // bodies.
    let only_curves = shown.is_none();
    let for_bodies = ["structure", "pmi", "face_names", "persistent_face_names", "named_selections"];
    if only_curves
        && (sketch_curves.is_none() || for_bodies.iter().any(|key| p.get(*key).is_some_and(|v| !matches!(v, Value::Null | Value::Bool(false)))))
    {
        return Err(no_visible_body(cmd));
    }
    let bodies = shown.unwrap_or_default();
    let curves = curves_asked(p, cmd, sketch_curves, &bodies)?;
    let written = Written { bodies: &bodies, only_curves, curves };
    let stamp = crate::schema::file::step_stamp(p.get("stamp"), Format::STEP, None).map_err(|e| bad(cmd, e))?.unwrap_or(false);
    let pmi = match p.get("pmi") {
        None | Some(Value::Null) => false,
        Some(value) => value.as_bool().ok_or_else(|| bad(cmd, "`pmi` must be true or false"))?,
    };
    let mut names: solidcraft_io::StepFaceNames = match p.get("face_names").filter(|value| !value.is_null()) {
        Some(value) => serde_json::from_value(value.clone()).map_err(|e| bad(cmd, format!("face_names: {e}")))?,
        None => solidcraft_io::StepFaceNames::new(),
    };
    let persistent = match p.get("persistent_face_names") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`persistent_face_names` must be true or false")),
    };
    let selections = match p.get("named_selections") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`named_selections` must be true or false")),
    };
    let products = match p.get("structure") {
        None | Some(Value::Null) => false,
        Some(Value::String(v)) if v == "products" => true,
        Some(Value::String(v)) if v == "component" => {
            // The component's whole tree is written, so a hidden body would be written too: the
            // file cannot leave it out and keep the tree (#26619).
            if !bodies.is_empty() && visible_only(p, cmd)? {
                return Err(bad(
                    cmd,
                    "`structure: component` writes every body of the component, and a body is hidden: show it, or leave out `visible_only` or `structure`",
                ));
            }
            if !bodies.is_empty() || pmi || persistent || selections || !names.is_empty() {
                return Err(bad(
                    cmd,
                    "`structure: component` cannot be combined with `bodies`, `pmi`, `face_names`, `persistent_face_names` or `named_selections`",
                ));
            }
            let instance_suffix = step_instance_suffix(p, cmd, Format::STEP)?;
            let options = StepAssemblyOptions { instance_suffix, edition };
            return export_step_assembly(s, cmd, path, stamp, StepAssemblyRoot::Component, options, written.curves.as_ref());
        }
        Some(v) => return Err(bad(cmd, format!("`structure` must be products or component, not {v}"))),
    };
    if products && (pmi || persistent || selections || !names.is_empty()) {
        return Err(bad(cmd, "`structure: products` cannot be combined with `pmi`, `face_names`, `persistent_face_names` or `named_selections`"));
    }
    if selections {
        super::named_selection::step_face_names(s, &bodies, &mut names)?;
    }
    let instance_suffix = step_instance_suffix(p, cmd, Format::STEP)?;
    if products && !instance_suffix {
        return Err(bad(cmd, "`structure: products` cannot be combined with `instance_suffix: false`"));
    }
    if pmi {
        // `visible_only` says which bodies too, also when that is every one of them.
        if !selections && bodies.is_empty() && !s.doc.occurrences.is_empty() && !visible_only(p, cmd)? {
            return Err(bad(cmd, "supply bodies to export PMI in a flat STEP file for an assembly"));
        }
        let name = std::path::Path::new(path).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| s.doc.name.clone());
        let proof_notes = prove_for_export(s, &bodies)?;
        let WrittenState { state, sets, warnings: said } = written.world(s, cmd)?;
        // The planes as the model is now (RFC 0025: worked out when read), so each dimension
        // writes what it measures on the geometry exported; one whose geometry is gone is listed.
        let mut now = s.doc.annotations.clone();
        let mut gone = Vec::new();
        for plane in &mut now.planes {
            let fresh = super::annotation::plane_now(s, plane);
            gone.extend(fresh.lost.iter().map(|id| format!("dimension {id} on {}: the model geometry it measures is gone", plane.name)));
            plane.sketch = fresh.sketch;
            plane.sketch.constraints.retain(|c| !fresh.lost.contains(&c.id));
        }
        let sketches = s.doc.sketch_pmi(&s.model);
        let (bytes, mut warnings, mut report) = solidcraft_io::export_step_with_pmi(
            &state,
            &bodies,
            &sets,
            Some(&names),
            persistent,
            &name,
            &s.doc.metadata,
            edition,
            &now,
            &sketches,
            &s.doc.units,
        )?;
        warnings.extend(said);
        report.not_written.extend(gone);
        // Notes are personal documentation (#1631), not PMI, so none is written; the reply says
        // how many were left out, so an instruction kept as a note is never dropped unseen (#34415).
        match s.doc.notes.len() {
            0 => {}
            1 => report.not_written.push("1 note: notes are not written to STEP".to_owned()),
            n => report.not_written.push(format!("{n} notes: notes are not written to STEP")),
        }
        let (bytes, stamped) = if stamp { stamp_step(s, cmd, bytes)? } else { (bytes, None) };
        let mut reply = write_export_reply(path, Format::STEP, &bytes, warnings, proof_notes, stamped)?;
        reply["pmi"] = serde_json::to_value(crate::schema::file::PmiWritten {
            datums: report.datums,
            tolerances: report.tolerances,
            dimensions: report.dimensions,
            not_written: report.not_written,
        })
        .map_err(|e| EngineError::Other(e.to_string()))?;
        return Ok(reply);
    }
    // Nothing here needs a flat file: a design with components exports as a STEP assembly.
    if !products && names.is_empty() && !persistent && !only_curves && !s.doc.occurrences.is_empty() {
        let options = StepAssemblyOptions { instance_suffix, edition };
        if !bodies.is_empty() {
            return export_chosen_step(s, cmd, path, stamp, &bodies, options, written.curves.as_ref());
        }
        return export_step_assembly(s, cmd, path, stamp, StepAssemblyRoot::Design, options, written.curves.as_ref());
    }
    // Named faces are written in a flat file. A design with components otherwise exports as an
    // assembly, so with several bodies the caller says which placed bodies the flat file holds;
    // a design of one body, built or imported, is the same file either way.
    let WrittenState { state, sets, warnings: said } = written.world(s, cmd)?;
    // Opting into saved face names explicitly requests a flat file of all placed bodies.
    if !products && !selections && bodies.is_empty() && !s.doc.occurrences.is_empty() && state.bodies.len() > 1 {
        const LISTED: usize = 8;
        let mut listed = state.bodies.iter().take(LISTED).map(|b| format!("`{}`", b.name)).collect::<Vec<_>>().join(", ");
        if state.bodies.len() > LISTED {
            listed.push_str(&format!(" and {} more", state.bodies.len() - LISTED));
        }
        return Err(bad(
            cmd,
            format!(
                "this design's components export as a STEP assembly, which keeps no face names: list the placed bodies to write as one flat file with named faces in `bodies` (it has {listed})"
            ),
        ));
    }
    let name = std::path::Path::new(path).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| s.doc.name.clone());
    let proof_notes = if only_curves { Vec::new() } else { prove_for_export(s, &bodies)? };
    let (bytes, mut warnings) = if products {
        solidcraft_io::export_step_products_with_curves(&state, &bodies, &sets, &name, &s.doc.metadata, edition)?
    } else {
        solidcraft_io::export_named_step_with_curves(&state, &bodies, &sets, &names, persistent, &name, &s.doc.metadata, edition)?
    };
    warnings.extend(said);
    let (bytes, stamped) = if stamp { stamp_step(s, cmd, bytes)? } else { (bytes, None) };
    write_export_reply(path, Format::STEP, &bytes, warnings, proof_notes, stamped)
}

fn export_stl(s: &mut Session, p: &Value) -> Result<Value> {
    at_export_rigor(s, |s| export_stl_built(s, p))
}

fn export_stl_built(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export_stl";
    let path = path_arg(p, cmd)?;
    let (bodies, quality) = (export_bodies(s, cmd, p)?, mesh_quality(p, cmd)?);
    let format = match p.get("ascii") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Format::STL_BINARY,
        Some(Value::Bool(true)) => Format::STL_ASCII,
        Some(_) => return Err(bad(cmd, "`ascii` must be true or false")),
    };
    let lay = lay_on_print_faces(p, cmd, format)?;
    if stl_solids(p, cmd, format)? {
        return export_face_solids(s, path, &bodies, quality, lay);
    }
    if lay {
        return export_laid(s, path, format, &bodies, &[], quality);
    }
    export_to(s, cmd, path, format, &bodies, &[], quality, true)
}

/// `solids` as the STL exports read it: `body` (the default) writes one solid for the file, `face`
/// one named solid for each B-rep face ([`export_face_solids`]). `face` is for ASCII STL: binary
/// STL has no names, so it is refused there and for every other format.
fn stl_solids(p: &Value, cmd: &str, format: Format) -> Result<bool> {
    match p.get("solids") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::String(v)) if v == "body" => Ok(false),
        Some(Value::String(v)) if v == "face" && format.takes("solids") => Ok(true),
        Some(Value::String(v)) if v == "face" => {
            Err(bad(cmd, "`solids: face` needs ASCII STL (format stla, or ascii: true): binary STL and other formats have no named solids"))
        }
        Some(v) => Err(bad(cmd, format!("`solids` must be body or face, not {v}"))),
    }
}

/// The ASCII STL export with `solids: face` (docs/formats/stl-face-solids.md): one named solid for
/// each B-rep face, from the same mesh as the plain STL export. With `lay` each body with a print
/// face is laid on it, as [`write_laid`] does.
fn export_face_solids(s: &Session, path: &str, bodies: &[String], quality: solidcraft_io::MeshOptions, lay: bool) -> Result<Value> {
    make_export_folder(path)?;
    solidcraft_io::vfs::check(path).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(path, &e)))?;
    let mut state = s.doc.painted(&*s.world_state()?);
    let laid = if lay { print_face::lay_on_print_faces(s, &mut state, bodies, &[]) } else { print_face::Laid::default() };
    let (bytes, notes) = solidcraft_io::export_stl_face_solids(&state, bodies, quality)?;
    solidcraft_io::vfs::write(path, &bytes).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(path, &e)))?;
    let mut warnings = laid.warnings;
    warnings.extend(notes);
    let skipped = skipped_from_warnings(&warnings);
    let reply = ExportResult {
        path: path.to_string(),
        bytes: bytes.len(),
        format: format!("{:?}", Format::STL_ASCII),
        print_faces: laid.bodies,
        skipped,
        warnings,
        ..ExportResult::default()
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn export_3mf(s: &mut Session, p: &Value) -> Result<Value> {
    at_export_rigor(s, |s| export_3mf_built(s, p))
}

fn export_3mf_built(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export_3mf";
    let path = path_arg(p, cmd)?;
    let parts = mesh_parts(s, p, cmd, Format::THREE_MF)?;
    let (bodies, quality) = (export_bodies(s, cmd, p)?, mesh_quality(p, cmd)?);
    if lay_on_print_faces(p, cmd, Format::THREE_MF)? {
        return export_laid(s, path, Format::THREE_MF, &bodies, &parts, quality);
    }
    export_to(s, cmd, path, Format::THREE_MF, &bodies, &parts, quality, true)
}

fn export_obj_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    at_export_rigor(s, |s| export_obj_cmd_built(s, p))
}

fn export_obj_cmd_built(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export_obj";
    let path = path_arg(p, cmd)?;
    export_to(s, cmd, path, Format::OBJ, &export_bodies(s, cmd, p)?, &[], mesh_quality(p, cmd)?, true)
}

fn export_urdf_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    at_export_rigor(s, |s| export_urdf_cmd_built(s, p))
}

fn export_urdf_cmd_built(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export_urdf";
    export_urdf(s, cmd, path_arg(p, cmd)?, p)
}

fn export_mjcf_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    at_export_rigor(s, |s| export_mjcf_cmd_built(s, p))
}

fn export_mjcf_cmd_built(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export_mjcf";
    export_mjcf(s, cmd, path_arg(p, cmd)?, p)
}

fn export_urdf_options_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    at_export_rigor(s, |s| export_urdf_options_cmd_built(s, p))
}

fn export_urdf_options_cmd_built(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export_urdf_options";
    export_urdf(s, cmd, path_arg(p, cmd)?, p)
}

fn export_sdf_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    at_export_rigor(s, |s| export_sdf_cmd_built(s, p))
}

fn export_sdf_cmd_built(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export_sdf";
    export_sdf(s, cmd, path_arg(p, cmd)?, p)
}

/// The OBJ export: the mesh file and the material library beside it, with the colours of the
/// bodies. Every path is checked before anything is written; the library goes first and the
/// mesh file last, so a mesh file never names a library that is not there.
fn export_obj(s: &Session, path: &str, bodies: &[String], quality: solidcraft_io::MeshOptions) -> Result<Value> {
    // Only an `.obj` extension is replaced: the `.2` of `rev 1.2` is part of the name.
    let mesh = std::path::Path::new(path);
    let mtl_path = if mesh.extension().is_some_and(|e| e.eq_ignore_ascii_case("obj")) {
        mesh.with_extension("mtl")
    } else {
        std::path::PathBuf::from(format!("{path}.mtl"))
    };
    let mtl_name = mtl_path.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| String::from("model.mtl"));
    let files = solidcraft_io::export_obj(&s.doc.painted(&*s.world_state()?), bodies, &mtl_name, quality)?;
    let mut targets: Vec<(String, &[u8])> = Vec::new();
    if !files.mtl.is_empty() {
        targets.push((mtl_path.to_string_lossy().to_string(), files.mtl.as_bytes()));
    }
    targets.push((path.to_string(), files.obj.as_bytes()));
    for (t, _) in &targets {
        make_export_folder(t)?;
        solidcraft_io::vfs::check(t).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(t, &e)))?;
    }
    let mut written: Vec<String> = Vec::new();
    for (t, bytes) in &targets {
        if let Err(e) = solidcraft_io::vfs::write(t, bytes) {
            let before = if written.is_empty() { "none".to_string() } else { written.join(", ") };
            return Err(EngineError::Other(format!("{t}: {e} (written before it: {before})")));
        }
        written.push(t.clone());
    }
    let mut reply = json!({"path": path, "bytes": files.obj.len(), "format": format!("{:?}", Format::OBJ), "files": written});
    // What meshing the bodies reported: each face the mesh path left short of the smallest angle
    // or the chord tolerance.
    if !files.warnings.is_empty() {
        let skipped = skipped_from_warnings(&files.warnings);
        if !skipped.is_empty() {
            reply["skipped"] = json!(skipped);
        }
        reply["warnings"] = json!(files.warnings);
    }
    Ok(reply)
}

/// The GLB export (#1553): the bodies as placed, with the looks the design shows them in.
/// Written atomically, so a refusal or a failed write leaves a file already there as it was. Glass
/// a render setup gives a body is written as glTF transmission (#5296). A body a render setup
/// gives an image texture is refused: the file has no place for it, and writing the body without
/// it would show it wrongly.
fn export_glb(s: &Session, cmd: &str, path: &str, bodies: &[String], quality: solidcraft_io::MeshOptions, hierarchy: bool) -> Result<Value> {
    // As a destination whose folder may be missing: `write_export_file` makes it.
    solidcraft_io::vfs::check_new(path).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(path, &e)))?;
    let name = std::path::Path::new(path).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| s.doc.name.clone());
    let world = s.world_state()?;
    let textured = super::render::textured_bodies(s, cmd)?;
    for b in world.bodies.iter().filter(|b| bodies.is_empty() || bodies.contains(&b.name)) {
        if let Some(setup) = textured.get(&b.name) {
            return Err(bad(
                cmd,
                format!(
                    "{}: render setup `{setup}` gives it an image texture, which GLB export does not write yet; remove it from the setup, or leave the body out with `bodies`",
                    b.name
                ),
            ));
        }
    }
    let glass = super::render::glass_bodies(s, cmd, bodies)?;
    // The occurrences as the world state placed them, so a body's node and its mesh's frame agree
    // with the world.
    let bytes = solidcraft_io::export_glb(
        &shown_document(s),
        &s.model.state(),
        &world,
        bodies,
        &name,
        &solidcraft_io::GlbOptions { quality: quality.quality, hierarchy, glass },
    )?;
    write_export_file(path, &bytes)?;
    Ok(json!({"path": path, "bytes": bytes.len(), "format": format!("{:?}", Format::GLB)}))
}

/// An image the design shows on the model: its corners in its component's frame and in the world
/// (at the first placement, following its sketch when anchored), its owner component and its image.
struct ShownDecal {
    name: String,
    component: u64,
    local: solidcraft_doc::canvas::CanvasCorners,
    corners: solidcraft_doc::canvas::CanvasCorners,
    image: Vec<u8>,
}

/// The images the design shows, canvases and decals alike, for an export. A hidden image is left
/// out; one that can't be placed or whose image is damaged is left out with a warning; one whose
/// sketch can't place it is written where its own centre, width and angle do, with a warning.
fn shown_decals(doc: &solidcraft_doc::Document, st: &solidcraft_doc::ModelState, warnings: &mut Vec<String>) -> Vec<ShownDecal> {
    let (vals, _) = doc.param_values();
    let mut decals = Vec::new();
    for c in doc.canvases.iter().filter(|c| c.visible) {
        if c.bytes().is_empty() {
            warnings.push(format!("decal `{}`: its image is damaged: left out", c.name));
            continue;
        }
        let (owner, local) = match doc.canvas_local_corners(&vals, c, st) {
            Ok(placed) => placed,
            Err(e) => {
                warnings.push(format!("decal `{}`: {e}: left out", c.name));
                continue;
            }
        };
        if let Some(anchor) = &c.anchor
            && let Err(e) = doc.canvas_anchor_corners(c, anchor, st)
        {
            warnings.push(format!("decal `{}`: {e}: exported where its own centre, width and angle place it", c.name));
        }
        if c.opacity < 1.0 {
            warnings.push(format!("decal `{}` is partly transparent in SolidCraft: exported opaque", c.name));
        }
        let image = exported_image(c, warnings);
        let m = doc.component_transform(owner);
        let corners = if solidcraft_doc::is_identity(&m) { local } else { local.map(|p| solidcraft_doc::apply_point(&m, p)) };
        decals.push(ShownDecal { name: c.name.clone(), component: owner, local, corners, image });
    }
    decals
}

/// `c`'s picture as an export writes it: its own bytes, or, when its orientation turns or mirrors
/// it, the pixels as it shows them, as a PNG. A reader that ignores the EXIF tag would show the
/// bytes on their side on a quad of the shape SolidCraft shows (#19112). The picture is read under
/// the limits the view reads it with (`image::load_from_memory`'s defaults), so a picture the view
/// shows is exported upright. One that can't be turned is written as stored, with a warning.
fn exported_image(c: &solidcraft_doc::canvas::Canvas, warnings: &mut Vec<String>) -> Vec<u8> {
    let bytes = c.bytes();
    if !(2..=8).contains(&c.orientation) {
        return bytes.to_vec();
    }
    let turned = super::canvas_sketch::shown_picture(bytes, c.orientation, image::Limits::default()).and_then(|shown| {
        let mut png = std::io::Cursor::new(Vec::new());
        shown.write_to(&mut png, image::ImageFormat::Png)?;
        Ok(png.into_inner())
    });
    turned.unwrap_or_else(|e| {
        warnings.push(format!("decal `{}`: its picture can't be turned upright ({e}): written as stored, on its side", c.name));
        bytes.to_vec()
    })
}

/// What an export through cadmpeg writes beyond the bodies: OpenUSD's physics, a render setup's
/// images and the pictures shown on the model.
#[derive(Clone, Default)]
struct CadmpegChoices<'a> {
    physics: bool,
    setup: Option<&'a str>,
    images: bool,
    meshes_only: bool,
    usd: UsdChoices,
    /// For a viewer: Y up, and a body with no colour in the app's default body colour.
    viewer: bool,
    omit_instance_suffix: bool,
}

/// The design's shown decals for an OpenUSD export, each in its component's frame and the world.
fn usd_decals(doc: &solidcraft_doc::Document, st: &solidcraft_doc::ModelState, warnings: &mut Vec<String>) -> Vec<solidcraft_io::DecalPlan> {
    let mut decals = Vec::new();
    for d in shown_decals(doc, st, warnings) {
        let Ok(to_component) = solidcraft_kernel::affine::inverse(&doc.component_transform(d.component)) else {
            warnings.push(format!("decal `{}`: its component's placement is degenerate: left out", d.name));
            continue;
        };
        let world = d.corners.map(|p| [p.x, p.y, p.z]);
        let local = world.map(|p| solidcraft_kernel::affine::apply_point(&to_component, p));
        let sha256 = solidcraft_doc::render_resources::HdrId::of(&d.image).to_string();
        let image = solidcraft_io::SurfaceMap { sha256, bytes: std::sync::Arc::from(d.image) };
        decals.push(solidcraft_io::DecalPlan { name: d.name, component: d.component, local, world, image });
    }
    decals
}

/// The design's shown decals for a URDF export, each in its component's frame.
fn urdf_decals(doc: &solidcraft_doc::Document, st: &solidcraft_doc::ModelState, warnings: &mut Vec<String>) -> Vec<solidcraft_io::urdf::UrdfDecal> {
    let mut decals = Vec::new();
    for d in shown_decals(doc, st, warnings) {
        let Ok(to_component) = solidcraft_kernel::affine::inverse(&doc.component_transform(d.component)) else {
            warnings.push(format!("decal `{}`: its component's placement is degenerate: left out", d.name));
            continue;
        };
        let corners = d.corners.map(|p| {
            let [x, y, z] = solidcraft_kernel::affine::apply_point(&to_component, [p.x, p.y, p.z]);
            solidcraft_values::Vec3::new(x, y, z)
        });
        decals.push(solidcraft_io::urdf::UrdfDecal { name: d.name, component: d.component, corners, image: d.image });
    }
    decals
}

/// The model folder `path` names: the path, less a `.sdf` ending (the save picker adds one).
fn sdf_folder(path: &str) -> std::path::PathBuf {
    let p = std::path::Path::new(path);
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sdf")) { p.with_extension("") } else { p.to_path_buf() }
}

/// The full path of the folder `path` reaches on Linux and macOS, where making it follows each
/// link among its folders: each `..` goes up from where the folders before it lead, also after a
/// folder still to be made (a `file://` URI names the model folder so). Windows, which works `..`
/// out on the text, and the browser take the path as written, `..` worked out.
fn folder_reached(path: &std::path::Path) -> std::path::PathBuf {
    #[cfg(unix)]
    if let Ok(full) = std::path::absolute(path) {
        let mut out = std::path::PathBuf::new();
        for part in full.components() {
            match part {
                std::path::Component::ParentDir => {
                    out = out.canonicalize().unwrap_or(out);
                    out.pop();
                }
                std::path::Component::CurDir => {}
                part => out.push(part),
            }
        }
        return out.canonicalize().unwrap_or(out);
    }
    super::design_link::absolute(path)
}

/// The design as a Gazebo model folder (docs/sdf.md): bodies where the design places them (an
/// exploded view is shown only), with their colours, and each shown decal where it is shown.
/// Every path is checked and the package made before anything is written; the folder and its
/// `meshes/` and `textures/` subfolders are made if missing, the meshes and images go first and
/// `model.sdf` last.
fn export_sdf(s: &Session, cmd: &str, path: &str, p: &Value) -> Result<Value> {
    refuse_compact(p, cmd)?;
    let flag = |key: &str, default: bool| match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
    };
    // `kinematics` writes every link and joint; expanding linked designs needs them, so it implies it.
    let robot = robot_options(s, cmd, p)?;
    let kinematic = flag("kinematics", false)? || robot.expand.is_some();
    if !kinematic && robot.pose != solidcraft_io::urdf::Pose::Current {
        return Err(bad(cmd, "`pose` needs `kinematics: true` (or `expand_linked: true`): a model of one link has no joints to pose"));
    }
    let is_static = flag("static", !kinematic)?;
    // Every link under gravity unless told otherwise, as before; File > Export SDF Model asks.
    let gravity = flag("gravity", true)?;
    // How model.sdf names its files: `mesh_uris`, or the older `model_uris` (true: model://,
    // false: relative), refused when it says otherwise than a given `mesh_uris`.
    let legacy = if flag("model_uris", false)? { "model" } else { "relative" };
    let mesh_uris = match p.get("mesh_uris") {
        None | Some(Value::Null) => legacy,
        Some(Value::String(v)) if matches!(v.as_str(), "relative" | "model" | "file" | "both") => v.as_str(),
        Some(v) => return Err(bad(cmd, format!("`mesh_uris` must be relative, model, file or both, not {v}"))),
    };
    let given = |key: &str| p.get(key).is_some_and(|v| !v.is_null());
    if given("model_uris") && given("mesh_uris") && mesh_uris != legacy {
        return Err(bad(cmd, "`model_uris` and `mesh_uris` disagree: give `mesh_uris` alone"));
    }
    // Simple collision shapes stand in for the meshes of a model's links (#35273).
    let simple_collisions = flag("simple_collisions", false)?;
    if simple_collisions && !kinematic {
        return Err(bad(cmd, "`simple_collisions` needs `kinematics: true` (or `expand_linked: true`): the shapes are written for a model's links"));
    }
    let folder = sdf_folder(path);
    // A file:// URI names the model folder by the full path the writes below reach. A browser's
    // storage has no full path.
    let full_folder = || {
        let full = folder_reached(&folder);
        let text = full.to_string_lossy().to_string();
        if !cfg!(target_arch = "wasm32") && full.is_absolute() && !text.contains("://") {
            Ok(text)
        } else {
            Err(bad(cmd, format!("`mesh_uris: {mesh_uris}` names the files by the model folder's full path, and {} has none", folder.display())))
        }
    };
    let mesh_uris = match mesh_uris {
        "model" => solidcraft_io::MeshUris::Model,
        "file" => solidcraft_io::MeshUris::File(full_folder()?),
        "both" => solidcraft_io::MeshUris::Both(full_folder()?),
        _ => solidcraft_io::MeshUris::Relative,
    };
    let name = match p.get("name") {
        None | Some(Value::Null) => folder.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        Some(Value::String(n)) => n.trim().to_string(),
        Some(_) => return Err(bad(cmd, "`name` must be text")),
    };
    if name.is_empty() {
        return Err(bad(cmd, "the model needs a name: give `name`, or a path that ends in the model's folder"));
    }
    let quality = mesh_quality(p, cmd)?;
    let bodies = string_list(cmd, p, "bodies")?;
    let st = s.model.state();
    let mut warnings = Vec::new();
    // The links and joints of the design with its uncaptured moves, as the URDF takes it.
    let (jointed, held) = if kinematic { jointed_document(s) } else { (std::borrow::Cow::Borrowed(&*s.doc), Vec::new()) };
    if !kinematic && !s.uncaptured_moves().is_empty() {
        warnings.push("components moved but not captured are exported where the design places them".to_string());
    }
    // The one link takes each decal where the design shows it, on every placement of its
    // component; the links of a kinematic model take it in its component's frame, each link of
    // the component drawing it.
    let mut decals = Vec::new();
    let mut component_decals = Vec::new();
    if kinematic {
        component_decals = urdf_decals(&jointed, &st, &mut warnings);
    } else {
        let placements = s.doc.placements();
        for d in shown_decals(&s.doc, &st, &mut warnings) {
            for (comp, _, m) in &placements {
                if *comp != d.component {
                    continue;
                }
                let corners = if solidcraft_doc::is_identity(m) { d.local } else { d.local.map(|p| solidcraft_doc::apply_point(m, p)) };
                decals.push(solidcraft_io::SdfDecal { name: d.name.clone(), corners, image: d.image.clone() });
            }
        }
    }
    let options = solidcraft_io::SdfOptions {
        name: name.clone(),
        gravity,
        is_static,
        mesh_uris,
        folder: folder.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| name.clone()),
        quality: quality.quality,
        bodies,
        decals,
        component_decals,
        description: format!("Exported by SolidCraft from the design {}", s.doc.name),
        simple_collisions,
    };
    let pkg = if kinematic {
        warnings.extend(held.iter().map(|name| held_warning(name)));
        solidcraft_io::sdf_robot(&jointed, &jointed.painted(&st), &options, &robot)?
    } else {
        let world = solidcraft_doc::world_state(&s.doc, &st)?;
        solidcraft_io::sdf_model(&s.doc, &st, &s.doc.painted(&world), &options)?
    };
    warnings.extend(pkg.warnings);
    let dir = folder.to_string_lossy().to_string();
    if solidcraft_io::vfs::is_file(&dir) {
        return Err(bad(cmd, format!("{dir} is a file: the model is written as a folder")));
    }
    // The model folder's subfolders that get a file (`meshes/`, and `textures/` when there are
    // images), in the order their first file comes.
    let mut subfolders: Vec<String> = Vec::new();
    for (n, _) in &pkg.files {
        if let Some((sub, _)) = n.split_once('/') {
            let sub = folder.join(sub).to_string_lossy().to_string();
            if !subfolders.contains(&sub) {
                subfolders.push(sub);
            }
        }
    }
    if let Some(sub) = subfolders.iter().find(|sub| solidcraft_io::vfs::is_file(sub)) {
        return Err(bad(cmd, format!("{sub} is a file: the model's files are written in a folder of that name")));
    }
    let targets: Vec<(String, &[u8])> = pkg.files.iter().map(|(n, b)| (folder.join(n).to_string_lossy().to_string(), b.as_slice())).collect();
    for t in std::iter::once(&dir).chain(&subfolders).chain(targets.iter().map(|(t, _)| t)) {
        solidcraft_io::vfs::check_new(t).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(t, &e)))?;
    }
    // Missing folders above the model folder are made too: checked as a new destination, as the
    // files were above, so an allowed folder's new subfolders are in scope.
    for d in std::iter::once(&dir).chain(&subfolders) {
        solidcraft_io::vfs::create_new_dir_all(d).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(d, &e)))?;
    }
    let mut written: Vec<String> = Vec::new();
    for (t, bytes) in &targets {
        if let Err(e) = solidcraft_io::vfs::write(t, bytes) {
            let before = if written.is_empty() { "none".to_string() } else { written.join(", ") };
            return Err(EngineError::Other(format!("{t}: {e} (written before it: {before})")));
        }
        written.push(t.clone());
    }
    let reply = crate::schema::file::SdfExportResult {
        path: dir,
        format: "Sdf".into(),
        name,
        files: written,
        bodies: pkg.bodies,
        decals: pkg.decals,
        warnings,
        param_warnings: Vec::new(),
        links: kinematic.then_some(pkg.links),
        joints: kinematic.then_some(pkg.joints),
        report: pkg.report.as_ref().map(crate::schema::file::RobotExportReport::from),
        modelled_threads: None,
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// `pose` and `expand_linked` of a robot export (URDF, MJCF and SDF with its kinematics): the
/// joint values the file is written at, and whether the designs linked components name are read
/// and expanded into it. Both are optional, and leaving both out writes what the export always
/// wrote. The designs are read by [`robot_links::RobotDesigns`], through the folder scope.
fn robot_options(s: &Session, cmd: &str, p: &Value) -> Result<solidcraft_io::urdf::RobotOptions> {
    use solidcraft_io::urdf::{LinkedExpansion, Pose, RobotOptions};
    let pose = match p.get("pose") {
        None | Some(Value::Null) => Pose::Current,
        Some(Value::String(v)) if v == "current" => Pose::Current,
        Some(Value::String(v)) if v == "reference" => Pose::Reference,
        Some(v) => return Err(bad(cmd, format!("`pose` must be current or reference, not {v}"))),
    };
    let expand = match p.get("expand_linked") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`expand_linked` must be true or false")),
    };
    let loader = std::sync::Arc::new(super::component_link::robot_links::RobotDesigns { validation: s.validation() });
    Ok(RobotOptions { pose, expand: expand.then(|| LinkedExpansion { loader, file: s.path.clone().or_else(|| s.source_path.clone()) }) })
}

/// The URDF or MJCF export report a reply carries: only when the call gave `expand_linked` or
/// `pose`, so a plain export replies as it always has. (SDF's comes with `kinematics` too.)
fn robot_report(p: &Value, report: &solidcraft_io::urdf::RobotReport) -> Option<crate::schema::file::RobotExportReport> {
    let given = |k: &str| !matches!(p.get(k), None | Some(Value::Null));
    (given("expand_linked") || given("pose")).then(|| crate::schema::file::RobotExportReport::from(report))
}

/// The OpenUSD encoding a name or extension asks for: text, binary or package.
fn usd_encoding(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or(name).to_ascii_lowercase().as_str() {
        "usda" => "text",
        "usdz" => "package",
        _ => "binary",
    }
}

/// An export through cadmpeg (OpenUSD, Rhino): the design written into cadmpeg's neutral model
/// (its components and placements when no bodies are chosen and the format holds them, each
/// body's exact B-rep and, where the format takes it, its mesh at `quality`, and the looks the
/// design shows), then written by cadmpeg's writer for `format`; for OpenUSD the path's extension
/// picks text (`.usda`), binary (`.usdc`, `.usd`) or a package (`.usdz`). FreeCAD is refused:
/// cadmpeg cannot write a new FreeCAD file yet. What the view hides is written hidden. Written
/// atomically, so a refusal or a failed write leaves a file already there as it was. What the
/// file could not carry is in the reply's warnings, among them each body a render setup gives an
/// image texture or optics, written with its look alone. With `physics`, OpenUSD also holds the
/// joints, grounding and each component's mass, with `setup` the image textures that render
/// setup gives bodies, and with `images` the pictures shown on the model (both in a `.usdz`
/// package).
fn export_cadmpeg(
    s: &Session,
    cmd: &str,
    path: &str,
    bodies: &[String],
    quality: solidcraft_io::MeshOptions,
    format: Format,
    choices: CadmpegChoices<'_>,
) -> Result<Value> {
    let CadmpegChoices { physics, setup, images, meshes_only, usd, viewer, omit_instance_suffix } = choices;
    // As a destination whose folder may be missing: `write_export_file` makes it.
    solidcraft_io::vfs::check_new(path).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(path, &e)))?;
    let world = s.world_state()?;
    // The placements the world has, uncaptured moves included, so the assembly is written where
    // the design shows it, as chosen bodies are; with physics written, as URDF has them, a
    // placement the joints place is where they place it, so its joints' frames meet as the
    // simulator starts. An export that writes no physics (chosen bodies, a placement that is not
    // rigid) is written where the design shows it, and says nothing of joints.
    let jointed = if physics { Some(jointed_document(s)) } else { None };
    let (doc, held) = match jointed {
        Some((doc, held)) if solidcraft_io::CadmpegOptions::physics_fits(&doc, bodies) => (doc, held),
        _ => (shown_document(s), Vec::new()),
    };
    let hidden = solidcraft_io::Hidden {
        bodies: world.bodies.iter().filter(|b| !s.body_visible(&b.name)).map(|b| b.name.clone()).collect(),
        placements: s.visibility.hidden_occurrences.clone(),
    };
    let mut warnings = Vec::new();
    let (surfaces, optics) = match setup {
        Some(name) => (
            super::render::surface_bindings::export_plans(s, name, cmd, &mut warnings)?,
            super::render::surface_bindings::optics_plans(s, name, cmd, &mut warnings)?,
        ),
        None => (Vec::new(), Vec::new()),
    };
    let decals = if images { usd_decals(&doc, &s.model.state(), &mut warnings) } else { Vec::new() };
    let options = solidcraft_io::CadmpegOptions {
        hidden,
        physics,
        surfaces,
        decals,
        optics,
        meshes_only,
        simulation: usd.simulation,
        root_name: usd.root_name,
        component_names: usd.component_names,
        y_up: viewer,
        default_colour: viewer.then_some(solidcraft_io::GLB_DEFAULT_COLOR),
        omit_instance_suffix,
    };
    let (bytes, written) =
        solidcraft_io::cadmpeg_export(&doc, &s.model.state(), &world, bodies, &options, path, quality.quality, format).map_err(EngineError::Other)?;
    warnings.extend(written);
    warnings.extend(held.iter().map(|name| held_warning(name)));
    let label = format.label();
    let chosen = |b: &str| bodies.is_empty() || bodies.iter().any(|x| x == b);
    // The chosen setup's images and optics are written (or what is not is a warning already).
    if setup.is_none() {
        let bound = super::render::bound_bodies(s, cmd)?;
        for b in world.bodies.iter().filter(|b| chosen(&b.name)) {
            if let Some((setup, what)) = bound.get(&b.name) {
                warnings.push(format!(
                    "{}: render setup `{setup}` gives it {what}, which {label} export does not write yet: written with its look",
                    b.name
                ));
            }
        }
    }
    write_export_file(path, &bytes)?;
    let reply = ExportResult { path: path.to_string(), bytes: bytes.len(), format: format!("{format:?}"), warnings, ..ExportResult::default() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// The design with its occurrences where [`Session::world_state`] shows them:
/// [`Session::placed_document`] with the frame a previewed study or a joint drag shows over it.
fn shown_document(s: &Session) -> std::borrow::Cow<'_, solidcraft_doc::Document> {
    let mut doc = s.placed_document();
    let frame = s.drag_moves();
    if !frame.is_empty() {
        let doc = doc.to_mut();
        for o in &mut doc.occurrences {
            if let Some(m) = frame.get(&o.id) {
                o.transform = *m;
            }
        }
        // A move comes before the pose a flexible occurrence has for the part, as in the world.
        for pose in &mut doc.assembly.poses {
            if let Some(m) = frame.get(&pose.inner) {
                pose.transform = *m;
            }
        }
    }
    doc
}

/// The design with its uncaptured moves (not the exploded view, which is shown only), except
/// for the occurrences the joint solver places: it puts them back as soon as a joint moves, so
/// they stay where their joints place them. With the names of those left so.
fn jointed_document(s: &Session) -> (std::borrow::Cow<'_, solidcraft_doc::Document>, Vec<String>) {
    let moves = s.uncaptured_moves();
    if moves.is_empty() {
        return (std::borrow::Cow::Borrowed(&*s.doc), Vec::new());
    }
    let placed = solidcraft_doc::joints::solve(&s.doc, &s.model.state()).world;
    let mut held = Vec::new();
    let mut doc = (*s.doc).clone();
    for o in &mut doc.occurrences {
        match moves.get(&o.id) {
            Some(_) if placed.contains_key(&o.id) => held.push(o.name.clone()),
            Some(t) => o.transform = *t,
            None => {}
        }
    }
    (std::borrow::Cow::Owned(doc), held)
}

/// An MJCF export's files: `meshes` in the folder of `path`, then `main` at `path`. Every path is
/// checked before anything is written; the written paths, in order.
fn write_package(path: &str, meshes: &[(String, Vec<u8>)], main: &[u8]) -> Result<Vec<String>> {
    let dir = std::path::Path::new(path).parent().unwrap_or(std::path::Path::new(""));
    let mut targets: Vec<(String, &[u8])> = meshes.iter().map(|(n, b)| (dir.join(n).to_string_lossy().to_string(), b.as_slice())).collect();
    targets.push((path.to_string(), main));
    for (t, _) in &targets {
        solidcraft_io::vfs::check(t).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(t, &e)))?;
    }
    refuse_cancelled_export()?;
    let mut written: Vec<String> = Vec::new();
    for (t, bytes) in &targets {
        if let Err(e) = solidcraft_io::vfs::write(t, bytes) {
            let before = if written.is_empty() { "none".to_string() } else { written.join(", ") };
            return Err(EngineError::Other(format!("{t}: {e} (written before it: {before})")));
        }
        written.push(t.clone());
    }
    Ok(written)
}

/// The warning for occurrence `name`, moved without the move captured, written where its joints
/// place it ([`jointed_document`]).
fn held_warning(name: &str) -> String {
    format!("`{name}` was moved but the move is not captured: exported where its joints place it")
}

/// Where the meshes go for a URDF in `dir` so that `mesh_prefix` finds them: the folder, and the
/// start of their file names. A `package://<name>/` path is taken from the package when the URDF
/// is in it (`<name>/` or `<name>/urdf/`), else from the URDF's folder. `None`: the prefix is a
/// web or other address, with no folder on this computer.
fn mesh_place(prefix: &str, dir: &std::path::Path) -> Option<(std::path::PathBuf, String)> {
    let split = |text: &str| match text.rsplit_once('/') {
        Some(("", start)) => ("/".to_string(), start.to_string()),
        Some((folder, start)) => (folder.to_string(), start.to_string()),
        None => (String::new(), text.to_string()),
    };
    if let Some(rest) = prefix.strip_prefix("package://") {
        let (package, inner) = rest.split_once('/').unwrap_or((rest, ""));
        let named = |d: &std::path::Path| d.file_name().is_some_and(|n| n == package);
        let root = match dir.parent() {
            Some(parent) if dir.file_name().is_some_and(|n| n == "urdf") && named(parent) => parent,
            _ => dir,
        };
        let (folder, start) = split(inner);
        return Some((root.join(folder), start));
    }
    if let Some(rest) = prefix.strip_prefix("file://") {
        // A URL: `%20` is a space, and `/C:/robot` is the Windows folder `C:/robot`.
        let rest = percent_decoded(rest)?;
        let drive = |t: &str| t.as_bytes().get(2) == Some(&b':') && t.as_bytes().get(1).is_some_and(u8::is_ascii_alphabetic);
        let rest = if rest.starts_with('/') && drive(&rest) { rest.get(1..)?.to_string() } else { rest };
        let (folder, start) = split(&rest);
        return Some((std::path::PathBuf::from(folder), start));
    }
    if prefix.contains("://") {
        return None;
    }
    let (folder, start) = split(prefix);
    Some((dir.join(folder), start))
}

/// `text` with each `%XX` turned back into its byte; `None` when that is not UTF-8 or a `%` is
/// not followed by two hex digits.
fn percent_decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The assembly as a URDF and its meshes next to it (docs/urdf.md). Every path is checked before
/// anything is written; the meshes go first and the `.urdf` last.
fn export_urdf(s: &Session, cmd: &str, path: &str, p: &Value) -> Result<Value> {
    refuse_compact(p, cmd)?;
    let positive = |k: &str| match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => num(p, k).filter(|x| *x > 0.0).map(Some).ok_or_else(|| bad(cmd, format!("`{k}` must be a positive number"))),
    };
    let flag = |k: &str, default: bool| match p.get(k) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, format!("`{k}` must be true or false"))),
    };
    // `io::urdf` refuses a prefix XML cannot hold.
    let mesh_prefix = str_(p, "mesh_prefix").unwrap_or("").to_string();
    let mut options = solidcraft_io::UrdfOptions {
        mesh_prefix,
        effort: positive("effort")?,
        velocity: positive("velocity")?,
        mimic: flag("mimic", false)?,
        decals: Vec::new(),
        quality: chord_quality(p, cmd)?,
        robot: robot_options(s, cmd, p)?,
        jointed_copies: false,
        decal_obj: false,
        simple_collisions: false,
    };
    // The pictures shown on the model are written only when asked for, so an export made the
    // usual way writes what it always has.
    let images = match p.get("images") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`images` must be true or false"))?,
    };
    // true: the meshes where `mesh_prefix` points. Off by default, as before: every mesh next to
    // the `.urdf` whatever the prefix says.
    let place_meshes = flag("place_meshes", false)?;
    let file = std::path::Path::new(path);
    let stem = file.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| s.doc.name.clone());
    // Occurrences where they are shown, uncaptured moves included, except those the joint solver
    // places: it puts them back as soon as a joint moves, so the move must not become part of
    // their links.
    let st = s.model.state();
    let (doc, held) = jointed_document(s);
    let mut decal_warnings = Vec::new();
    if images {
        options.decals = urdf_decals(&doc, &st, &mut decal_warnings);
    }
    let mut pkg = solidcraft_io::urdf(&doc, &doc.painted(&st), &stem, &options)?;
    pkg.warnings.extend(decal_warnings);
    pkg.warnings.extend(held.iter().map(|name| held_warning(name)));
    let dir = file.parent().unwrap_or(std::path::Path::new(""));
    let (folder, name_start) = match mesh_place(&options.mesh_prefix, dir) {
        _ if !place_meshes => (dir.to_path_buf(), String::new()),
        Some(place) => place,
        None => {
            pkg.warnings.push(format!("`mesh_prefix` {} is not a place on this computer: the meshes are next to the URDF", options.mesh_prefix));
            (dir.to_path_buf(), String::new())
        }
    };
    let mut targets: Vec<(String, &[u8])> =
        pkg.meshes.iter().map(|(n, b)| (folder.join(format!("{name_start}{n}")).to_string_lossy().to_string(), b.as_slice())).collect();
    targets.push((path.to_string(), pkg.xml.as_bytes()));
    for (t, _) in &targets {
        solidcraft_io::vfs::check(t).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(t, &e)))?;
    }
    if !pkg.meshes.is_empty() && solidcraft_io::safe_write::is_document_portal_grant_parent(&folder) {
        return Err(bad(cmd, "Save the URDF in Documents or give SolidCraft access to the export folder so it can write the meshes."));
    }
    refuse_cancelled_export()?;
    if folder != dir && !pkg.meshes.is_empty() {
        let at = folder.to_string_lossy();
        solidcraft_io::vfs::create_dir_all(&at).map_err(|e| EngineError::Other(solidcraft_io::vfs::named(&at, &e)))?;
    }
    let mut written: Vec<String> = Vec::new();
    for (t, bytes) in &targets {
        if let Err(e) = solidcraft_io::vfs::write(t, bytes) {
            let before = if written.is_empty() { "none".to_string() } else { written.join(", ") };
            return Err(EngineError::Other(format!("{t}: {e} (written before it: {before})")));
        }
        written.push(t.clone());
    }
    let mut reply = json!({
        "path": path, "format": "Urdf", "files": written, "links": pkg.model.links.len(), "joints": pkg.model.joints.len(),
        "warnings": pkg.warnings,
    });
    if let Some(report) = robot_report(p, &pkg.report) {
        reply["report"] = serde_json::to_value(report).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    }
    Ok(reply)
}

/// The assembly as an MJCF and its meshes next to it (docs/mjcf.md): the design as the URDF export
/// takes it ([`jointed_document`]), the meshes first and the `.xml` last.
fn export_mjcf(s: &Session, cmd: &str, path: &str, p: &Value) -> Result<Value> {
    let tendons = match p.get("tendons") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) => Some(Vec::new()),
        Some(Value::Array(names)) => Some(
            names
                .iter()
                .map(|n| n.as_str().filter(|n| !n.trim().is_empty()).map(str::to_string))
                .collect::<Option<Vec<_>>>()
                .filter(|n| !n.is_empty())
                .ok_or_else(|| bad(cmd, "`tendons` must be true, false or a list of route names"))?,
        ),
        Some(_) => return Err(bad(cmd, "`tendons` must be true, false or a list of route names")),
    };
    let options = solidcraft_io::MjcfOptions { robot: robot_options(s, cmd, p)?, tendons };
    let stem = std::path::Path::new(path).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| s.doc.name.clone());
    let st = s.model.state();
    let (doc, held) = jointed_document(s);
    let mut pkg = solidcraft_io::mjcf_with(&doc, &doc.painted(&st), &stem, &options)?;
    pkg.warnings.extend(held.iter().map(|n| held_warning(n)));
    let written = write_package(path, &pkg.meshes, pkg.xml.as_bytes())?;
    let mut reply = json!({
        "path": path, "format": "Mjcf", "files": written, "bodies": pkg.bodies, "joints": pkg.joints,
        "equalities": pkg.equalities, "warnings": pkg.warnings,
    });
    if let Some(report) = robot_report(p, &pkg.report) {
        reply["report"] = serde_json::to_value(report).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    }
    Ok(reply)
}

fn save_mesh(s: &mut Session, p: &Value) -> Result<Value> {
    at_export_rigor(s, |s| save_mesh_built(s, p))
}

fn save_mesh_built(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.save_mesh";
    let path = path_arg(p, cmd)?;
    let format = match str_(p, "format").map(str::to_ascii_lowercase).as_deref() {
        None => match std::path::Path::new(path).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).as_deref() {
            Some("3mf") => Format::THREE_MF,
            _ => Format::STL_BINARY,
        },
        Some("stl") if bool_(p, "ascii").unwrap_or(false) => Format::STL_ASCII,
        Some("stl") => Format::STL_BINARY,
        Some("3mf") => Format::THREE_MF,
        Some("3mf-tagged") => Format::THREE_MF_TAGGED,
        Some(other) => return Err(bad(cmd, format!("unknown mesh format `{other}` (stl, 3mf, 3mf-tagged)"))),
    };
    // `slicer` sends the saved file to a program, through the same pipeline as `file.send_to_slicer`
    // (a slicer that needs starting is waited for, `single_instance` applies). It is kept for scripts
    // and may be deprecated later in favour of `file.send_to_slicer` or a Send to App workflow; that is
    // a possibility, not a plan.
    let quality = mesh_quality(p, cmd)?;
    let parts = mesh_parts(s, p, cmd, format)?;
    // Read before `slicer`, so a wrong value is refused there too; a file sent to a slicer is laid
    // on its print faces whatever this says.
    let lay = lay_on_print_faces(p, cmd, format)?;
    if let Some(spec) = str_(p, "slicer") {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (spec, parts);
            return Err(bad(cmd, "a slicer can't be started from the browser"));
        }
        #[cfg(not(target_arch = "wasm32"))]
        return send::send(
            s,
            send::Send {
                cmd,
                kind: crate::slicers::TargetKind::Slicer,
                spec,
                bodies: named_bodies(s, cmd, p)?,
                parts,
                separate: false,
                format,
                quality,
                dest: send::Dest::Path(path),
                name: None,
                copy: None,
                single_instance: bool_(p, "single_instance").unwrap_or(true),
                wait: send::Wait::Block,
                design: false,
                wait_ms: 0,
            },
        );
    }
    let bodies = named_bodies(s, cmd, p)?;
    if lay {
        return export_laid_to(s, path, format, &bodies, &parts, quality);
    }
    export_to(s, cmd, path, format, &bodies, &parts, quality, true)
}

/// The browser build can't start a program.
fn starts_programs(_: &Session) -> std::result::Result<(), String> {
    if cfg!(target_arch = "wasm32") { Err("a slicer can't be started from the browser".into()) } else { Ok(()) }
}

/// Save the bodies to this user's slicer folder and start the slicer with the file. The file
/// name stays the same for the same design and bodies, so sending again replaces it.
fn send_to_slicer(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.send_to_slicer";
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (s, p);
        Err(bad(cmd, "a slicer can't be started from the browser"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let format = match str_(p, "format").map(str::to_ascii_lowercase).as_deref() {
            None | Some("3mf") => Format::THREE_MF,
            Some("stl") => Format::STL_BINARY,
            Some("3mf-tagged") => Format::THREE_MF_TAGGED,
            Some("step" | "stp") => Format::STEP,
            Some(other) => return Err(bad(cmd, format!("unknown format `{other}` (stl, 3mf, 3mf-tagged, step)"))),
        };
        let spec = str_(p, "slicer").ok_or_else(|| bad(cmd, "give `slicer` (see file.slicers)"))?;
        let wait = send::Wait::parse(str_(p, "wait")).ok_or_else(|| bad(cmd, "`wait` is block, return or no"))?;
        let name = send_name(p, cmd)?;
        let copy = copy_param(p, cmd)?;
        let separate = separate_objects(p, cmd, format)?;
        send::send(
            s,
            send::Send {
                cmd,
                kind: crate::slicers::TargetKind::Slicer,
                spec,
                bodies: named_bodies(s, cmd, p)?,
                parts: Vec::new(),
                separate,
                format,
                quality: Default::default(),
                dest: send::Dest::Folder,
                name,
                copy,
                single_instance: bool_(p, "single_instance").unwrap_or(true),
                wait,
                design: false,
                wait_ms: 0,
            },
        )
    }
}

/// Send to Slicer's `objects` (#35939): `component`, the default, sends the bodies of one placed
/// component as one object, where they are to each other (#27495); `body` sends each body as an
/// object of its own, which the slicer can arrange apart. Only a 3MF has objects.
#[cfg(not(target_arch = "wasm32"))]
fn separate_objects(p: &Value, cmd: &str, format: Format) -> Result<bool> {
    match p.get("objects") {
        None | Some(Value::Null) => Ok(false),
        Some(v) => match v.as_str() {
            Some("component") => Ok(false),
            Some("body") if format.takes("objects") => Ok(true),
            Some("body") => Err(bad(cmd, "`objects: body` is for 3MF: other formats have no objects")),
            _ => Err(bad(cmd, format!("`objects` must be component or body, not {v}"))),
        },
    }
}

/// Validate the optional file stem for both send commands.
#[cfg(not(target_arch = "wasm32"))]
fn send_name<'a>(p: &'a Value, cmd: &str) -> Result<Option<&'a str>> {
    match p.get("name") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => {
            crate::slicer_files::check_name(name).map_err(|why| bad(cmd, format!("`name` can't be the file's name: {why}")))?;
            Ok(Some(name.as_str()))
        }
        Some(other) => Err(bad(cmd, format!("`name` must be text, not {other}"))),
    }
}

/// A folder to keep the sent file in, in place of the send folder; an agent reaches only its own folders.
#[cfg(not(target_arch = "wasm32"))]
fn copy_param(p: &Value, cmd: &str) -> Result<Option<send::Copy>> {
    // The folder as given: a blank one is no folder, but a name with spaces at its end is a name.
    match str_(p, "copy_to").filter(|d| !d.trim().is_empty()) {
        None => Ok(None),
        Some(dir) if dir.len() < 4096 => {
            // It may not exist yet: its nearest folder that does is checked.
            solidcraft_io::vfs::check_new(dir).map_err(|e| EngineError::Other(e.to_string()))?;
            Ok(Some(send::Copy { dir: dir.into(), overwrite: bool_(p, "copy_overwrite").unwrap_or(false) }))
        }
        Some(_) => Err(bad(cmd, "`copy_to` is too long")),
    }
}

/// The browser build can't start a program: Send to App offers the download instead.
fn starts_apps(_: &Session) -> std::result::Result<(), String> {
    if cfg!(target_arch = "wasm32") { Err(crate::apps::WEB_REFUSAL.into()) } else { Ok(()) }
}

/// A copy of the design as a `.sc` file's bytes, for the folder `at` is in: the file the user has
/// open is never written, so an app that edits the copy can't change it.
#[cfg(not(target_arch = "wasm32"))]
fn design_copy_bytes(s: &Session, cmd: &str, at: &str) -> Result<Vec<u8>> {
    if s.moved_uncaptured() {
        return Err(bad(
            cmd,
            "a component was moved and not captured yet; component.capture_position keeps the move and component.revert_position puts it back, then send",
        ));
    }
    s.container_bytes(Some(at), solidcraft_io::DesignCompression::Fast, false, true, None, true).map_err(|e| EngineError::Other(format!("{at}: {e}")))
}

/// Send the design, or some bodies of it, to an app the user added, and start it with the file.
fn send_to_app(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.send_to_app";
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (s, p);
        Err(bad(cmd, crate::apps::WEB_REFUSAL))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let spec = str_(p, "target").ok_or_else(|| bad(cmd, "give `target` (see file.apps)"))?;
        let app = crate::apps::resolve(spec).ok_or_else(|| {
            bad(cmd, format!("no app `{spec}` (see file.apps; a program can be started only once the user has added it under Send to App)"))
        })?;
        let asked = str_(p, "format").map(str::to_ascii_lowercase).unwrap_or_else(|| app.target.default_format.clone());
        let (format, design) = match asked.as_str() {
            "3mf" => (Format::THREE_MF, false),
            "stl" => (Format::STL_BINARY, false),
            "3mf-tagged" => (Format::THREE_MF_TAGGED, false),
            "step" => (Format::STEP, false),
            "sc" => (Format::THREE_MF, true),
            other => return Err(bad(cmd, format!("unknown format `{other}` (3mf, 3mf-tagged, step, stl, sc)"))),
        };
        let wait_ms = match p.get("wait") {
            None | Some(Value::Null) => 0,
            Some(v) => v.as_u64().filter(|n| *n <= 10_000).ok_or_else(|| bad(cmd, "`wait` is a number of milliseconds, 0 to 10000"))?,
        };
        let name = send_name(p, cmd)?;
        let copy = copy_param(p, cmd)?;
        send::send(
            s,
            send::Send {
                cmd,
                kind: crate::slicers::TargetKind::App,
                spec,
                bodies: named_bodies(s, cmd, p)?,
                parts: Vec::new(),
                separate: false,
                format,
                quality: Default::default(),
                dest: send::Dest::Folder,
                name,
                copy,
                single_instance: false,
                wait: send::Wait::No,
                design,
                wait_ms,
            },
        )
    }
}

fn list_apps(_: &mut Session, _: &Value) -> Result<Value> {
    let apps = crate::apps::targets()
        .into_iter()
        .map(|t| AppInfo {
            found: crate::apps::resolved(&t).is_some(),
            id: t.id,
            name: t.name,
            kind: "app".into(),
            program: t.program,
            args: t.args,
            formats: t.formats,
            default_format: t.default_format,
        })
        .collect();
    serde_json::to_value(AppsResult { apps, param_warnings: Vec::new() }).map_err(|e| bad("file.apps", e.to_string()))
}

fn slicers(_: &mut Session, _: &Value) -> Result<Value> {
    let slicers = crate::slicers::detect()
        .iter()
        .map(|d| SlicerInfo {
            id: d.id.clone(),
            name: d.name.clone(),
            program: d.command.first().cloned(),
            icon: d.icon.as_ref().map(|i| i.path().to_string_lossy().into_owned()),
        })
        .collect();
    serde_json::to_value(SlicersResult { slicers, param_warnings: Vec::new() }).map_err(|e| bad("file.slicers", e.to_string()))
}

fn recovery_dir(p: &Value, cmd: &str) -> Result<std::path::PathBuf> {
    let dir = match str_(p, "dir").filter(|d| !d.trim().is_empty() && d.len() < 4096) {
        Some(d) => d.into(),
        None => crate::recovery::default_dir().ok_or_else(|| bad(cmd, "no recovery folder on this system (give `dir`)"))?,
    };
    // An agent's commands reach the recovery folder only when it is one of their folders.
    solidcraft_io::vfs::check(&dir.to_string_lossy()).map_err(|e| EngineError::Other(e.to_string()))?;
    Ok(dir)
}

fn recovery_list(_s: &mut Session, p: &Value) -> Result<Value> {
    let dir = recovery_dir(p, "doc.recovery_list")?;
    let designs = crate::recovery::orphans(&dir).into_iter().map(RecoveredDesign::from).collect();
    serde_json::to_value(RecoveryListResult { dir, designs, param_warnings: Vec::new() })
        .map_err(|e| EngineError::Other(format!("doc.recovery_list: {e}")))
}

fn recover(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "doc.recover";
    let dir = recovery_dir(p, cmd)?;
    let id = str_(p, "id").ok_or_else(|| bad(cmd, "`id` is required (see doc.recovery_list)"))?;
    let which = super::component_link::LinkedRead::read(p, cmd)?;
    let (bytes, entry) = crate::recovery::load_package(&dir, id)?;
    let (mut doc, draft) = solidcraft_io::read_recovery_container(&bytes)?;
    if let Some(stem) = entry.path.as_deref().and_then(|path| default_name_for(&doc.name, path)) {
        doc.name = stem;
    }
    // The copy holds the linked bodies the design had; a link not read before the copy was made
    // is read now by the same rule as when the design opens.
    let (opened, warnings) = Session::opened_at_reading(doc, None, entry.path.as_deref(), s.validation(), which);
    let mut recovered = crate::recovery::restore_draft(opened, draft.as_deref())?;
    // The file as the app that made the copy knew it, not as it is now: Save asks before it
    // replaces work written since, and a design opened read-only stays so.
    let saving = crate::recovery::saving(&dir, id);
    recovered.disk = saving.disk;
    recovered.read_only = saving.read_only;
    // Where each drawing kept in a file of its own is, so a save writes it there again.
    recovered.drawing_files = crate::recovery::drawing_files(&dir, id, &recovered.doc);
    if bool_(p, "discard").unwrap_or(false) {
        crate::recovery::remove(&dir, id)?;
    }
    s.replace_design(recovered);
    let errors = s.model.results.iter().filter(|r| r.error.is_some()).count();
    let reply = RecoverResult {
        id: id.to_string(),
        document_id: s.document_id.clone(),
        path: entry.path,
        name: entry.name,
        features: s.doc.features.len(),
        errors,
        warnings,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(format!("{cmd}: {e}")))
}

fn recovery_discard(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "doc.recovery_discard";
    let dir = recovery_dir(p, cmd)?;
    let ids: Vec<String> = if bool_(p, "all").unwrap_or(false) {
        crate::recovery::orphans(&dir).into_iter().map(|e| e.id).collect()
    } else {
        vec![str_(p, "id").ok_or_else(|| bad(cmd, "`id` or `all` is required"))?.to_string()]
    };
    for id in &ids {
        crate::recovery::remove(&dir, id)?;
    }
    serde_json::to_value(RecoveryDiscardResult { discarded: ids, param_warnings: Vec::new() }).map_err(|e| EngineError::Other(format!("{cmd}: {e}")))
}

#[cfg(test)]
#[path = "mjcf_tests.rs"]
mod mjcf_tests;

#[cfg(test)]
#[path = "urdf_tests.rs"]
mod urdf_tests;

#[cfg(test)]
#[path = "robot_links_tests.rs"]
mod robot_links_tests;

/// Tests (#30315): a save of `s` as it stands, with components shown at placements of their own
/// (an exploded view), keeps the model cache with no warning, and reopens without a rebuild, with
/// no placements shown and the same bodies (by name and box, in the model and placed) as a copy
/// saved with the view hidden and no cache, which rebuilds its model from the design when it opens.
#[cfg(test)]
pub(crate) fn assert_a_shown_view_saves_the_assembled_cache(s: &mut Session, name: &str) {
    let dir = std::env::temp_dir().join(format!("solidcraft-shown-view-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |n: &str| dir.join(n).to_string_lossy().to_string();
    assert!(!s.pending_moves.is_empty() && !s.moved_uncaptured(), "{name}: placements shown, none to capture");
    let mut hidden = s.scratch();
    hidden.execute("explode.show", &json!({})).unwrap();
    hidden.execute("file.save_as", &json!({"path": path("hidden.sc"), "cache": false})).unwrap();
    let saved = s.execute("file.save_as", &json!({"path": path("shown.sc")})).unwrap();
    assert!(saved.get("cache_not_saved").is_none() && saved.get("warnings").is_none(), "{name}: {saved}");
    let bytes = std::fs::read(path("shown.sc")).unwrap();
    assert!(DesignContainerReader::new(Cursor::new(&bytes[..])).unwrap().has_model_cache(), "{name}");
    let boxes = |bodies: &[solidcraft_doc::ModelBody]| {
        let r = |x: f64| (x * 1e4).round() / 1e4;
        let mut out: Vec<_> = bodies
            .iter()
            .map(|b| {
                let bb = solidcraft_geom::MeshGeom::bounds(&*b.mesh());
                (b.name.clone(), [r(bb.min.x), r(bb.min.y), r(bb.min.z), r(bb.max.x), r(bb.max.y), r(bb.max.z)])
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    };
    let opened = |file: &str| {
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path": path(file)})).unwrap();
        reopened
    };
    let (shown, reference) = (opened("shown.sc"), opened("hidden.sc"));
    assert_eq!(shown.model.recomputed, 0, "{name}: opens from the cache");
    assert!(reference.model.recomputed > 0, "{name}: the reference is rebuilt from the design, not taken from the same model");
    assert!(shown.pending_moves.is_empty(), "{name}: no placements shown");
    assert!(!shown.model.state().bodies.is_empty(), "{name}");
    assert_eq!(boxes(&shown.model.state().bodies), boxes(&reference.model.state().bodies), "{name}: the design's model");
    assert_eq!(boxes(&shown.world_state().unwrap().bodies), boxes(&reference.world_state().unwrap().bodies), "{name}: assembled");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_math::det::DetMath;

    /// `doc` as a save in `model`'s session writes it: stamped with this run's kernel route,
    /// scx's (owner ruling 2026-12-09: saves stamp scx; unstamped means built on solidcore).
    fn stamped(doc: &Document, model: &solidcraft_doc::Model) -> Document {
        let mut doc = doc.clone();
        doc.kernel = solidcraft_doc::kernel_stamp::stamp(model);
        assert_eq!(doc.kernel.as_ref().map(|k| &k.route), Some(&solidcraft_kernel::route_spelling()), "a save here records scx's route");
        doc
    }

    #[test]
    fn plain_json_decal_reports_error_without_losing_image() {
        use image::ImageEncoder;
        let temporary = tempfile::tempdir().unwrap();
        let dir = temporary.path();
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png).write_image(&[200u8; 32], 4, 2, image::ExtendedColorType::Rgba8).unwrap();
        let image = dir.join("decal.png");
        std::fs::write(&image, &png).unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":40,"width":30,"height":10,"corner":[0,0,0]})).unwrap();
        s.execute("canvas.decal", &json!({"path":image,"face":[20,15,10],"width":8})).unwrap();
        for command in ["file.save_as", "file.export"] {
            let path = dir.join(format!("{command}.json"));
            let _ = std::fs::remove_file(&path);
            let before = s.doc.clone();
            let error = s.execute(command, &json!({"path":path,"format":"json"})).unwrap_err().to_string();
            assert!(error.contains("images") && error.contains(solidcraft_io::JSON_CANT_CARRY) && error.contains(".sc"), "{error}");
            assert!(!path.exists(), "a refused save must not write incomplete JSON");
            assert_eq!(s.doc, before, "a refused save must keep the design");
        }
        let path = dir.join("decal.sc");
        s.execute("file.save_as", &json!({"path":path,"format":"container"})).unwrap();
        assert!(path.is_file());
        let reopened = solidcraft_io::read_design(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(reopened.canvases[0].bytes(), png.as_slice());
        assert!(reopened.canvases[0].on_face());
    }

    /// #9449: a 3MF export carries a picture of the part as its package thumbnail.
    #[test]
    fn a_3mf_export_carries_the_design_thumbnail() {
        crate::capture::install_test_renderer();
        let mut s = Session::default();
        // Headless, as from the CLI: nothing has drawn the bodies, so their display meshes are cold.
        s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        let dir = std::env::temp_dir();
        let has_thumbnail = |s: &mut Session, name: &str| {
            let path = dir.join(format!("solidcraft-3mf-thumbnail-{}-{name}", std::process::id()));
            s.execute("file.export", &json!({"path": path})).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            std::fs::remove_file(&path).unwrap();
            bytes.windows(b"Metadata/thumbnail.png".len()).any(|entry| entry == b"Metadata/thumbnail.png")
        };
        assert!(has_thumbnail(&mut s, "part.3mf"));
        assert!(!has_thumbnail(&mut s, "part.stl"), "STL has no place for a picture");
    }

    /// #31724: an export to a folder that is not there makes the folder, by `file.export` and by
    /// the STL and OBJ commands, and writes its file; a folder that is there is left as it is.
    #[test]
    fn an_export_makes_the_folder_it_writes_into() {
        let dir = std::env::temp_dir().join(format!("solidcraft-export-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let at = |n: &str| dir.join(n).to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"})).unwrap();
        s.execute("appearance.assign", &json!({"bodies": ["Box"], "color": "#ff0000", "opacity": 1.0})).unwrap();
        let mut failed = Vec::new();
        for (cmd, path) in [
            ("file.export", at("one/two/part.step")),
            ("file.export_stl", at("three/four/part.stl")),
            ("file.export_obj", at("five/six/part.obj")),
            ("file.export", at("seven/part.glb")),
            ("file.export", at("eight/part.usda")),
            ("file.export", at("nine/part.3dm")),
        ] {
            let folder = std::path::Path::new(&path).parent().unwrap();
            assert!(!folder.exists(), "{cmd}: the folder is not there yet");
            match s.execute(cmd, &json!({"path": path})) {
                Ok(reply) if folder.is_dir() && std::path::Path::new(&path).is_file() => drop(reply),
                other => failed.push(format!("{path}: {other:?}")),
            }
        }
        assert!(failed.is_empty(), "each export makes the folder and writes the file: {failed:#?}");
        assert!(std::path::Path::new(&at("five/six/part.mtl")).is_file(), "the OBJ's material library is beside it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An agent confined to a folder still gets the folder an export needs made inside it, for the
    /// formats that check their file first (GLB, OpenUSD, Rhino), and an export to a link in a
    /// folder it cannot reach, which points at a file it can, still replaces that file and keeps
    /// the link.
    #[cfg(unix)]
    #[test]
    fn a_confined_export_makes_its_folder_and_writes_through_an_allowed_link() {
        use solidcraft_io::vfs::{PathScope, scoped};
        let base = std::env::temp_dir().join(format!("solidcraft-export-scope-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (allowed, aliases) = (base.join("allowed"), base.join("aliases"));
        std::fs::create_dir_all(&allowed).unwrap();
        std::fs::create_dir_all(&aliases).unwrap();
        let scope = PathScope::new([allowed.clone()]);
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let mut failed = Vec::new();
        scoped(Some(scope), || {
            for name in ["new/part.glb", "newer/part.usda", "newest/part.3dm", "newer_still/part.step"] {
                let path = allowed.join(name).to_string_lossy().to_string();
                match s.execute("file.export", &json!({"path": path})) {
                    Ok(_) if std::path::Path::new(&path).is_file() => {}
                    other => failed.push(format!("{name}: {other:?}")),
                }
            }
            for name in ["part.glb", "part.step"] {
                let target = allowed.join(name);
                std::fs::write(&target, b"old").unwrap();
                let link = aliases.join(name);
                std::os::unix::fs::symlink(&target, &link).unwrap();
                let path = link.to_string_lossy().to_string();
                let linked = std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink());
                match s.execute("file.export", &json!({"path": path})) {
                    Ok(_)
                        if linked
                            && std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink())
                            && std::fs::read(&target).unwrap() != b"old" => {}
                    other => failed.push(format!("{name} through a link: {other:?}")),
                }
            }
        });
        let _ = std::fs::remove_dir_all(&base);
        assert!(failed.is_empty(), "{failed:#?}");
    }

    /// A GLB or Rhino export that the folder refuses names the file once, as the other formats do.
    #[cfg(unix)]
    #[test]
    fn a_refused_glb_export_names_its_file_once() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("solidcraft-export-denied-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let mut twice = Vec::new();
        for name in ["part.glb", "part.3dm", "part.step"] {
            let path = dir.join(name).to_string_lossy().to_string();
            match s.execute("file.export", &json!({"path": path})) {
                Err(e) if e.to_string().matches(&path).count() != 1 => twice.push(format!("{name}: {e}")),
                Err(_) => {}
                // a user that may write there anyway (root): nothing to refuse
                Ok(_) => assert!(std::fs::metadata(&path).is_ok()),
            }
        }
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(twice.is_empty(), "{twice:#?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A path with no file extension says so, rather than naming the path (or the end of a folder's
    /// name) as an unsupported format; an extension that is not one still names it.
    #[test]
    fn an_export_path_without_an_extension_says_it_has_none() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let mut wrong = Vec::new();
        for path in ["part", "out/my.dir/part", "out/my.dir/", "out\\my.dir\\", "part.", "/"] {
            let err = s.execute("file.export", &json!({"path": path})).unwrap_err().to_string();
            if !err.contains(&format!("`{path}` has no file extension")) || err.contains("unsupported format") {
                wrong.push(format!("{path}: {err}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        let err = s.execute("file.export", &json!({"path": "part.xyz"})).unwrap_err().to_string();
        assert!(err.contains("unsupported format `xyz`"), "{err}");
        let err = s.execute("file.export", &json!({"path": "part", "format": "xyz"})).unwrap_err().to_string();
        assert!(err.contains("unsupported format `xyz`"), "{err}");
    }

    /// File > Revert to Saved without a dialog (#16629): the design is read again from its file,
    /// changes since the last save are gone, and a design with no file or a file that is gone is
    /// refused with the design left as it was.
    #[test]
    fn revert_saved_reads_the_design_again_from_its_file() {
        let dir = std::env::temp_dir().join(format!("solidcraft-revert-saved-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block.sc").to_string_lossy().to_string();
        let mut s = Session::default();
        let refused = s.execute("file.revert_saved", &json!({})).unwrap_err().to_string();
        assert!(refused.contains("no file"), "{refused}");
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5})).unwrap();
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        let saved = s.doc.features.len();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
        assert!(s.doc.features.len() > saved && s.is_dirty());
        let was = s.document_id.clone();
        let reply = s.execute("file.revert_saved", &json!({})).unwrap();
        assert_eq!((s.doc.features.len(), s.is_dirty(), s.path.as_deref()), (saved, false, Some(path.as_str())), "the unsaved box is gone");
        assert_eq!(reply["document_id"], json!(s.document_id), "the reply names the design as it is now: {reply}");
        assert_ne!(s.document_id, was);
        // The file goes away: refused, and the design keeps what it has.
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
        let before = s.doc.features.len();
        std::fs::remove_file(&path).unwrap();
        assert!(s.execute("file.revert_saved", &json!({})).is_err());
        assert_eq!(s.doc.features.len(), before, "a failed revert keeps the design");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn revert_saved_preserves_read_only() {
        let dir = std::env::temp_dir().join(format!("solidcraft-revert-ro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("locked.sc").to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5})).unwrap();
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("doc.open", &json!({"path": path, "read_only": true})).unwrap();
        assert!(s.read_only);
        s.execute("file.revert_saved", &json!({})).unwrap();
        assert!(s.read_only, "file.revert_saved must keep the session read-only");
        let save_err = s.execute("file.save", &json!({})).unwrap_err().to_string();
        assert!(save_err.contains("read-only"), "{save_err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_all_saves_dirty_saved_session_and_skips_untitled_read_only_and_changed() {
        let dir = std::env::temp_dir().join(format!("solidcraft-save-all-cmd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("part.sc").to_string_lossy().to_string();

        // Clean untitled session: nothing saved, nothing skipped.
        let mut s = Session::default();
        let reply = s.execute("file.save_all", &json!({})).unwrap();
        assert_eq!((reply["saved_count"].as_u64(), reply["skipped_count"].as_u64()), (Some(0), Some(0)));

        // Dirty untitled session: skipped as untitled.
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let reply = s.execute("file.save_all", &json!({})).unwrap();
        assert_eq!(reply["saved_count"], 0);
        assert_eq!(reply["skipped_count"], 1);
        assert_eq!(reply["skipped"][0]["reason"], "untitled");

        // Saved, then modified: save_all writes it and leaves it clean.
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        s.execute("solid.sphere", &json!({"diameter": 5})).unwrap();
        assert!(s.is_dirty());
        let reply = s.execute("file.save_all", &json!({})).unwrap();
        assert_eq!((reply["saved_count"].as_u64(), reply["skipped_count"].as_u64()), (Some(1), Some(0)));
        assert!(!s.is_dirty());
        assert_eq!(solidcraft_io::read_design(&std::fs::read(&path).unwrap()).unwrap().features.len(), 2);

        // Read-only session: skipped cleanly.
        s.read_only = true;
        s.execute("solid.sphere", &json!({"diameter": 3})).unwrap();
        let reply = s.execute("file.save_all", &json!({})).unwrap();
        assert_eq!(reply["saved_count"], 0);
        assert_eq!(reply["skipped"][0]["reason"], "read_only");
        assert!(s.is_dirty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A save into a folder that was deleted since the design was saved names the folder, not
    /// just the operating-system error (#33816).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_save_into_a_deleted_folder_names_the_folder() {
        let dir = std::env::temp_dir().join(format!("solidcraft-save-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("part.sc").to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let error = s.execute("file.save", &json!({})).unwrap_err().to_string();
        assert!(error.contains("no longer exists"), "{error}");
    }

    /// A host's save (a browser's) into one of the host's own folders is prepared: the folder is not
    /// looked for on this disk, where the same path is still refused (#33816).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_host_save_does_not_look_for_its_folder_on_this_disk() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let params = json!({"path": "/solidcraft-host-only/abc123/part.sc"});
        let (_, bytes) = s.scratch().prepare_host_save("file.save_as", &params).unwrap();
        assert!(!bytes.is_empty());
        let error = s.execute("file.save_as", &params).unwrap_err().to_string();
        assert!(error.contains("/solidcraft-host-only/abc123 no longer exists"), "{error}");
    }

    /// A design path that is a link into a deleted folder names that folder too, and a folder
    /// that exists is no reason to refuse (#33816).
    #[cfg(unix)]
    #[test]
    fn a_save_through_a_link_into_a_deleted_folder_names_the_target_folder() {
        let dir = std::env::temp_dir().join(format!("solidcraft-save-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("kept")).unwrap();
        let link = dir.join("kept/part.sc");
        std::os::unix::fs::symlink(dir.join("gone/part.sc"), &link).unwrap();
        let folder = missing_save_folder(&link.to_string_lossy());
        assert_eq!(folder.as_deref(), dir.join("gone").to_str());
        assert_eq!(missing_save_folder(&dir.join("kept/other.sc").to_string_lossy()), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An agent that opened a board can read the models of KiCad's 3D library, which lie outside
    /// its folders, and nothing else outside them: not another file type in the library, not a
    /// library file reached through `..`, not a model in a folder the machine does not name.
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[test]
    fn an_agent_reads_the_models_of_kicads_library_beside_the_board_it_opened() {
        use solidcraft_io::vfs::{PathScope, scoped};
        let base = std::env::temp_dir().join(format!("solidcraft-kicad-library-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (project, library, elsewhere) = (base.join("project"), base.join("kicad").join("3dmodels"), base.join("elsewhere"));
        for dir in [&project, &library, &elsewhere] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let wrl = b"#VRML V2.0 utf8\nShape { geometry Box { size 2 2 2 } }";
        std::fs::write(library.join("part.wrl"), wrl).unwrap();
        std::fs::write(library.join("notes.txt"), b"not a model").unwrap();
        std::fs::write(elsewhere.join("part.wrl"), wrl).unwrap();
        std::fs::write(base.join("secret.wrl"), wrl).unwrap();
        let board = project.join("board.kicad_pcb");
        let write_board = |model: &str| {
            std::fs::write(
                &board,
                format!(
                    "(kicad_pcb (general (thickness 1.6))\n  (gr_rect (start 0 0) (end 20 10) (layer \"Edge.Cuts\"))\n  (footprint \"part\" (at 5 5) (layer \"F.Cu\") (property \"Reference\" \"U1\")\n    (model \"{model}\")))"
                ),
            )
            .unwrap();
        };
        let paths = KicadPaths { configured: vec![("KICAD9_3DMODEL_DIR".into(), library.to_string_lossy().into_owned())], ..Default::default() };
        let open = |model: &str| {
            write_board(model);
            let scope = PathScope::new([]).with_design_file(&board.to_string_lossy());
            let mut s = Session::default();
            let reply = scoped(Some(scope), || {
                add_kicad_with(&mut s, &board.to_string_lossy(), None, &solidcraft_io::KicadOptions::default(), false, &paths).unwrap()
            });
            reply["warnings"].as_array().cloned().unwrap_or_default().iter().filter_map(|w| w.as_str().map(str::to_owned)).collect::<Vec<_>>()
        };
        // The library's model comes in, with no warning.
        let warnings = open("${KICAD9_3DMODEL_DIR}/part.wrl");
        assert!(warnings.iter().all(|w| !w.contains("part.wrl")), "{warnings:?}");
        // A file that is not a model, a way out of the library, and a folder nothing names are refused.
        let outside = elsewhere.join("part.wrl").to_string_lossy().into_owned();
        for (model, why) in [
            ("${KICAD9_3DMODEL_DIR}/notes.txt", "unsupported 3D model format"),
            ("${KICAD9_3DMODEL_DIR}/../../secret.wrl", "outside the folders this agent may use"),
            (outside.as_str(), "outside the folders this agent may use"),
        ] {
            let warnings = open(model);
            assert!(warnings.iter().any(|w| w.contains(why)), "{model}: {warnings:?}");
            if why.starts_with("outside") {
                assert!(warnings.iter().any(|w| w.contains("--allow-path <folder>")), "the refusal names how to allow it: {warnings:?}");
            }
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A model path may use the project's own `text_variables`, whose values may name further
    /// variables (`${KIPRJMOD}/..` is the usual one).
    #[test]
    fn a_models_path_may_use_the_projects_text_variables() {
        let base = std::env::temp_dir().join(format!("solidcraft-kicad-project-vars-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (project, library) = (base.join("hw").join("board"), base.join("hw").join("lib"));
        for dir in [&project, &library] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(
            library.join("part.wrl"),
            b"#VRML V2.0 utf8
Shape { geometry Box { size 2 2 2 } }",
        )
        .unwrap();
        let board = project.join("board.kicad_pcb");
        std::fs::write(
            &board,
            "(kicad_pcb (general (thickness 1.6))
  (gr_rect (start 0 0) (end 20 10) (layer \"Edge.Cuts\"))
  (footprint \"part\" (at 5 5) (layer \"F.Cu\") (property \"Reference\" \"U1\")
    (model \"${SC_TEST_PROJECT_LIB}/part.wrl\")))",
        )
        .unwrap();
        std::fs::write(base.join("hw").join("board").join("board.kicad_pro"), r#"{"text_variables": {"SC_TEST_PROJECT_LIB": "${KIPRJMOD}/../lib"}}"#)
            .unwrap();
        let mut s = Session::default();
        let options = solidcraft_io::KicadOptions::default();
        let reply = add_kicad_with(&mut s, &board.to_string_lossy(), None, &options, false, &KicadPaths::default()).unwrap();
        let warnings = reply["warnings"].to_string();
        assert!(!warnings.contains("part.wrl") && !warnings.contains("SC_TEST_PROJECT_LIB"), "{warnings}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The project is looked for beside a board written in capitals too: a case-sensitive
    /// filesystem has `BOARD.KICAD_PRO` there, not `BOARD.kicad_pro` (#26309).
    #[test]
    fn an_uppercase_project_supplies_its_variables_to_its_board() {
        let base = std::env::temp_dir().join(format!("solidcraft-kicad-upper-project-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (project, library) = (base.join("hw"), base.join("hw").join("lib"));
        for dir in [&project, &library] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(library.join("part.wrl"), b"#VRML V2.0 utf8\nShape { geometry Box { size 2 2 2 } }").unwrap();
        let board = project.join("BOARD.KICAD_PCB");
        std::fs::write(
            &board,
            "(kicad_pcb (general (thickness 1.6))
  (gr_rect (start 0 0) (end 20 10) (layer \"Edge.Cuts\"))
  (footprint \"part\" (at 5 5) (layer \"F.Cu\") (property \"Reference\" \"U1\")
    (model \"${SC_TEST_UPPER_LIB}/part.wrl\")))",
        )
        .unwrap();
        std::fs::write(project.join("BOARD.KICAD_PRO"), r#"{"text_variables": {"SC_TEST_UPPER_LIB": "${KIPRJMOD}/lib"}}"#).unwrap();
        let mut s = Session::default();
        let options = solidcraft_io::KicadOptions::default();
        let reply = add_kicad_with(&mut s, &board.to_string_lossy(), None, &options, false, &KicadPaths::default()).unwrap();
        let warnings = reply["warnings"].to_string();
        assert!(!warnings.contains("part.wrl") && !warnings.contains("SC_TEST_UPPER_LIB"), "{warnings}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The shell beats the project and the project beats KiCad's own table; variables that name
    /// each other, without end or many times over, are an error; a damaged project defines none.
    #[test]
    fn project_variables_have_their_precedence_and_their_limits() {
        let vars = |list: &[(&str, &str)]| list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        let paths = KicadPaths {
            project: vars(&[
                ("PATH", "project"),
                ("SC_TEST_BOTH", "project"),
                ("A", "${B}"),
                ("B", "${A}"),
                ("SELF", "${SELF}"),
                ("WIDE", "${W1}${W1}${W1}${W1}${W1}${W1}${W1}${W1}"),
                ("W1", "${W2}${W2}${W2}${W2}${W2}${W2}${W2}${W2}"),
                ("W2", "x"),
            ]),
            configured: vars(&[("SC_TEST_BOTH", "configured")]),
            library: None,
        };
        assert_eq!(paths.get("PATH"), std::env::var("PATH").ok());
        assert_eq!(paths.get("SC_TEST_BOTH").as_deref(), Some("project"));
        for model in ["${A}/part.wrl", "${SELF}/part.wrl", "${WIDE}/part.wrl"] {
            assert!(paths.resolve(model, std::path::Path::new("board")).is_err(), "{model}");
        }
        assert!(kicad_project_variables_of(b"{not json").is_empty());
        assert!(kicad_project_variables_of(br#"{"text_variables": [1]}"#).is_empty());
        // The text after the last variable counts too, and a name or a value too long for a path
        // defines nothing.
        let long = "x".repeat(MAX_KICAD_VARIABLE_BYTES + 1);
        assert!(paths.resolve(&format!("${{W2}}/{long}.wrl"), std::path::Path::new("board")).is_err());
        let project = json!({"text_variables": {"LONG": &long, &long: "folder", "SHORT": "folder"}}).to_string();
        assert_eq!(kicad_project_variables_of(project.as_bytes()), vars(&[("SHORT", "folder")]));
    }

    /// A warning does not repeat a whole variable name, however long the project made it: every
    /// model that names the variable has such a warning.
    #[test]
    fn a_long_variable_name_does_not_make_the_warnings_grow() {
        let base = std::env::temp_dir().join(format!("solidcraft-kicad-long-variable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let board = base.join("board.kicad_pcb");
        std::fs::write(
            &board,
            "(kicad_pcb (general (thickness 1.6)) (gr_rect (start 0 0) (end 20 10) (layer \"Edge.Cuts\"))
  (footprint \"part\" (at 5 5) (layer \"F.Cu\") (property \"Reference\" \"U1\") (model \"${SC_TEST_LONG}/part.wrl\")))",
        )
        .unwrap();
        // One name the project's reader drops, and one just short enough for it to keep.
        for length in [1 << 20, 4000] {
            let project = json!({"text_variables": {"SC_TEST_LONG": format!("${{{}}}", "x".repeat(length))}});
            std::fs::write(base.join("board.kicad_pro"), project.to_string()).unwrap();
            let options = solidcraft_io::KicadOptions::default();
            let reply = add_kicad_with(&mut Session::default(), &board.to_string_lossy(), None, &options, false, &KicadPaths::default()).unwrap();
            let warnings = reply["warnings"].to_string();
            assert!(warnings.contains("unresolved environment variable"), "{}", &warnings[..warnings.len().min(500)]);
            assert!(warnings.len() < 2000, "{} bytes of warnings", warnings.len());
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The KiCad options of `doc.open`'s schema are the ones the format table offers for a board.
    #[test]
    fn the_open_schema_names_the_kicad_options_the_format_table_does() {
        use solidcraft_io::formats;
        let mut table: Vec<&str> = formats::FORMATS
            .iter()
            .filter_map(|f| f.import.as_ref())
            .filter(|i| matches!(i.target, formats::ImportTarget::Kicad))
            .flat_map(|i| i.options.iter().map(|o| o.param))
            .collect();
        let mut schema: Vec<&str> = crate::schema::file::KICAD_OPEN_OPTIONS.to_vec();
        table.sort_unstable();
        schema.sort_unstable();
        assert_eq!(schema, table);
        let properties = crate::schema::file::kicad_open_properties();
        assert!(schema.iter().all(|name| properties.contains_key(*name)));
    }

    /// Three-digit hex colours expand one digit per channel, as CSS does: `#fff` is white.
    #[test]
    fn a_three_digit_colour_expands_each_digit() {
        assert_eq!(parse_kicad_color(&json!("#fff")), Some([255, 255, 255]));
        assert_eq!(parse_kicad_color(&json!("#1a9")), Some([17, 170, 153]));
        assert_eq!(parse_kicad_color(&json!("#123456")), Some([0x12, 0x34, 0x56]));
        assert_eq!(parse_kicad_color(&json!([1, 2, 3])), Some([1, 2, 3]));
        assert_eq!(parse_kicad_color(&json!("#12")), None);
    }

    /// While the profiler records, a STEP import's reply carries its own profile: the import's
    /// stages and the kernel's calls, as diagnostics.profile reports them.
    #[test]
    fn a_step_import_reports_its_profile_while_the_profiler_records() {
        let _serial = crate::schema::diagnostics::PROFILE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = std::env::temp_dir().join(format!("solidcraft-import-profile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block.step").to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5})).unwrap();
        s.execute("file.export", &json!({"path": path})).unwrap();
        // The first read of the file (a second one finds it in the import cache).
        solidcraft_profile::set_enabled(true);
        let out = Session::default().execute("file.insert_step", &json!({"path": path})).unwrap();
        solidcraft_profile::set_enabled(false);
        let plain = Session::default().execute("file.insert_step", &json!({"path": path})).unwrap();
        assert!(plain.get("profile").is_none(), "nothing recorded, nothing reported: {plain}");
        let p = &out["profile"];
        let rows = p["rows"].as_array().unwrap();
        let has = |cat: &str| rows.iter().any(|r| r["category"] == cat);
        // The old kernel's own calls had a category of their own; scx's are timed as `kernel` work.
        assert!(has("import"), "{p}");
        assert!(p["by_category"].as_array().is_some_and(|c| !c.is_empty()) && p["wall_ms"].as_f64().is_some_and(|w| w > 0.0), "{p}");
    }

    /// Renaming the open design's file updates its path and, when the name came from the file,
    /// the design name the tab shows (#11375).
    #[test]
    fn follow_file_rename_updates_path_and_borrowed_design_name() {
        let mut s = Session::default();
        s.doc_mut().name = "Plate".into();
        s.path = Some("opfs://Plate.solidcraft".into());
        s.user_named = false;
        s.follow_file_rename("opfs://Plate.solidcraft", "opfs://Bracket.solidcraft");
        assert_eq!(s.path.as_deref(), Some("opfs://Bracket.solidcraft"));
        assert_eq!(s.doc.name, "Bracket");

        let mut kept = Session::default();
        kept.doc_mut().name = "My part".into();
        kept.path = Some("opfs://Plate.solidcraft".into());
        kept.user_named = true;
        kept.follow_file_rename("opfs://Plate.solidcraft", "opfs://Bracket.solidcraft");
        assert_eq!(kept.path.as_deref(), Some("opfs://Bracket.solidcraft"));
        assert_eq!(kept.doc.name, "My part");

        let mut other = Session::default();
        other.doc_mut().name = "Other".into();
        other.path = Some("opfs://Other.solidcraft".into());
        other.follow_file_rename("opfs://Plate.solidcraft", "opfs://Bracket.solidcraft");
        assert_eq!(other.path.as_deref(), Some("opfs://Other.solidcraft"));
        assert_eq!(other.doc.name, "Other");
    }

    /// Stop after the writer has put bytes on disk, before it replaces the old STEP file (#30930).
    #[test]
    fn cancelling_a_step_export_during_the_write_preserves_the_previous_file() {
        use solidcraft_kernel::watch::{Watch, watching};
        use std::sync::atomic::{AtomicBool, Ordering};

        struct CancelOnWrite(AtomicBool);
        impl Watch for CancelOnWrite {
            fn cancelled(&self) -> bool {
                self.0.load(Ordering::Relaxed)
            }
            fn progress(&self, stage: &'static str, done: usize, _total: usize) {
                if stage == "writing" && done > 0 {
                    self.0.store(true, Ordering::Relaxed);
                }
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plate.step");
        std::fs::write(&path, b"previous export").unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 10})).unwrap();
        let watch = std::sync::Arc::new(CancelOnWrite(AtomicBool::new(false)));
        let result = watching(watch, || s.execute("file.export", &json!({"path": path})));
        assert!(matches!(result, Err(EngineError::Cancelled(_))), "{result:?}");
        assert_eq!(std::fs::read(&path).unwrap(), b"previous export");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "no temporary file remains");
    }

    /// #28873: the same three solids can be one part or three independently selectable parts.
    #[test]
    fn step_products_split_all_or_selected_bodies_and_keep_their_geometry_and_colour() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("parts.step");
        let mut s = Session::default();
        let boxes = [("Alpha", 0.0), ("Beta", 20.0), ("Gamma", 40.0)];
        for (name, x) in boxes {
            s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": name})).unwrap();
        }
        s.execute("appearance.assign", &json!({"bodies": ["Gamma"], "color": "#ff0000"})).unwrap();
        let all = json!({"path": path});
        let some = json!({"path": path, "bodies": ["Alpha", "Gamma"]});
        let selected = [boxes[0], boxes[2]];
        for (mut params, expected) in [(all, &boxes[..]), (some, &selected[..])] {
            let count = expected.len();
            s.execute("file.export_step", &params).unwrap();
            let flat = std::fs::read_to_string(&path).unwrap();
            assert_eq!(flat.matches("PRODUCT(").count(), 1);
            assert_eq!(flat.matches("MANIFOLD_SOLID_BREP(").count(), count);
            assert!(!flat.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE("));

            params["structure"] = json!("products");
            params["stamp"] = json!(true);
            let reply = s.execute("file.export_step", &params).unwrap();
            let hash = reply["stamp"]["design_hash"].as_str().unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(text.contains(&format!("'solidcraft:design-hash={hash}'")));
            assert_eq!(text.matches("PRODUCT(").count(), count + 1);
            assert_eq!(text.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE(").count(), count);
            let imported = solidcraft_kernel::step_import(&text).unwrap();
            assert_eq!(imported.tree.len(), 1);
            let root = &imported.tree[0];
            assert_eq!(root.name, "parts");
            assert!(root.bodies.is_empty());
            assert_eq!(root.children.len(), count);
            assert_eq!(imported.bodies.len(), count);
            for &(name, x) in expected {
                let child = root.children.iter().find(|c| c.name == name).unwrap();
                assert_eq!(child.bodies.len(), 1);
                let body = &imported.bodies[child.bodies[0]];
                assert_eq!(body.name, name);
                let measure = solidcraft_kernel::measure(&body.body).unwrap();
                assert!((measure.bbox.min.x - x).abs() < 1e-6);
                assert!((measure.volume - 1000.0).abs() < 1e-6);
                if name == "Gamma" {
                    assert_eq!(body.color, Some([1.0, 0.0, 0.0]));
                }
            }
        }
    }

    #[test]
    fn step_products_use_the_placed_body_beside_a_root_body() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("placed.step");
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"})).unwrap();
        let arm = s.execute("component.create", &json!({"name": "Arm", "grounded": false})).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 4, "height": 4, "corner": [20, 0, 0], "body_name": "Pin"})).unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence": arm["occurrence"], "translate": [0, 50, 0]})).unwrap();
        s.execute("file.export_step", &json!({"path": path, "structure": "products"})).unwrap();
        let imported = solidcraft_kernel::step_import(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let root = &imported.tree[0];
        assert_eq!(root.children.len(), 2);
        let pin = root.children.iter().find(|c| c.name == "Pin").unwrap();
        let measure = solidcraft_kernel::measure(&imported.bodies[pin.bodies[0]].body).unwrap();
        assert!((measure.bbox.min.y - 50.0).abs() < 1e-6);
    }

    #[test]
    fn step_products_refuse_unknown_structure_and_flat_options_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("parts.step");
        std::fs::write(&path, b"previous export").unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Part"})).unwrap();
        for mut params in [
            json!({"structure": "unknown"}),
            json!({"structure": true}),
            json!({"structure": "products", "pmi": true}),
            json!({"structure": "products", "persistent_face_names": true}),
            json!({"structure": "products", "named_selections": true}),
            json!({"structure": "products", "face_names": {"Part": {"F2:top": "inlet"}}}),
            json!({"structure": "products", "instance_suffix": false}),
        ] {
            params["path"] = json!(path);
            let error = s.execute("file.export_step", &params).unwrap_err().to_string();
            assert!(error.contains("structure"), "{params}: {error}");
            assert_eq!(std::fs::read(&path).unwrap(), b"previous export");
        }
    }

    #[test]
    fn step_exports_shared_face_labels_and_refuses_missing_references_before_writing() {
        let path = std::env::temp_dir().join(format!("solidcraft-named-faces-{}.step", std::process::id()));
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30, "body_name": "Air"})).unwrap();
        let faces = s.execute("model.faces", &json!({"body": "Air"})).unwrap();
        let first = faces["faces"][0]["name"].as_str().unwrap();
        let second = faces["faces"][1]["name"].as_str().unwrap();
        s.execute("file.export_step", &json!({"path":path, "face_names":{"Air":{(first):"outer",(second):"outer"}}})).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("ADVANCED_FACE('outer',").count(), 2);
        assert_eq!(text.matches("ADVANCED_FACE('',").count(), 4);
        for (reference, label, expected) in [("missing", "wall", "missing"), (first, "wall\n", "invalid name")] {
            let error = s.execute("file.export_step", &json!({"path":path,"face_names":{"Air":{(reference):label}}})).unwrap_err();
            assert!(error.to_string().contains(expected));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn step_named_selections_resolve_saved_faces_and_refuse_conflicts_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("air.step");
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":14,"width":14,"height":8,"body_name":"Air"})).unwrap();
        let face = json!({"type":"face","body":"Air","index":0});
        let body = json!({"type":"body","name":"Air"});
        s.execute("named_selection.save", &json!({"name":"outer","items":[face,{"type":"face","body":"Air","index":1}]})).unwrap();
        s.execute("named_selection.save", &json!({"name":"mixed","items":[face,body]})).unwrap();
        s.execute("select.set", &json!({"items":[body]})).unwrap();
        let selection = s.selection.clone();
        // A saved index can refer to a different face after an edit. The name still resolves.
        s.doc_mut().named_selections[0].items[0]["index"] = json!(1);
        let params = json!({"path":path,"named_selections":true});
        s.execute("file.export_step", &params).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("ADVANCED_FACE('outer',").count(), 2);
        assert_eq!(text.matches("ADVANCED_FACE('',").count(), 4);
        assert_eq!(s.selection, selection);

        let reference = s.doc.named_selections[0].items[0]["name"].as_str().unwrap();
        let manual = json!({"path":path,"named_selections":true,"face_names":{"Air":{(reference):"wall"}}});
        let error = s.execute("file.export_step", &manual).unwrap_err().to_string();
        assert!(error.contains("wall") && error.contains("outer"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);

        s.execute("named_selection.save", &json!({"name":"inlet","items":[face]})).unwrap();
        let error = s.execute("file.export_step", &params).unwrap_err().to_string();
        assert!(error.contains("inlet") && error.contains("outer"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        s.doc_mut().named_selections[0].items[0]["gone"] = json!(true);
        let error = s.execute("file.export_step", &params).unwrap_err().to_string();
        assert!(error.contains("missing") && error.contains("outer"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn step_named_selections_export_placed_bodies_flat_and_respect_the_body_filter() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("parts.step");
        let mut s = Session::default();
        for x in [0, 20] {
            s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new_component"})).unwrap();
        }
        let bodies: Vec<_> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(bodies.len(), 2);
        let faces: Vec<_> = bodies.iter().map(|body| json!({"type":"face","body":body,"index":0})).collect();
        s.execute("named_selection.save", &json!({"name":"ends","items":faces})).unwrap();
        s.execute("file.export_step", &json!({"path":path,"structure":"products","named_selections":false})).unwrap();
        let products = std::fs::read_to_string(&path).unwrap();
        assert_eq!(products.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE(").count(), 2);
        assert!(!products.contains("ADVANCED_FACE('ends',"));
        for (filter, count) in [(json!([]), 2), (json!([bodies[0]]), 1)] {
            s.execute("file.export_step", &json!({"path":path,"named_selections":true,"bodies":filter})).unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            assert_eq!(text.matches("ADVANCED_FACE('ends',").count(), count);
            assert_eq!(text.matches("ADVANCED_FACE('',").count(), 5 * count);
        }
    }

    /// `persistent_face_names` names every face of a STEP export by its persistent name, the one
    /// `model.faces` lists, and a name `face_names` gives a face wins on that face (#25618). A box
    /// with one rounded edge has 6 + 1 faces, so the file holds 7 faces, each named once.
    #[test]
    fn step_export_names_every_face_by_its_persistent_name_and_a_given_name_wins() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rounded.step");
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30, "corner": [0, 0, 0], "body_name": "Air"})).unwrap();
        s.execute("solid.fillet", &json!({"edges": [[0, 0, 15]], "radius": 2})).unwrap();
        let faces = s.execute("model.faces", &json!({"body": "Air"})).unwrap();
        let names: Vec<String> = faces["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names.len(), 7, "{names:?}");
        assert_eq!(names.iter().collect::<std::collections::BTreeSet<_>>().len(), 7, "each face has its own name: {names:?}");
        let named = |text: &str, name: &str| text.matches(&format!("ADVANCED_FACE('{name}',")).count();

        s.execute("file.export_step", &json!({"path": path, "persistent_face_names": true})).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("ADVANCED_FACE(").count(), 7);
        for name in &names {
            assert_eq!(named(&text, name), 1, "{name}");
        }

        let inlet = &names[0];
        s.execute("file.export_step", &json!({"path": path, "persistent_face_names": true, "face_names": {"Air": {(inlet.as_str()): "inlet"}}}))
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("ADVANCED_FACE(").count(), 7);
        assert_eq!(named(&text, "inlet"), 1);
        assert_eq!(named(&text, inlet), 0);
        for name in &names[1..] {
            assert_eq!(named(&text, name), 1, "{name}");
        }

        // `stamp` applies to the file with named faces too: the same faces, and the stamp.
        let reply = s.execute("file.export_step", &json!({"path": path, "persistent_face_names": true, "stamp": true})).unwrap();
        let hash = reply["stamp"]["design_hash"].as_str().unwrap_or_else(|| panic!("{reply}"));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(&format!("'solidcraft:design-hash={hash}'")), "{text}");
        assert_eq!(text.matches("ADVANCED_FACE(").count(), 7);
        for name in &names {
            assert_eq!(named(&text, name), 1, "{name}");
        }

        // And to the file with PMI (`pmi`), which takes its own path: the same faces, named.
        let reply = s.execute("file.export_step", &json!({"path": path, "persistent_face_names": true, "pmi": true})).unwrap();
        assert!(reply["pmi"].is_object(), "{reply}");
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("ADVANCED_FACE(").count(), 7);
        for name in &names {
            assert_eq!(named(&text, name), 1, "{name}");
        }
    }

    /// A design whose one body came from a STEP file holds it in a component, yet exports its
    /// named faces without `bodies`, as a built body does (#25618). With two such bodies the
    /// export would be an assembly: the refusal says to list the placed bodies, and names them.
    #[test]
    fn step_export_names_the_faces_of_one_imported_body_without_bodies() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("part.step");
        let out = dir.path().join("named.step");
        let mut maker = Session::default();
        maker.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30, "body_name": "Part"})).unwrap();
        maker.execute("file.export_step", &json!({"path": part})).unwrap();

        let mut s = Session::default();
        s.execute("file.insert_step", &json!({"path": part})).unwrap();
        assert!(!s.doc.occurrences.is_empty(), "the import is a component");
        let body = s.model.state().bodies[0].name.clone();
        let faces = s.execute("model.faces", &json!({"body": body})).unwrap();
        let names: Vec<String> = faces["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names.len(), 6, "{names:?}");
        s.execute("file.export_step", &json!({"path": out, "persistent_face_names": true})).unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        assert_eq!(text.matches("ADVANCED_FACE(").count(), 6);
        for name in &names {
            assert_eq!(text.matches(&format!("ADVANCED_FACE('{name}',")).count(), 1, "{name}");
        }
        std::fs::remove_file(&out).unwrap();
        s.execute("file.export_step", &json!({"path": out, "face_names": {(body.as_str()): {(names[0].as_str()): "outer"}}})).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap().matches("ADVANCED_FACE('outer',").count(), 1);

        std::fs::remove_file(&out).unwrap();
        s.execute("file.insert_step", &json!({"path": part})).unwrap();
        let placed: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(placed.len(), 2, "{placed:?}");
        let error = s.execute("file.export_step", &json!({"path": out, "persistent_face_names": true})).unwrap_err().to_string();
        assert!(error.contains("list the placed bodies"), "{error}");
        for name in &placed {
            assert!(error.contains(&format!("`{name}`")), "{error}");
        }
        assert!(!out.exists(), "nothing is written");
        s.execute("file.export_step", &json!({"path": out, "persistent_face_names": true, "bodies": placed})).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap().matches("ADVANCED_FACE(").count(), 12);
    }

    /// A STEP export follows the design's Certify Geometry. Off (the default), the round of a
    /// spline-sided extrusion, built by sampling and marked unchecked, is written as built: no
    /// export asks for a proof (`file.export`, `file.export_step`, and with `face_names`), and the
    /// faces stay unchecked for a check on request to prove. On, the export proves the bodies it
    /// writes before writing them.
    #[test]
    fn step_export_proves_the_bodies_only_with_certify_geometry_on() {
        let script = [
            ("sketch.create", json!({"plane": "XY"})),
            ("sketch.line", json!({"points": [[0, 0], [60, 0]]})),
            ("sketch.line", json!({"points": [[60, 0], [60, 20]]})),
            ("sketch.spline.fit_point", json!({"points": [[60, 20], [45, 30], [30, 20], [15, 10], [0, 20]]})),
            ("sketch.line", json!({"points": [[0, 20], [0, 0]]})),
            ("sketch.finish", json!({})),
            // (a 0.3 degree taper: the wall is not pushed straight out of the top, so its round is
            // traced and follows the setting; a straight wall's round is built in closed form and
            // proved in every rigor, which leaves nothing to mark)
            ("solid.extrude", json!({"distance": 20, "body_name": "S", "taper": 0.3})),
            // (the picked edge alone, at the middle of the spline's second piece: the taper's top
            // edge is split at the fit points, and the chain round the outline is a different case)
            ("solid.fillet", json!({"edges": [[40.26, 28.78, 20]], "radius": 2, "tangent_chain": false})),
        ];
        let marked = |s: &Session| s.model.state().bodies.iter().map(|b| b.body.unchecked_faces().len()).sum::<usize>();
        solidcraft_kernel::rigor::following_designs(|| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("rounded.step");
            let mut s = Session::default();
            for (c, p) in &script {
                s.execute(c, p).unwrap();
            }
            assert!(!s.doc.certify_geometry, "a new design: off");
            let unchecked = marked(&s);
            // Test change (decision 8): this read "scx proves every face it builds", from a stub
            // that marked no face. Built off, scx defers the round's refinement-only proofs
            // (`Proofs::Sample`, decision 35) and its records say so: the round's faces are marked, as the doc
            // comment above has it.
            assert!(unchecked > 0, "built off, the round is marked");
            let face = s.execute("model.faces", &json!({"body": "S"})).unwrap()["faces"][0]["name"].as_str().unwrap().to_string();
            let exports = [
                ("file.export", json!({"path": path})),
                ("file.export_step", json!({"path": path})),
                ("file.export_step", json!({"path": path, "face_names": {"S": {(face.as_str()): "end"}}})),
            ];
            let proofs = |s: &mut Session, cmd: &str, p: &Value| {
                let before = EXPORT_PROOFS.with(std::cell::Cell::get);
                let _ = std::fs::remove_file(&path);
                let reply = s.execute(cmd, p).unwrap();
                assert!(path.is_file(), "{cmd} writes the file: {reply}");
                EXPORT_PROOFS.with(std::cell::Cell::get) - before
            };
            for (cmd, p) in &exports {
                assert_eq!(proofs(&mut s, cmd, p), 0, "Certify Geometry off: {cmd} {p} writes the bodies as built, proving nothing");
            }
            assert_eq!(marked(&s), unchecked, "the faces stay unchecked for a check on request");
            s.execute("document.certify_geometry", &json!({"on": true})).unwrap();
            for (cmd, p) in &exports {
                assert_eq!(proofs(&mut s, cmd, p), 1, "Certify Geometry on: {cmd} {p} proves the one body first");
            }
        });
    }

    /// Behaviour decision 42: proved meshes are made only for a certified export. With
    /// "Certify geometry" off, each mesh export (STL, 3MF, OBJ, GLB, and `file.export` and
    /// `file.save_mesh` to them) meshes the body as it was built, under `Proofs::Sample`, and
    /// makes no proved plan; with it on, each is meshed proved.
    #[test]
    fn mesh_exports_are_proved_only_with_certify_geometry_on() {
        solidcraft_kernel::rigor::following_designs(|| {
            let dir = tempfile::tempdir().unwrap();
            let mut s = Session::default();
            s.execute("solid.cylinder", &json!({"radius": 8, "height": 20, "body_name": "Pin"})).unwrap();
            assert!(!s.doc.certify_geometry, "a new design: off");
            let exports = [
                ("file.export_stl", json!({"path": dir.path().join("pin.stl")})),
                ("file.export_3mf", json!({"path": dir.path().join("pin.3mf")})),
                ("file.export_obj", json!({"path": dir.path().join("pin.obj")})),
                ("file.export", json!({"path": dir.path().join("pin.glb")})),
                ("file.export", json!({"path": dir.path().join("again.stl")})),
                ("file.save_mesh", json!({"path": dir.path().join("saved.stl")})),
            ];
            let made = |s: &Session| s.model.state().body("Pin").map(|b| b.body.display_plans_made()).unwrap();
            for certify in [false, true] {
                if certify {
                    s.execute("document.certify_geometry", &json!({"on": true})).unwrap();
                }
                for (cmd, p) in &exports {
                    let before = made(&s);
                    s.execute(cmd, p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"));
                    let after = made(&s);
                    let (proved, sampled) = (after.0 - before.0, after.1 - before.1);
                    if certify {
                        assert!(proved > 0, "Certify Geometry on: {cmd} {p} meshes proved");
                    } else {
                        assert_eq!(proved, 0, "Certify Geometry off: {cmd} {p} makes no proved plan");
                        assert!(sampled > 0, "Certify Geometry off: {cmd} {p} meshes the body as built");
                    }
                }
            }
        });
    }

    /// A mesh body has no B-rep faces to cross: with one in the design, a check on request
    /// (`diagnostics.validation` with `prove`) and a STEP export with Certify Geometry on both
    /// still answer, finding no crossing for it, as they did before the crossing test.
    #[test]
    fn a_mesh_body_is_skipped_by_the_crossing_check_on_request_and_on_export() {
        let dir = tempfile::tempdir().unwrap();
        let stl = dir.path().join("cube.stl");
        let mut part = Session::default();
        part.execute("solid.box", &json!({"length": 6, "width": 6, "height": 6, "corner": [20, 0, 0], "body_name": "Cube"})).unwrap();
        part.execute("file.export", &json!({"path": stl})).unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "B"})).unwrap();
        s.execute("file.insert_mesh", &json!({"path": stl})).unwrap();
        let meshes = s.model.state().bodies.iter().filter(|b| b.body.is_mesh()).count();
        assert_eq!(meshes, 1, "the cube is a mesh body");
        let checked = s.execute("diagnostics.validation", &json!({"prove": true})).unwrap();
        assert_eq!(checked["crossings"], json!([]), "{checked}");
        s.execute("document.certify_geometry", &json!({"on": true})).unwrap();
        let out = dir.path().join("design.step");
        let reply = s.execute("file.export", &json!({"path": out})).unwrap();
        assert!(out.is_file(), "the export writes the file: {reply}");
        assert!(!reply.to_string().contains("could not be checked"), "{reply}");
    }

    /// `solids: face` writes one named ASCII STL solid per B-rep face, named by the face's
    /// persistent name, from the triangles the plain export writes; the default is unchanged.
    #[test]
    fn stl_with_one_solid_per_face_names_each_face_and_keeps_the_triangles() {
        let dir = std::env::temp_dir().join(format!("solidcraft-stl-faces-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let at = |n: &str| dir.join(n).to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30, "body_name": "B"})).unwrap();
        let faces = s.execute("model.faces", &json!({"body": "B"})).unwrap();
        let mut want: Vec<String> = faces["faces"].as_array().unwrap().iter().filter_map(|f| f["name"].as_str().map(str::to_string)).collect();
        want.sort();
        // Every variant goes to the same path: the solid's name is the file stem.
        let read = || std::fs::read_to_string(at("part.stl")).unwrap();
        s.execute("file.export", &json!({"path": at("part.stl"), "format": "stla"})).unwrap();
        let plain = read();
        s.execute("file.export", &json!({"path": at("part.stl"), "format": "stla", "solids": "body"})).unwrap();
        let body = read();
        s.execute("file.export_stl", &json!({"path": at("part.stl"), "ascii": true, "solids": "face"})).unwrap();
        let faced = read();
        assert_eq!(plain, body, "solids: body is the plain export, byte for byte");
        let mut names: Vec<String> = faced.lines().filter_map(|l| l.strip_prefix("solid ")).map(str::to_string).collect();
        names.sort();
        assert_eq!(names, want, "six blocks, named by the faces' persistent names");
        assert_eq!(faced.matches("endsolid ").count(), 6);
        assert_eq!(faced.matches("facet normal").count(), plain.matches("facet normal").count(), "the triangles are the plain export's");
    }

    /// Per-face solids need ASCII: binary STL, other formats and other values are refused.
    #[test]
    fn stl_solids_per_face_is_refused_for_binary_and_other_formats() {
        let dir = std::env::temp_dir().join(format!("solidcraft-stl-faces-refused-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let at = |n: &str| dir.join(n).to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        for (cmd, params) in [
            ("file.export_stl", json!({"path": at("a.stl"), "solids": "face"})),
            ("file.export", json!({"path": at("a.stl"), "format": "stl", "solids": "face"})),
            ("file.export", json!({"path": at("a.3mf"), "solids": "face"})),
            ("file.export", json!({"path": at("robot.urdf"), "format": "urdf", "solids": "face"})),
            ("file.export", json!({"path": at("robot"), "format": "sdf", "solids": "face"})),
            ("file.export_stl", json!({"path": at("a.stl"), "ascii": true, "solids": "patch"})),
        ] {
            let e = s.execute(cmd, &params).unwrap_err().to_string();
            assert!(e.contains("solids"), "{cmd} {params}: {e}");
        }
        assert!(!std::path::Path::new(&at("a.stl")).exists() && !std::path::Path::new(&at("a.3mf")).exists());
    }

    #[test]
    fn stl_to_step_exports_a_solid_without_changing_the_open_design() {
        let dir = std::env::temp_dir().join(format!("solidcraft-stl-to-step-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("box.stl");
        let output = dir.join("box.step");
        let mut s = crate::tests::mesh_convert::imported_box();
        let before = s.doc.to_json();
        let mesh = solidcraft_io::export(&s.model.state(), &["Mesh".into()], Format::STL_BINARY, "Box").unwrap();
        std::fs::write(&input, mesh).unwrap();

        let result = s.execute("file.stl_to_step", &json!({"input":input,"output":output})).unwrap();
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(result["converted_bodies"].as_array().map(Vec::len), Some(1));
        assert_eq!(result["format"], "Step");

        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path":output})).unwrap();
        let state = reopened.model.state();
        let body = &state.bodies[0].body;
        assert!(!body.is_mesh());
        assert!(body.validity().is_empty());
        assert!((solidcraft_kernel::measure(body).unwrap().volume - 6000.0).abs() < 1e-6);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stl_to_step_failure_preserves_the_open_design_and_existing_output() {
        let dir = std::env::temp_dir().join(format!("solidcraft-stl-to-step-invalid-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("invalid.stl");
        let output = dir.join("invalid.step");
        std::fs::write(&input, b"not an STL").unwrap();
        std::fs::write(&output, b"existing output").unwrap();
        let mut s = crate::tests::mesh_convert::imported_box();
        let before = s.doc.to_json();

        assert!(s.execute("file.stl_to_step", &json!({"input":input,"output":output})).is_err());
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(std::fs::read(&output).unwrap(), b"existing output");

        std::fs::write(
            &input,
            b"solid open\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid open\n",
        )
        .unwrap();
        assert!(s.execute("file.stl_to_step", &json!({"input":input,"output":output})).is_err());
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(std::fs::read(&output).unwrap(), b"existing output");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Every placement of a part is its first placement's triangles, moved: a copy moved by a
    /// translation that rounds (0.1, 1/3, 7.3) and a copy turned 45° about z (whose box, and so
    /// whose own size, is not the part's) are exported with the same triangles, their points the
    /// first placement's carried by the placement, to the file's precision (3MF with face tags
    /// writes full precision).
    #[test]
    fn every_placement_of_a_part_exports_its_first_placements_triangles_moved() {
        use solidcraft_geom::prelude::*;
        let dir = std::env::temp_dir().join(format!("solidcraft-placed-copies-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("copies.3mf").to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("component.create", &json!({"name": "Part"})).unwrap();
        s.execute("solid.box", &json!({"length": 30, "width": 20, "height": 10, "body_name": "Base"})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 5, "height": 10, "base": [10, 10, 10], "operation": "new", "body_name": "Boss"})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("occurrence.copy", &json!({"component": "Part", "translate": [0.1, 1.0 / 3.0, 7.3]})).unwrap();
        let turned = s.execute("occurrence.copy", &json!({"component": "Part", "translate": [60, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
        s.execute("occurrence.move", &json!({"occurrence": turned, "angle": "45 deg", "axis": [0, 0, 1], "origin": [60, 0, 0]})).unwrap();
        s.execute("file.export", &json!({"path": path, "format": "3mf-tagged"})).unwrap();
        let (objects, _) = solidcraft_io::read_3mf(&std::fs::read(&path).unwrap()).unwrap();
        let world = s.world_state().unwrap();
        for part in ["Base", "Boss"] {
            let placed: Vec<_> = world.bodies.iter().filter(|b| b.definition_name() == part).collect();
            assert_eq!(placed.len(), 3, "{part}: three placements");
            let object = |name: &str| objects.iter().find(|o| o.name == name).unwrap_or_else(|| panic!("no object {name}"));
            let first = object(&placed[0].name);
            let inv = solidcraft_doc::mat_inverse(&placed[0].source_transform).unwrap();
            for copy in &placed[1..] {
                let o = object(&copy.name);
                assert_eq!(o.triangles.len(), first.triangles.len(), "{}", copy.name);
                assert_eq!(o.positions.len(), first.positions.len(), "{}", copy.name);
                let rel = solidcraft_doc::mat_mul(&copy.source_transform, &inv);
                let far = first
                    .positions
                    .iter()
                    .map(|p| {
                        let q = solidcraft_doc::apply_point(&rel, *p);
                        o.positions.iter().map(|r| r.dist(q)).fold(f64::INFINITY, f64::min)
                    })
                    .fold(0.0, f64::max);
                assert!(far < 1e-9 * 100.0, "{}: a point of the first placement, moved, is {far} mm from the copy's", copy.name);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #8139: with `objects: "component"` a 3MF has one object for each placement of a component
    /// with two or more bodies, its bodies the object's parts; the design's own bodies stay objects
    /// of their own. The default (and `objects: "body"`) is one object per body, as before. Read
    /// back, an object with parts is one mesh with all its parts' triangles.
    #[test]
    fn a_components_bodies_export_to_3mf_as_one_object_with_parts() {
        let dir = std::env::temp_dir().join(format!("solidcraft-3mf-parts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |n: &str| dir.join(n).to_string_lossy().to_string();
        let read = |p: &str| -> Vec<(String, usize)> {
            let (objects, warnings) = solidcraft_io::read_3mf(&std::fs::read(p).unwrap()).unwrap();
            assert!(warnings.is_empty(), "{warnings:?}");
            objects.iter().map(|o| (o.name.clone(), o.triangles.len())).collect()
        };
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [-30, 0, 0], "body_name": "Loose"})).unwrap();
        s.execute("component.create", &json!({"name": "Bracket"})).unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "body_name": "Base"})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 5, "height": 10, "base": [10, 10, 10], "operation": "new", "body_name": "Boss"})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();

        s.execute("file.export", &json!({"path": path("bodies.3mf")})).unwrap();
        let bodies = read(&path("bodies.3mf"));
        assert_eq!(bodies.len(), 3, "one object per body: {bodies:?}");
        s.execute("file.export", &json!({"path": path("body.3mf"), "objects": "body"})).unwrap();
        assert_eq!(read(&path("body.3mf")), bodies);
        let loose = bodies.iter().find(|(n, _)| n == "Loose").map(|(_, t)| *t).unwrap_or(0);
        let bracket: usize = bodies.iter().filter(|(n, _)| n != "Loose").map(|(_, t)| t).sum();

        s.execute("file.export", &json!({"path": path("parts.3mf"), "objects": "component"})).unwrap();
        let parts = read(&path("parts.3mf"));
        assert_eq!(parts, [("Loose".to_string(), loose), ("Bracket:1".to_string(), bracket)], "{bodies:?}");
        s.execute("file.save_mesh", &json!({"path": path("saved.3mf"), "objects": "component"})).unwrap();
        assert_eq!(read(&path("saved.3mf")), parts);
        s.execute("file.export", &json!({"path": path("tagged.3mf"), "format": "3mf-tagged", "objects": "component"})).unwrap();
        assert_eq!(read(&path("tagged.3mf")), parts);

        // Placed again, each placement is an object of its own.
        s.execute("occurrence.copy", &json!({"component": "Bracket", "translate": [0, 40, 0]})).unwrap();
        s.execute("file.export", &json!({"path": path("two.3mf"), "objects": "component"})).unwrap();
        let two = read(&path("two.3mf"));
        assert_eq!(two, [("Loose".to_string(), loose), ("Bracket:1".to_string(), bracket), ("Bracket:2".to_string(), bracket)]);

        // The second placement places the meshes of the first, 40 mm along Y (#34441); sent to a
        // slicer, each placement has a mesh of its own.
        let placed = |bytes: &[u8]| {
            let mut x = String::new();
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
            std::io::Read::read_to_string(&mut zip.by_name("3D/3dmodel.model").unwrap(), &mut x).unwrap();
            let span =
                |o: &solidcraft_io::MeshObject| o.positions.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| [lo.min(p.y), hi.max(p.y)]);
            let spans: Vec<[f64; 2]> = solidcraft_io::read_3mf(bytes).unwrap().0.iter().map(span).collect();
            (x.matches("<mesh>").count(), spans)
        };
        let spans = vec![[0., 10.], [0., 20.], [40., 60.]];
        assert_eq!(placed(&std::fs::read(path("two.3mf")).unwrap()), (3, spans.clone()));
        let all: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(placed(&easyprint::export_bodies(&s, "file.send_to_slicer", &all, Format::THREE_MF).unwrap().bytes), (3, spans.clone()));
        // Laid on its print face, each Base is written as it lies there; the Bosses still share.
        let base = component_parts(&s)[0].1[0].clone();
        s.execute("body.print_face", &json!({"body": base, "point": [20, 10, 5]})).unwrap();
        s.execute("file.export", &json!({"path": path("laid.3mf"), "lay_on_print_faces": true})).unwrap();
        let (meshes, laid) = placed(&std::fs::read(path("laid.3mf")).unwrap());
        assert_eq!((meshes, laid.len()), (4, 5));
        assert_eq!(laid.iter().filter(|y| **y == [-10., 10.]).count(), 2, "{laid:?}");

        // Other formats have no parts, and `objects` is body or component.
        let e = s.execute("file.export", &json!({"path": path("parts.stl"), "objects": "component"})).unwrap_err().to_string();
        assert!(e.contains("`objects: component` is for 3MF"), "{e}");
        let e = s.execute("file.save_mesh", &json!({"path": path("parts.stl"), "objects": "component"})).unwrap_err().to_string();
        assert!(e.contains("`objects: component` is for 3MF"), "{e}");
        for bad in [json!("parts"), json!(true), json!(2)] {
            let e = s.execute("file.export", &json!({"path": path("bad.3mf"), "objects": bad})).unwrap_err().to_string();
            assert!(e.contains("`objects` must be body or component"), "{bad}: {e}");
        }
        assert!(!std::path::Path::new(&path("parts.stl")).exists() && !std::path::Path::new(&path("bad.3mf")).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A name in `bodies` that is no body is refused, naming it, as inspect.interference refuses
    /// one, and no file is written. It was left out: the file held the other bodies alone, and a
    /// list of only such names was answered "the design has no bodies".
    #[test]
    fn an_export_refuses_a_body_name_that_is_no_body() {
        let dir = std::env::temp_dir().join(format!("solidcraft-export-unknown-body-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Lid"})).unwrap();
        for (command, file) in [
            ("file.export", "out.stl"),
            ("file.export", "out.3mf"),
            ("file.export", "out.obj"),
            ("file.export", "out.step"),
            ("file.export", "out.glb"),
            ("file.save_mesh", "saved.stl"),
        ] {
            let path = dir.join(file).to_string_lossy().to_string();
            for bodies in [json!(["Block", "Lidd"]), json!(["Lidd"])] {
                let e = s.execute(command, &json!({"path": path, "bodies": bodies})).unwrap_err().to_string();
                assert!(e.contains("no body `Lidd`; did you mean `Lid`?"), "{command} {file} {bodies}: {e}");
                assert!(!std::path::Path::new(&path).exists(), "{command} {file} {bodies}: nothing is written");
            }
            s.execute(command, &json!({"path": path, "bodies": ["Block", "Lid"]})).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #27495: the bodies sent to a slicer together from one placed component are one 3MF object
    /// with parts, so the slicer keeps a floating body where it is; each was an object of its own,
    /// which a slicer drops onto the bed. A print face on one of them lays the whole object. A body
    /// sent alone, the design's own bodies and an STL are written as before.
    #[test]
    fn bodies_sent_to_a_slicer_from_one_component_are_one_object_with_parts() {
        // Each object's name, with the X and Z it spans.
        let read = |bytes: &[u8]| -> Vec<(String, [f64; 2], [f64; 2])> {
            let (objects, _) = solidcraft_io::read_3mf(bytes).unwrap();
            let span = |v: Vec<f64>| [v.iter().copied().fold(f64::INFINITY, f64::min), v.iter().copied().fold(f64::NEG_INFINITY, f64::max)];
            objects
                .iter()
                .map(|o| (o.name.clone(), span(o.positions.iter().map(|p| p.x).collect()), span(o.positions.iter().map(|p| p.z).collect())))
                .collect()
        };
        let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6;
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [-30, 0, 0], "body_name": "Loose"})).unwrap();
        s.execute("component.create", &json!({"name": "Bracket"})).unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "body_name": "Base"})).unwrap();
        // Bar floats 4 mm above Base and touches nothing.
        s.execute("solid.box", &json!({"length": 20, "width": 4, "height": 2, "corner": [0, 0, 14], "operation": "new", "body_name": "Bar"}))
            .unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        let [(_, members)] = component_parts(&s).try_into().expect("one component with parts");
        let [base, bar] = <[String; 2]>::try_from(members).expect("two bodies");
        let all = ["Loose".to_string(), base.clone(), bar.clone()];
        let cmd = "file.send_to_slicer";

        let sent = easyprint::export_bodies(&s, cmd, &all, Format::THREE_MF).unwrap();
        let objects = read(&sent.bytes);
        assert_eq!(objects.iter().map(|o| o.0.as_str()).collect::<Vec<_>>(), ["Loose", "Bracket:1"]);
        // The object reaches from Base's foot to Bar's top: Bar is still where it floats.
        assert!(near(objects[1].2, [0., 16.]), "{objects:?}");
        assert!(sent.laid.bodies.is_empty() && sent.laid.warnings.is_empty(), "{:?}", sent.laid);

        // One body of the component alone is an object of its own, as before.
        let alone = read(&easyprint::export_bodies(&s, cmd, std::slice::from_ref(&bar), Format::THREE_MF).unwrap().bytes);
        assert_eq!(alone.iter().map(|o| o.0.as_str()).collect::<Vec<_>>(), [bar.as_str()]);
        // An STL has no parts and is still written.
        let stl = easyprint::export_bodies(&s, cmd, &all, Format::STL_BINARY).unwrap();
        assert_eq!((stl.ext, stl.fell_back), ("stl", false));

        // A print face on Base (its +X side) lays the object, Bar with it: Base's 20 mm length
        // stands up from Z = 0, and the object is as wide as it was high.
        s.execute("body.print_face", &json!({"body": base, "point": [20, 10, 5]})).unwrap();
        let sent = easyprint::export_bodies(&s, cmd, &all, Format::THREE_MF).unwrap();
        assert_eq!(sent.laid.bodies, std::slice::from_ref(&base), "{:?}", sent.laid.warnings);
        let objects = read(&sent.bytes);
        assert!(near(objects[1].2, [0., 20.]), "{objects:?}");
        assert!((objects[1].1[1] - objects[1].1[0] - 16.).abs() < 1e-6, "{objects:?}");
        // A STEP has no objects, and Bar goes with Base there all the same: read back, the two
        // together are as the object above, 20 mm high on Z = 0 and 16 mm across. Had Bar stayed,
        // it would reach to x = 20, past Base's foot at -5 to 5.
        let step = easyprint::export_bodies(&s, cmd, &all[1..], Format::STEP).unwrap();
        assert_eq!((step.ext, step.laid.bodies.as_slice()), ("step", std::slice::from_ref(&base)), "{:?}", step.laid.warnings);
        let path = std::env::temp_dir().join(format!("solidcraft-send-step-parts-{}.step", std::process::id()));
        std::fs::write(&path, &step.bytes).unwrap();
        let mut back = Session::default();
        back.execute("file.insert_step", &json!({"path": path.to_string_lossy(), "up": "z", "link": false})).unwrap();
        let state = back.model.state();
        let boxes: Vec<_> = state.bodies.iter().map(|b| solidcraft_kernel::measure_mass(&b.body).unwrap().bbox).collect();
        assert_eq!(boxes.len(), 2);
        let low = |f: fn(&solidcraft_geom::Aabb3) -> f64| boxes.iter().map(f).fold(f64::INFINITY, f64::min);
        let high = |f: fn(&solidcraft_geom::Aabb3) -> f64| boxes.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
        assert!(low(|b| b.min.z).abs() < 1e-6 && (high(|b| b.max.z) - 20.).abs() < 1e-6, "{boxes:?}");
        assert!((high(|b| b.max.x) - low(|b| b.min.x) - 16.).abs() < 1e-6, "{boxes:?}");
        let _ = std::fs::remove_file(&path);
    }

    /// #35939: with `objects: "body"` the bodies of one component sent to a slicer are an object
    /// each, where each body is, so the slicer can arrange a lid and its housing apart; without it
    /// they are one object (the test above). A print face then lays only its own body. The
    /// command takes `body` for a 3MF only, and refuses any other value.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn bodies_of_one_component_sent_as_objects_of_their_own_are_an_object_each() {
        // Each object's name, with the Z it spans.
        let read = |bytes: &[u8]| -> Vec<(String, [f64; 2])> {
            let (objects, _) = solidcraft_io::read_3mf(bytes).unwrap();
            let span = |v: Vec<f64>| [v.iter().copied().fold(f64::INFINITY, f64::min), v.iter().copied().fold(f64::NEG_INFINITY, f64::max)];
            objects.iter().map(|o| (o.name.clone(), span(o.positions.iter().map(|p| p.z).collect()))).collect()
        };
        let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6;
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [-30, 0, 0], "body_name": "Loose"})).unwrap();
        s.execute("component.create", &json!({"name": "Box"})).unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "body_name": "Housing"})).unwrap();
        // The lid lies 4 mm above the housing and touches nothing.
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 2, "corner": [0, 0, 14], "operation": "new", "body_name": "Lid"}))
            .unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        let [(_, members)] = component_parts(&s).try_into().expect("one component with parts");
        let [housing, lid] = <[String; 2]>::try_from(members).expect("two bodies");
        let all = ["Loose".to_string(), housing.clone(), lid.clone()];
        let cmd = "file.send_to_slicer";

        let together = read(&easyprint::export_bodies(&s, cmd, &all, Format::THREE_MF).unwrap().bytes);
        assert_eq!(together.len(), 2, "{together:?}");
        let apart = read(&easyprint::export_bodies_as(&s, cmd, &all, Format::THREE_MF, true).unwrap().bytes);
        assert_eq!(apart.iter().map(|o| o.0.as_str()).collect::<Vec<_>>(), ["Loose", housing.as_str(), lid.as_str()]);
        // Each object is where its body is: the housing from 0 to 10, the lid from 14 to 16.
        assert!(near(apart[1].1, [0., 10.]) && near(apart[2].1, [14., 16.]), "{apart:?}");

        // A print face on the housing's +X side lays the housing alone: it stands 20 mm tall, and
        // the lid is written where it lies.
        s.execute("body.print_face", &json!({"body": housing, "point": [20, 10, 5]})).unwrap();
        let sent = easyprint::export_bodies_as(&s, cmd, &all, Format::THREE_MF, true).unwrap();
        assert_eq!(sent.laid.bodies, std::slice::from_ref(&housing), "{:?}", sent.laid.warnings);
        let laid = read(&sent.bytes);
        assert!(near(laid[1].1, [0., 20.]) && near(laid[2].1, [14., 16.]), "{laid:?}");

        // The command's option.
        for (objects, format, separate) in [
            (json!({}), Format::THREE_MF, false),
            (json!({"objects": "component"}), Format::THREE_MF, false),
            (json!({"objects": "body"}), Format::THREE_MF, true),
        ] {
            assert_eq!(separate_objects(&objects, cmd, format).unwrap(), separate, "{objects}");
        }
        assert!(separate_objects(&json!({"objects": "body"}), cmd, Format::STL_BINARY).is_err());
        assert!(separate_objects(&json!({"objects": "parts"}), cmd, Format::THREE_MF).is_err());
    }

    /// #28199: the component's bodies sent to a slicer are one object with ONE mesh that holds
    /// both bodies as shells of their own, not an object with components: SuperSlicer 2.7.62
    /// splits an object with components into its parts and drops each onto the bed, so Bar came
    /// down into Base. The mesh has as many vertices as the two bodies sent alone (none merged),
    /// and Bar still floats 4 mm above Base. `file.export` with `objects: "component"` still
    /// writes components.
    #[test]
    fn a_component_sent_to_a_slicer_is_one_mesh_with_a_shell_per_body() {
        let model = |bytes: &[u8]| {
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
            let mut x = String::new();
            std::io::Read::read_to_string(&mut zip.by_name("3D/3dmodel.model").unwrap(), &mut x).unwrap();
            x
        };
        let mut s = Session::default();
        s.execute("component.create", &json!({"name": "Bracket"})).unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "body_name": "Base"})).unwrap();
        // Bar floats 4 mm above Base and touches nothing.
        s.execute("solid.box", &json!({"length": 20, "width": 4, "height": 2, "corner": [0, 0, 14], "operation": "new", "body_name": "Bar"}))
            .unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        let [(_, members)] = component_parts(&s).try_into().expect("one component with parts");
        let sent = easyprint::export_bodies(&s, "file.send_to_slicer", &members, Format::THREE_MF).unwrap();
        let x = model(&sent.bytes);
        assert!(!x.contains("<components>"), "{x}");
        assert_eq!(x.matches("<object ").count(), 1, "{x}");
        // each body's own vertices, as when it is sent alone: none merged with the other body's
        let alone: usize = members
            .iter()
            .map(|b| {
                model(&easyprint::export_bodies(&s, "file.send_to_slicer", std::slice::from_ref(b), Format::THREE_MF).unwrap().bytes)
                    .matches("<vertex ")
                    .count()
            })
            .sum();
        assert_eq!(x.matches("<vertex ").count(), alone, "{x}");
        let mut levels: Vec<f64> = x.split("z=\"").skip(1).filter_map(|r| r.split('"').next().and_then(|z| z.parse().ok())).collect();
        levels.sort_by(f64::total_cmp);
        levels.dedup();
        // Base spans 0 to 10 and Bar 14 to 16, with nothing between: Bar still floats above Base
        assert_eq!((levels.first(), levels.last()), (Some(&0.0), Some(&16.0)), "{levels:?}");
        assert!(levels.contains(&10.0) && levels.contains(&14.0), "{levels:?}");
        assert!(!levels.iter().any(|z| *z > 10.0 && *z < 14.0), "{levels:?}");

        // The export's object with parts is unchanged.
        let path = std::env::temp_dir().join(format!("sc-28199-{}.3mf", std::process::id()));
        s.execute("file.export", &json!({"path": path.to_string_lossy(), "objects": "component"})).unwrap();
        let exported = model(&std::fs::read(&path).unwrap());
        let _ = std::fs::remove_file(&path);
        assert!(exported.contains("<components>"), "{exported}");
    }

    /// The JSON chunk of a GLB file, after checking its header and chunk lengths.
    fn glb_json(bytes: &[u8]) -> Value {
        let u32_at = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
        assert_eq!(&bytes[..4], b"glTF");
        assert_eq!((u32_at(4), u32_at(8)), (2, bytes.len()));
        let json_len = u32_at(12);
        assert_eq!(&bytes[16..20], b"JSON");
        assert_eq!(json_len % 4, 0);
        let bin = 20 + json_len;
        assert_eq!((&bytes[bin + 4..bin + 8], u32_at(bin) + bin + 8), (&b"BIN\0"[..], bytes.len()));
        serde_json::from_slice(&bytes[20..bin]).unwrap()
    }

    /// Each body node of a GLB with its mesh's bounds in millimetres (the POSITION accessor's),
    /// after checking the root node turns millimetres and Z up into metres and Y up.
    /// Each mesh node's name and the bounds of its mesh where the node tree below the root puts
    /// it (millimetres, Z up): occurrence nodes place their bodies by translation and rotation.
    fn glb_bodies(g: &Value) -> Vec<(String, [f64; 3], [f64; 3])> {
        let root = &g["nodes"][0];
        assert_eq!(g["scenes"][0]["nodes"], json!([0]));
        assert_eq!(root["scale"], json!([0.001, 0.001, 0.001]));
        let half = std::f64::consts::FRAC_1_SQRT_2;
        assert_eq!(root["rotation"], json!([-half, 0.0, 0.0, half]));
        let v3 = |v: &Value| -> [f64; 3] { [0, 1, 2].map(|i| v[i].as_f64().unwrap()) };
        // A node's placement (`m[col][row]`): its `matrix`, else its translation and rotation.
        let local = |n: &Value| -> solidcraft_doc::Mat {
            if let Some(m) = n.get("matrix").and_then(Value::as_array) {
                return std::array::from_fn(|c| std::array::from_fn(|r| m[c * 4 + r].as_f64().unwrap()));
            }
            let t = n.get("translation").map_or([0.0; 3], v3);
            let [x, y, z, w] = n.get("rotation").map_or([0.0, 0.0, 0.0, 1.0], |q| [0, 1, 2, 3].map(|i| q[i].as_f64().unwrap()));
            [
                [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w), 0.0],
                [2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w), 0.0],
                [2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y), 0.0],
                [t[0], t[1], t[2], 1.0],
            ]
        };
        let kids = |n: &Value| -> Vec<usize> {
            n["children"].as_array().map(|c| c.iter().map(|i| i.as_u64().unwrap() as usize).collect()).unwrap_or_default()
        };
        let mut stack: Vec<(usize, solidcraft_doc::Mat)> = kids(root).into_iter().map(|c| (c, solidcraft_doc::IDENTITY)).collect();
        let mut out = Vec::new();
        while let Some((i, above)) = stack.pop() {
            let node = &g["nodes"][i];
            let m = solidcraft_doc::mat_mul(&above, &local(node));
            stack.extend(kids(node).into_iter().map(|c| (c, m)));
            let Some(mesh) = node.get("mesh") else { continue };
            let mesh = &g["meshes"][mesh.as_u64().unwrap() as usize];
            let accessor = &g["accessors"][mesh["primitives"][0]["attributes"]["POSITION"].as_u64().unwrap() as usize];
            let (lo, hi) = (v3(&accessor["min"]), v3(&accessor["max"]));
            let (mut min, mut max) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
            for k in 0..8 {
                let p = [0, 1, 2].map(|a| if k & (1 << a) == 0 { lo[a] } else { hi[a] });
                let q = solidcraft_doc::apply_point(&m, solidcraft_values::Vec3::new(p[0], p[1], p[2]));
                for (a, v) in [q.x, q.y, q.z].into_iter().enumerate() {
                    min[a] = min[a].min(v);
                    max[a] = max[a].max(v);
                }
            }
            out.push((node["name"].as_str().unwrap().to_string(), min, max));
        }
        out
    }

    /// #30145 review: a thread named in `model_threads` that lies after the history marker exists
    /// but is not built: it is left out of the modelling (none is modelled for it), where before
    /// the name was looked up among the built features only and the export failed with "no
    /// feature is named Thread". A built thread named beside it is still modelled.
    #[test]
    fn model_threads_leaves_out_a_named_thread_after_the_history_marker() {
        let mut s = Session::default();
        let run = |s: &mut Session, c: &str, p: Value| s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 12, "body_name": "Block"}));
        run(
            &mut s,
            "solid.hole",
            json!({"position": [10, 15, 12], "direction": [0, 0, -1], "diameter": 5, "depth": 10, "thread": "M6", "thread_depth": 8, "name": "Tap"}),
        );
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 16, "body_name": "Stud"}));
        run(&mut s, "solid.move", json!({"bodies": ["Stud"], "translate": [-20, 0, 0]}));
        run(&mut s, "solid.thread", json!({"face": [-17, 0, 8], "designation": "M6", "length": 10, "from": [-17, 0, 0], "name": "Thread"}));
        run(&mut s, "timeline.rollback", json!({"position": 4}));
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("marker.stl");
        let mut export = |names: Value| {
            let reply = s.execute("file.export", &json!({"path": path, "model_threads": names}));
            let _ = std::fs::remove_file(&path);
            reply
        };
        let after = export(json!(["Thread"])).expect("a thread after the marker is not an unknown name");
        assert_eq!(after["modelled_threads"], json!(0), "{after}");
        let both = export(json!(["Thread", "Tap"])).expect("the built tapped hole is modelled");
        assert_eq!(both["modelled_threads"], json!(1), "{both}");
        assert!(export(json!(["Nothing"])).is_err(), "a name no feature has is still refused");
    }

    /// #30145 review: a tapped hole moved off the material models nothing: its modelling edit
    /// builds (the hole only warns that it removes no material), but there is no wall to thread.
    /// It is not counted in `modelled_threads`, and a warning names it and says why; the stud's
    /// thread beside it is still modelled and counted. Before, both were counted (2).
    #[test]
    fn model_threads_does_not_count_a_tapped_hole_off_the_material() {
        let mut s = Session::default();
        let run = |s: &mut Session, c: &str, p: Value| s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 12, "body_name": "Block"}));
        run(
            &mut s,
            "solid.hole",
            json!({"position": [20, 15, 12], "direction": [0, 0, -1], "diameter": 3.3, "depth": 10, "thread": "M4", "thread_depth": 8, "name": "Tap"}),
        );
        // `solid.hole` refuses a point off every face, so the hole is made on the block and then
        // moved off the material, as a user would move it.
        run(&mut s, "timeline.edit", json!({"feature": "Tap", "set": {"position": [100, 15, 12]}}));
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 16, "body_name": "Stud"}));
        run(&mut s, "solid.move", json!({"bodies": ["Stud"], "translate": [-20, 0, 0]}));
        run(&mut s, "solid.thread", json!({"face": [-17, 0, 8], "designation": "M6", "length": 10, "from": [-17, 0, 0], "name": "Thread"}));
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("off.stl");
        let reply = s.execute("file.export", &json!({"path": path, "model_threads": "all"})).expect("the export is written");
        let _ = std::fs::remove_file(&path);
        assert_eq!(reply["modelled_threads"], json!(1), "only the stud's thread is modelled: {reply}");
        let warned = reply["warnings"]
            .as_array()
            .is_some_and(|w| w.iter().any(|m| m.as_str().is_some_and(|m| m.starts_with("Tap stays a cosmetic thread in the file"))));
        assert!(warned, "the warning names the hole: {reply}");
    }

    /// #24613: `model_threads` writes cosmetic threads modelled into the exported file only. Each
    /// file is the same, byte for byte, as the export of a design whose threads were modelled when
    /// they were made (an M6 stud's external thread, and an M6 tapped hole's internal one in a
    /// block beside it), and it differs from the plain export, so the thread is really in it. The
    /// design itself keeps both threads cosmetic and is the same design after the export. A named
    /// list models only those named; a name that is no thread, an unknown name and design JSON are
    /// refused. Before, the key was refused as unknown and a cosmetic thread could only be
    /// exported by modelling it in the design.
    #[test]
    fn model_threads_writes_the_threads_modelled_in_the_file_only() {
        let build = |modeled: bool| {
            let mut s = Session::default();
            let run = |s: &mut Session, c: &str, p: Value| s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"));
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 12, "body_name": "Block"}));
            run(
                &mut s,
                "solid.hole",
                json!({"position": [10, 15, 12], "direction": [0, 0, -1], "diameter": 5, "depth": 10, "thread": "M6", "thread_depth": 8, "modeled": modeled, "name": "Tap"}),
            );
            run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 16, "body_name": "Stud"}));
            run(&mut s, "solid.move", json!({"bodies": ["Stud"], "translate": [-20, 0, 0]}));
            run(
                &mut s,
                "solid.thread",
                json!({"face": [-17, 0, 8], "designation": "M6", "length": 10, "from": [-17, 0, 0], "modeled": modeled, "name": "Thread"}),
            );
            s
        };
        // A fresh folder for each run, removed even when an assertion fails (#30145 review).
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let export = |s: &mut Session, name: &str, extra: Value| {
            let path = dir.join(format!("solidcraft-model-threads-{}-{name}.stl", std::process::id()));
            let mut p = json!({"path": path});
            if let (Some(m), Some(e)) = (p.as_object_mut(), extra.as_object()) {
                m.extend(e.clone());
            }
            let reply = s.execute("file.export", &p).unwrap_or_else(|e| panic!("{name}: {e}"));
            let bytes = std::fs::read(&path).unwrap();
            std::fs::remove_file(&path).unwrap();
            // The triangles: the 80-byte header differs between any two exports, so only what
            // follows it is compared.
            (bytes.get(80..).unwrap_or_default().to_vec(), reply)
        };
        let mut cosmetic = build(false);
        let before = serde_json::to_value(&*cosmetic.doc).unwrap();
        let (plain, _) = export(&mut cosmetic, "plain", json!({}));
        let (all, reply) = export(&mut cosmetic, "all", json!({"model_threads": "all"}));
        let (modelled, _) = export(&mut build(true), "modelled", json!({}));
        assert_eq!(reply["modelled_threads"], json!(2), "{reply}");
        assert!(all == modelled, "the file holds the threads as a modelled design writes them");
        assert!(all != plain, "the modelled threads change the file");
        assert_eq!(serde_json::to_value(&*cosmetic.doc).unwrap(), before, "the design keeps its threads cosmetic");
        // Only the thread named: the file differs from both the plain and the fully modelled one.
        let (named, reply) = export(&mut cosmetic, "named", json!({"model_threads": ["Thread"]}));
        assert_eq!(reply["modelled_threads"], json!(1), "{reply}");
        assert!(named != plain && named != all, "one of the two threads is modelled");
        let refused = |s: &mut Session, p: Value| s.execute("file.export", &p).unwrap_err().to_string();
        let stl = dir.join("solidcraft-model-threads-refused.stl");
        // The box is the first feature: a feature, but not a thread.
        let box_feature = cosmetic.doc.features.first().map(|f| f.name.clone()).unwrap();
        let message = refused(&mut cosmetic, json!({"path": stl, "model_threads": [box_feature]}));
        assert!(message.contains("not a thread"), "{message}");
        let message = refused(&mut cosmetic, json!({"path": stl, "model_threads": ["Nothing"]}));
        assert!(message.contains("no feature is named"), "{message}");
        let design = dir.join("solidcraft-model-threads-refused.json");
        let message = refused(&mut cosmetic, json!({"path": design, "model_threads": "all"}));
        assert!(message.contains("design JSON"), "{message}");
        assert!(!stl.exists() && !design.exists(), "nothing is written when the option is refused");
    }

    /// A stamped STEP export with `model_threads` names the saved design, not the scratch copy
    /// the threads are modelled on: `file.verify_export` finds it matching the design, with the
    /// same design hash as a plain stamped export, and the file really holds the modelled thread.
    /// Before, the stamp hashed the copy (no path, threads modelled), so an unchanged design was
    /// reported `changed`.
    #[test]
    fn a_stamped_step_with_modelled_threads_names_the_saved_design() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = |n: &str| dir.join(n).to_string_lossy().to_string();
        let mut s = Session::default();
        let mut run = |c: &str, p: Value| s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"));
        run("solid.cylinder", json!({"radius": 3, "height": 16, "body_name": "Stud"}));
        run("solid.thread", json!({"face": [3, 0, 8], "designation": "M6", "length": 10, "from": [3, 0, 0], "name": "Thread"}));
        run("file.save_as", json!({"path": path("Stud.sc")}));
        let plain = run("file.export", json!({"path": path("plain.step"), "stamp": true}));
        let reply = run("file.export", json!({"path": path("modelled.step"), "stamp": true, "model_threads": "all"}));
        assert_eq!(reply["modelled_threads"], json!(1), "{reply}");
        assert_eq!(reply["stamp"]["design_hash"], plain["stamp"]["design_hash"], "{reply}");
        let text = std::fs::read_to_string(path("modelled.step")).unwrap();
        assert_eq!(reply["bytes"], json!(text.len()), "{reply}");
        assert!(text.contains(&format!("'solidcraft:design-hash={}'", plain["stamp"]["design_hash"].as_str().unwrap())));
        // #30145 review: the stamped bytes go to the destination once; the reply names the
        // destination and no scratch file is left behind.
        assert_eq!(reply["path"], json!(path("modelled.step")), "{reply}");
        let left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains(".stamping"))
            .collect();
        assert!(left.is_empty(), "scratch files left: {left:?}");
        assert!(text.len() > std::fs::read_to_string(path("plain.step")).unwrap().len(), "the modelled thread is in the file");
        let checked = run("file.verify_export", json!({"path": path("modelled.step")}));
        assert_eq!((checked["kind"].as_str(), checked["status"].as_str()), (Some("step"), Some("match")), "{checked}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// #30145 review: a stamped STEP export with `model_threads` touches no file but its
    /// destination. A file already named as the old scratch file beside it (`<stem>.stamping.step`)
    /// keeps its bytes, and the destination is stamped. Before, the export overwrote that file with
    /// the unstamped copy and then deleted it.
    #[test]
    fn a_stamped_step_with_modelled_threads_leaves_other_files_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let path = |n: &str| dir.join(n).to_string_lossy().to_string();
        std::fs::write(path("part.stamping.step"), "the user's own file").unwrap();
        let mut s = Session::default();
        let mut run = |c: &str, p: Value| s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"));
        run("solid.cylinder", json!({"radius": 3, "height": 16, "body_name": "Stud"}));
        run("solid.thread", json!({"face": [3, 0, 8], "designation": "M6", "length": 10, "from": [3, 0, 0], "name": "Thread"}));
        run("file.save_as", json!({"path": path("Stud.sc")}));
        let reply = run("file.export", json!({"path": path("part.step"), "stamp": true, "model_threads": "all"}));
        assert_eq!(reply["modelled_threads"], json!(1), "{reply}");
        assert_eq!(std::fs::read_to_string(path("part.stamping.step")).ok().as_deref(), Some("the user's own file"));
        let text = std::fs::read_to_string(path("part.step")).unwrap();
        assert!(text.contains("solidcraft:design-hash="), "the destination is stamped");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// #1553: a GLB export holds every body where the assembly places it, each a node named after
    /// the body, under one root that makes millimetres metres and Z up Y up. A component placed
    /// twice is written twice, each copy where it stands (through its occurrence's node, #5296),
    /// and `bodies` exports only those named.
    #[test]
    fn a_glb_export_holds_each_body_where_the_assembly_places_it() {
        let dir = std::env::temp_dir().join(format!("solidcraft-glb-placed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |n: &str| dir.join(n).to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [-30, 0, 0], "body_name": "Loose"})).unwrap();
        s.execute("component.create", &json!({"name": "Bracket"})).unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "body_name": "Base"})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 5, "height": 10, "base": [10, 10, 10], "operation": "new", "body_name": "Boss"})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("occurrence.copy", &json!({"component": "Bracket", "translate": [0, 40, 0]})).unwrap();

        let out = s.execute("file.export", &json!({"path": path("assembly.glb")})).unwrap();
        assert_eq!(out["format"], "Glb");
        let bodies = glb_bodies(&glb_json(&std::fs::read(path("assembly.glb")).unwrap()));
        // The GLB holds the standard mesh: the boss's round side lies within its chord, 2e-4 of its
        // size (17.3 mm), of the exact box.
        let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 2e-4 * 300f64.sqrt());
        let mut found: Vec<([f64; 3], [f64; 3])> = bodies.iter().map(|(_, lo, hi)| (*lo, *hi)).collect();
        found.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut want = vec![
            ([-30.0, 0.0, 0.0], [-20.0, 10.0, 10.0]),
            ([0.0, 0.0, 0.0], [20.0, 20.0, 10.0]),
            ([0.0, 40.0, 0.0], [20.0, 60.0, 10.0]),
            ([5.0, 5.0, 10.0], [15.0, 15.0, 20.0]),
            ([5.0, 45.0, 10.0], [15.0, 55.0, 20.0]),
        ];
        want.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(found.len(), want.len(), "{bodies:?}");
        for (f, w) in found.iter().zip(&want) {
            assert!(near(f.0, w.0) && near(f.1, w.1), "{f:?} is not {w:?}: {bodies:?}");
        }
        let loose = bodies.iter().find(|(n, _, _)| n == "Loose").unwrap();
        assert!(near(loose.1, [-30.0, 0.0, 0.0]), "{loose:?}");

        s.execute("file.export", &json!({"path": path("loose.glb"), "bodies": ["Loose"]})).unwrap();
        let one = glb_bodies(&glb_json(&std::fs::read(path("loose.glb")).unwrap()));
        assert_eq!(one.iter().map(|(n, _, _)| n.as_str()).collect::<Vec<_>>(), ["Loose"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #5296: a part moved but not yet committed is written where the move left it, through its
    /// occurrence's node, with its mesh still in its part's frame, so both copies of the part have
    /// the same mesh. `hierarchy: false` writes the bodies flat under the root, as 0.40 did.
    #[test]
    fn a_glb_export_places_a_moved_part_through_its_node() {
        let dir = std::env::temp_dir().join(format!("solidcraft-glb-moved-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |n: &str| dir.join(n).to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("component.create", &json!({"name": "Bracket"})).unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "body_name": "Base"})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("occurrence.copy", &json!({"component": "Bracket", "translate": [0, 40, 0]})).unwrap();
        let second = s.doc.occurrences.iter().find(|o| o.name == "Bracket:2").unwrap();
        let mut moved = second.transform;
        moved[3][0] += 100.0;
        let id = second.id;
        s.pending_moves.insert(id, moved);

        s.execute("file.export", &json!({"path": path("moved.glb")})).unwrap();
        let g = glb_json(&std::fs::read(path("moved.glb")).unwrap());
        let node = |name: &str| g["nodes"].as_array().unwrap().iter().find(|n| n["name"] == name).unwrap_or_else(|| panic!("no node {name}")).clone();
        let m = node("Bracket:2")["matrix"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
        assert!((m[12] - 100.0).abs() < 1e-9 && (m[13] - 40.0).abs() < 1e-9, "{m:?}");
        // Both copies' meshes are the part as the part has it.
        let local = |occurrence: &str| {
            let kids = node(occurrence)["children"].as_array().unwrap().clone();
            let body = &g["nodes"][kids[0].as_u64().unwrap() as usize];
            let mesh = &g["meshes"][body["mesh"].as_u64().unwrap() as usize];
            let a = &g["accessors"][mesh["primitives"][0]["attributes"]["POSITION"].as_u64().unwrap() as usize];
            [&a["min"], &a["max"]].map(|v| [0, 1, 2].map(|i| v[i].as_f64().unwrap()))
        };
        for occurrence in ["Bracket:1", "Bracket:2"] {
            let [lo, hi] = local(occurrence);
            assert!(
                lo.iter().zip([0.0, 0.0, 0.0]).chain(hi.iter().zip([20.0, 20.0, 10.0])).all(|(a, b)| (a - b).abs() < 1e-3),
                "{occurrence}: {lo:?} {hi:?}"
            );
        }
        let mut found: Vec<([f64; 3], [f64; 3])> = glb_bodies(&g).iter().map(|(_, lo, hi)| (*lo, *hi)).collect();
        found.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert!((found[1].0[0] - 100.0).abs() < 1e-3 && (found[1].0[1] - 40.0).abs() < 1e-3, "{found:?}");

        s.execute("file.export", &json!({"path": path("flat.glb"), "hierarchy": false})).unwrap();
        let flat = glb_json(&std::fs::read(path("flat.glb")).unwrap());
        assert!(flat["nodes"].as_array().unwrap().iter().all(|n| n.get("matrix").is_none()));
        let mut flat_found: Vec<([f64; 3], [f64; 3])> = glb_bodies(&flat).iter().map(|(_, lo, hi)| (*lo, *hi)).collect();
        flat_found.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(flat_found.len(), 2);
        for (a, b) in found.iter().zip(&flat_found) {
            assert!(a.0.iter().chain(&a.1).zip(b.0.iter().chain(&b.1)).all(|(x, y)| (x - y).abs() < 1e-3), "{a:?} != {b:?}");
        }
        let e = s.execute("file.export", &json!({"path": path("bad.glb"), "hierarchy": "yes"})).unwrap_err().to_string();
        assert!(e.contains("hierarchy"), "{e}");
        // GLB only: other formats don't read it, so any value is ignored there.
        s.execute("file.export", &json!({"path": path("part.obj"), "hierarchy": "yes"})).unwrap();
        assert!(std::fs::metadata(path("part.obj")).is_ok_and(|m| m.len() > 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A see-through body exported as 3MF comes back see-through: the alpha the export writes
    /// is read as the body's opacity. An opaque body gets no appearance of its own.
    #[test]
    fn a_see_through_body_comes_back_see_through_from_3mf() {
        let dir = std::env::temp_dir().join(format!("solidcraft-3mf-alpha-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pane.3mf").to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 2, "body_name": "Pane"})).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 2, "corner": [20, 0, 0], "body_name": "Frame", "operation": "new_body"}))
            .unwrap();
        s.execute("appearance.assign", &json!({"bodies": ["Pane"], "color": "#2040c0", "opacity": 0.5})).unwrap();
        s.execute("appearance.assign", &json!({"bodies": ["Frame"], "color": "#ff0000"})).unwrap();
        s.execute("file.export", &json!({"path": path})).unwrap();

        let mut t = Session::default();
        t.execute("file.insert_mesh", &json!({"path": path})).unwrap();
        let pane = t.doc.appearances.bodies.get("Pane").cloned();
        assert_eq!(pane.map(|l| (l.color, (l.opacity * 100.0).round())), Some(([32, 64, 192], 50.0)));
        assert!(!t.doc.appearances.bodies.contains_key("Frame"), "{:?}", t.doc.appearances.bodies);
        // And the imported design writes it see-through again.
        t.execute("file.export", &json!({"path": path})).unwrap();
        let (read, _) = solidcraft_io::read_3mf(&std::fs::read(&path).unwrap()).unwrap();
        let alpha: Vec<_> = read.iter().map(|o| (o.name.as_str(), (o.transparency * 10.0).round())).collect();
        assert_eq!(alpha, [("Pane", 5.0), ("Frame", 0.0)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// #1553, #5296: a GLB material has the look's colour (linear, as glTF's factors are),
    /// metallic, roughness and opacity, and a face's own look wins over its body's. A body a
    /// render setup gives Glass is written with glTF's transmission; Glass glTF cannot hold, or
    /// two setups giving a body different Glass, is refused, and the file already at the path
    /// stays as it was.
    #[test]
    fn a_glb_export_writes_looks_and_glass_and_refuses_what_it_cannot_hold() {
        let dir = std::env::temp_dir().join(format!("solidcraft-glb-looks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block.glb").to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"})).unwrap();
        let pbr = json!({"metallic": 1.0, "roughness": 0.25, "dielectric_ior": 1.5});
        s.execute("appearance.assign", &json!({"bodies": ["Block"], "name": "Red metal", "color": [255, 0, 0], "opacity": 1.0, "pbr": pbr})).unwrap();
        s.execute("appearance.assign", &json!({"body": "Block", "faces": [[5, 10, 30]], "color": "#00ff00"})).unwrap();
        s.execute("file.export", &json!({"path": path})).unwrap();
        let written = std::fs::read(&path).unwrap();
        let g = glb_json(&written);
        let materials = g["materials"].as_array().unwrap();
        let factor = |name: &str| materials.iter().find(|m| m["name"] == name).map(|m| m["pbrMetallicRoughness"].clone());
        let red = factor("Red metal").unwrap_or_else(|| panic!("{materials:?}"));
        assert_eq!(red, json!({"baseColorFactor": [1.0, 0.0, 0.0, 1.0], "metallicFactor": 1.0, "roughnessFactor": 0.25}));
        let green = materials.iter().find(|m| m["pbrMetallicRoughness"]["baseColorFactor"] == json!([0.0, 1.0, 0.0, 1.0]));
        assert!(green.is_some_and(|m| m["pbrMetallicRoughness"]["metallicFactor"] == 0.0), "{materials:?}");
        assert!(materials.iter().all(|m| m.get("alphaMode").is_none()), "opaque looks stay opaque: {materials:?}");
        assert_eq!(g["meshes"][0]["primitives"].as_array().map(Vec::len), Some(2), "the top face is a primitive of its own");
        assert!(g.get("extensionsUsed").is_none(), "IOR 1.5 is glTF's own: {g}");

        // A body half see-through is alpha blended at half.
        s.execute("appearance.assign", &json!({"bodies": ["Block"], "name": "Tinted", "color": "#2040c0", "opacity": 0.5})).unwrap();
        let g = glb_json(&s.execute("file.export", &json!({"path": path})).map(|_| std::fs::read(&path).unwrap()).unwrap());
        let tinted = g["materials"].as_array().unwrap().iter().find(|m| m["name"] == "Tinted").cloned().unwrap_or_else(|| panic!("{g}"));
        assert_eq!(tinted["alphaMode"], "BLEND");
        assert_eq!(tinted["pbrMetallicRoughness"]["baseColorFactor"][3], 0.5);
        s.execute("appearance.assign", &json!({"bodies": ["Block"], "color": "#2040c0", "opacity": 1.0})).unwrap();

        // Glass: transmitted, with its IOR, and a volume as thick as the pane's thinnest side
        // that keeps exp(-1) of red over 1 / 0.2 mm (5 mm, 0.005 m).
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 4, "corner": [40, 0, 0], "body_name": "Pane"})).unwrap();
        let index = crate::product_scene::extract(&s).unwrap().meshes.iter().position(|m| m.name == "Pane").unwrap();
        let glass = json!({"ior": 1.52, "absorption_per_mm": [0.2, 0.1, 0.0], "boundary": "closed_mesh"});
        for setup in ["Studio", "Hero"] {
            s.execute("render.settings.set", &json!({"name": setup, "set": {"job": {"method": "gpu_path"}}})).unwrap();
            s.execute(
                "render.optics.bind",
                &json!({"name": setup, "body_index": index, "body_name": "Pane", "expected_revision": s.revision, "optics": glass}),
            )
            .unwrap();
        }
        s.execute("file.export", &json!({"path": path})).unwrap();
        let g = glb_json(&std::fs::read(&path).unwrap());
        let pane = g["materials"].as_array().unwrap().iter().find(|m| m["name"] == "Pane").cloned().unwrap_or_else(|| panic!("{g}"));
        assert_eq!(pane["extensions"]["KHR_materials_transmission"]["transmissionFactor"], 1.0);
        assert_eq!(pane["extensions"]["KHR_materials_ior"]["ior"], 1.52);
        assert!(pane.get("alphaMode").is_none(), "glass transmits rather than blends: {pane}");
        let volume = &pane["extensions"]["KHR_materials_volume"];
        assert!((volume["thicknessFactor"].as_f64().unwrap() - 4.0).abs() < 1e-9, "{volume}");
        assert!((volume["attenuationDistance"].as_f64().unwrap() - 0.005).abs() < 1e-12, "{volume}");
        let color: Vec<f64> = volume["attenuationColor"].as_array().unwrap().iter().filter_map(Value::as_f64).collect();
        for (c, want) in color.iter().zip([(-1.0f64).det_exp(), (-0.5f64).det_exp(), 1.0]) {
            assert!((c - want).abs() < 1e-12, "{color:?}");
        }
        let used: Vec<&str> = g["extensionsUsed"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert_eq!(used, ["KHR_materials_ior", "KHR_materials_transmission", "KHR_materials_volume"]);
        let written = std::fs::read(&path).unwrap();

        // Two setups giving the pane different Glass: refused, naming both.
        let rebind = |s: &mut Session, setup: &str, optics: &Value| {
            let replace =
                json!({"name": setup, "body_index": index, "body_name": "Pane", "expected_revision": s.revision, "optics": optics, "replace": true});
            s.execute("render.optics.bind", &replace).unwrap();
        };
        rebind(&mut s, "Hero", &json!({"ior": 1.33, "boundary": "closed_mesh"}));
        let e = s.execute("file.export", &json!({"path": path})).unwrap_err().to_string();
        assert!(e.contains("Pane") && e.contains("`Hero`") && e.contains("`Studio`"), "{e}");
        assert_eq!(std::fs::read(&path).unwrap(), written);
        // Left out with `bodies`, its Glass is not read: the rest exports.
        s.execute("file.export", &json!({"path": path, "bodies": ["Block"]})).unwrap();
        assert!(glb_json(&std::fs::read(&path).unwrap())["materials"].as_array().unwrap().iter().all(|m| m["name"] != "Pane"));
        std::fs::write(&path, &written).unwrap();
        // Glass that scatters light inside it: refused, as glTF has no place for it.
        let scattering = json!({"ior": 1.52, "absorption_per_mm": [0.2, 0.1, 0.0], "boundary": "closed_mesh", "subsurface": {"scattering_per_mm": 0.4, "anisotropy": 0.0}});
        rebind(&mut s, "Hero", &scattering);
        rebind(&mut s, "Studio", &scattering);
        let e = s.execute("file.export", &json!({"path": path})).unwrap_err().to_string();
        assert!(e.contains("Pane") && e.contains("subsurface"), "{e}");
        assert_eq!(std::fs::read(&path).unwrap(), written);
        s.execute("file.export", &json!({"path": path, "bodies": ["Block"]})).unwrap();
        assert_ne!(std::fs::read(&path).unwrap(), written, "the body without Glass exports");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Each format's own export command (one key each in Keyboard Shortcuts) writes that format
    /// whatever the path's extension, as `file.export` does with `format`, and says so.
    #[test]
    fn each_format_has_an_export_command_of_its_own() {
        let dir = std::env::temp_dir().join(format!("solidcraft-export-per-format-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let at = |n: &str| dir.join(n).to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5, "body_name": "Block"})).unwrap();
        for (cmd, format, signature) in [
            ("file.export_step", "Step", &b"ISO-10303-21;"[..]),
            ("file.export_3mf", "ThreeMf", &b"PK"[..]),
            ("file.export_obj", "Obj", &b""[..]),
            ("file.export_stl", "StlBinary", &b""[..]),
        ] {
            // A name with another format's extension: the command, not the name, picks the format.
            let path = at(&format!("{format}.txt"));
            let r = s.execute(cmd, &json!({"path": path})).unwrap();
            assert_eq!((r["path"].as_str(), r["format"].as_str()), (Some(path.as_str()), Some(format)), "{cmd}: {r}");
            let bytes = std::fs::read(&path).unwrap();
            assert_eq!(r["bytes"].as_u64(), Some(bytes.len() as u64), "{cmd}");
            assert!(bytes.starts_with(signature), "{cmd}");
        }
        // A native file name in `format` still selects that format, independently of the path.
        for (format, expected, signature) in [("part.step", "Step", &b"ISO-10303-21;"[..]), ("part.json", "Design", &b"{"[..])] {
            let path = at(&format!("{format}.out"));
            let reply = s.execute("file.export", &json!({"path": path, "format": format})).unwrap();
            assert_eq!(reply["format"], expected);
            assert!(std::fs::read(&path).unwrap().starts_with(signature));
            assert!(s.execute("file.export", &json!({"path": path, "format": format, "options": {}})).is_err());
        }
        // The triangles `file.export` writes (the 80-byte header holds the file's name), 84 + 50
        // bytes each, as many as the OBJ export's. The 20 x 10 x 5 box is meshed on the mesh path,
        // shaped to the smallest angle, so its faces take nodes inside them (it was two triangles a
        // face on the display path, kernel test `a_box_is_two_triangles_a_face`). Whatever their
        // number: the OBJ's welded mesh is a sphere's (f = 2v - 4), no triangle is sharper than
        // the smallest angle, and the STL's area and volume are the box's to f32 rounding.
        s.execute("file.export", &json!({"path": at("box.stl")})).unwrap();
        assert_eq!(std::fs::read(at("StlBinary.txt")).unwrap()[80..], std::fs::read(at("box.stl")).unwrap()[80..]);
        let obj = std::fs::read_to_string(at("Obj.txt")).unwrap();
        let triangles = obj.lines().filter(|l| l.starts_with("f ")).count();
        let vertices = obj.lines().filter(|l| l.starts_with("v ")).count();
        assert_eq!(triangles, 2 * vertices - 4, "{obj}");
        let stl = std::fs::read(at("box.stl")).unwrap();
        assert_eq!(u32::from_le_bytes([stl[80], stl[81], stl[82], stl[83]]), u32::try_from(triangles).unwrap());
        assert_eq!(stl.len(), 84 + 50 * triangles);
        use solidcraft_geom::prelude::*;
        let (mut area, mut volume) = (0.0f64, 0.0f64);
        for t in solidcraft_io::read_stl(&stl).unwrap() {
            let p = |k: usize| solidcraft_values::Vec3::new(t[k][0] as f64, t[k][1] as f64, t[k][2] as f64);
            let (a, b, c) = (p(0), p(1), p(2));
            let corner = |a: solidcraft_values::Vec3, b: solidcraft_values::Vec3, c: solidcraft_values::Vec3| {
                (b - a).cross(c - a).len().det_atan2((b - a).dot(c - a)).to_degrees()
            };
            let smallest = corner(a, b, c).min(corner(b, c, a)).min(corner(c, a, b));
            // f32 coordinates move a corner by well under 1e-3 degrees on sides of a millimetre.
            assert!(smallest >= solidcraft_kernel::MESH_MIN_ANGLE - 1e-3, "{smallest}°");
            area += (b - a).cross(c - a).len() / 2.0;
            volume += a.dot(b.cross(c)) / 6.0;
        }
        // f32 rounding of coordinates up to 20 mm (under 1e-6 mm each) over 700 mm² of faces.
        assert!((area - 700.0).abs() < 1e-3, "{area}");
        assert!((volume - 1000.0).abs() < 1e-3, "{volume}");
        let r = s.execute("file.export_urdf", &json!({"path": at("robot.urdf")})).unwrap();
        assert_eq!(r["format"], "Urdf");
        assert!(std::fs::read_to_string(at("robot.urdf")).unwrap().contains("<robot"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A URDF or MJCF export cancelled while its files are made writes none of them, neither the
    /// robot file nor its meshes, as a single-file export writes nothing; the reply says it was
    /// cancelled.
    #[test]
    fn a_cancelled_robot_export_leaves_no_files() {
        use solidcraft_doc::progress::{Progress, watch};
        let dir = std::env::temp_dir().join(format!("solidcraft-cancelled-robot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::default();
        s.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap();
        s.execute("solid.box", &json!({"length": 2, "width": 3, "height": 4})).unwrap();
        for (file, format) in [("robot.urdf", "urdf"), ("robot.xml", "mjcf")] {
            let path = dir.join(file).to_string_lossy().to_string();
            let progress = std::sync::Arc::new(Progress::default());
            progress.cancel();
            let r = watch(progress, || s.execute("file.export", &json!({"path": path, "format": format})));
            assert!(matches!(r, Err(EngineError::Cancelled(_))), "{format}: {r:?}");
            let left: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
            assert!(left.is_empty(), "{format}: {left:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reopening_import_reuses_only_unchanged_untouched_results() {
        let dir = std::env::temp_dir().join(format!("solidcraft-reuse-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cache_dir = dir.join("imports");
        let cache = solidcraft_io::ImportCache::new(cache_dir.clone());
        let mut source = Session::default();
        source.execute("solid.box", &json!({"length": 10, "width": 40, "height": 5})).unwrap();
        let body = &source.model.state().bodies[0].body;
        let iges = solidcraft_kernel::iges_export_bodies(
            &[solidcraft_kernel::ExportBody { body, name: "Plate".into(), color: None }],
            &solidcraft_kernel::StepHeader::default(),
        )
        .unwrap();
        for extension in ["step", "igs"] {
            let path = dir.join(format!("plate.{extension}")).to_string_lossy().to_string();
            if extension == "step" {
                source.execute("file.export", &json!({"path": path})).unwrap();
            } else {
                std::fs::write(&path, &iges).unwrap();
            }
            let (mut first, cold) = open_step(&path, &json!({}), Some(&cache), solidcraft_kernel::Validation::default()).unwrap();
            assert_eq!(cold["import_reused"], false);
            let before = first.doc.to_json();
            let first_token = first.design_token();
            let bounds = crate::view::bounds(&first).unwrap();
            assert!(first.is_dirty());
            assert!((solidcraft_kernel::measure_mass(&first.model.state().bodies[0].body).unwrap().volume - 2000.0).abs() < 1e-6);
            first.execute("solid.box", &json!({"length": 1, "width": 2, "height": 3})).unwrap();
            let (mut reopened, hit) = open_step(&path, &json!({}), Some(&cache), solidcraft_kernel::Validation::default()).unwrap();
            assert_eq!(hit["import_reused"], true);
            assert_eq!(hit["content_sha256"], cold["content_sha256"]);
            assert_eq!(hit["warnings"], cold["warnings"]);
            assert_ne!(reopened.design_token().document_id, first_token.document_id, "a cached import starts a distinct open session");
            assert_eq!(reopened.doc.to_json(), before, "subsequent edits never enter the cache");
            assert_eq!(reopened.model.last_recomputed, 0, "cache hit adopts the model without importing");
            assert!(reopened.is_dirty());
            assert_eq!(crate::view::bounds(&reopened).unwrap(), bounds);
            assert!((solidcraft_kernel::measure_mass(&reopened.model.state().bodies[0].body).unwrap().volume - 2000.0).abs() < 1e-6);
            reopened.execute("solid.box", &json!({"length": 1, "width": 2, "height": 3})).unwrap();
            assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "cached import remains editable");
            assert_eq!(
                open_step(&path, &json!({"reuse_import": false}), Some(&cache), solidcraft_kernel::Validation::default()).unwrap().1["import_reused"],
                false
            );
            assert_eq!(open_step(&path, &json!({}), Some(&cache), solidcraft_kernel::Validation::default()).unwrap().1["import_reused"], true);
            assert_eq!(
                open_step(&path, &json!({"up": "y", "names": "solid"}), Some(&cache), solidcraft_kernel::Validation::default()).unwrap().1["import_reused"],
                false
            );
            assert_eq!(
                open_step(&path, &json!({"up": "y", "names": "solid"}), Some(&cache), solidcraft_kernel::Validation::default()).unwrap().1["import_reused"],
                true
            );
            // Changed bytes, even unchanged geometry, must miss. IGES has fixed-width records,
            // so exercise this with a legal STEP comment.
            if extension == "step" {
                let mut bytes = std::fs::read(&path).unwrap();
                bytes.extend_from_slice(b"\n/* changed */\n");
                std::fs::write(&path, bytes).unwrap();
                let changed = open_step(&path, &json!({}), Some(&cache), solidcraft_kernel::Validation::default()).unwrap().1;
                assert_eq!(changed["import_reused"], false);
                assert_ne!(changed["content_sha256"], cold["content_sha256"]);
            }
        }
        // The last miss may still be writing on its own thread (after the kernel's check of the parts);
        // a write landing after the overwrite below would leave a good entry behind.
        cache.wait_for_writes();
        // Corruption is disposable; every open can recompute without losing the source.
        for entry in std::fs::read_dir(&cache_dir).unwrap() {
            std::fs::write(entry.unwrap().path(), b"damaged").unwrap();
        }
        let path = dir.join("plate.step").to_string_lossy().to_string();
        assert_eq!(open_step(&path, &json!({}), Some(&cache), solidcraft_kernel::Validation::default()).unwrap().1["import_reused"], false);
        assert!(cache.clear().unwrap() > 0);
        assert_eq!(cache.clear().unwrap(), 0);
        assert_eq!(
            open_step(&path, &json!({"reuse_import": false}), Some(&cache), solidcraft_kernel::Validation::default()).unwrap().1["import_reused"],
            false
        );
        assert_eq!(std::fs::read_dir(&cache_dir).unwrap().count(), 0, "disabled reuse never stores an import");
        assert_eq!(open_step(&path, &json!({}), Some(&cache), solidcraft_kernel::Validation::default()).unwrap().1["import_reused"], false);
        cache.wait_for_writes();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `doc.open` makes a `Group #N` history folder exactly when `folder: true` is given, whether
    /// the import is fresh or reused from the cache, and whatever an earlier open asked for (#15870).
    #[test]
    fn a_reused_import_has_a_folder_exactly_when_asked() {
        let dir = std::env::temp_dir().join(format!("solidcraft-reuse-import-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = solidcraft_io::ImportCache::new(dir.join("imports"));
        // One cylinder placed twice: an assembly, so `folder: true` makes a folder for its Import feature.
        let path = format!("{}/../../tests/step-conformance/cylinder_twice.step", env!("CARGO_MANIFEST_DIR"));
        let open = |folder: bool| {
            let (s, reply) = open_step(&path, &json!({"folder": folder}), Some(&cache), solidcraft_kernel::Validation::default()).unwrap();
            let folders: Vec<_> = s.doc.timeline_groups.iter().map(|f| (f.id, f.name.clone(), f.features.len(), f.joints.len())).collect();
            let named = reply.get("group").and_then(solidcraft_doc::ids::ObjectId::from_json);
            assert_eq!(named, folders.first().map(|f| f.0), "the reply names the folder: {reply}");
            (folders.into_iter().map(|(_, name, features, joints)| (name, features, joints)).collect::<Vec<_>>(), reply["import_reused"].clone())
        };
        let one = vec![("Group #1".to_string(), 1, 0)];
        assert_eq!(open(false), (vec![], json!(false)), "no folder, fresh import");
        assert_eq!(open(true), (one.clone(), json!(false)), "a folder, fresh import");
        assert_eq!(open(true), (one, json!(true)), "a folder, reused import");
        assert_eq!(open(false), (vec![], json!(true)), "no folder, reused import");
        cache.wait_for_writes();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `doc.open` with `pmi: true` says what of the file's PMI came in and what did not, as
    /// `file.insert_step` does, also when the import is reused; without it the reply has no `pmi`.
    /// The design it opens has a component, so its flat export names bodies or `visible_only`.
    #[test]
    fn doc_open_says_what_pmi_came_in_and_a_visible_only_export_writes_it_again() {
        let dir = std::env::temp_dir().join(format!("solidcraft-open-pmi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sample = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/formats/samples/pmi-block.step");
        for file in ["fresh.step", "reused.step"] {
            let mut s = Session::default();
            let opened = s.execute("doc.open", &json!({"path": sample, "pmi": true})).unwrap();
            assert_eq!((opened["pmi"]["datums"].as_u64(), opened["pmi"]["tolerances"].as_u64()), (Some(2), Some(3)), "{opened}");
            assert_eq!(opened["pmi"]["not_read"].as_array().map(Vec::len), Some(1), "the position tolerance is listed: {opened}");
            assert!(s.doc.annotations.has_pmi());
            let out = dir.join(file);
            let path = out.to_string_lossy();
            let refused = s.execute("file.export_step", &json!({"path": path, "pmi": true})).unwrap_err().to_string();
            assert!(refused.contains("supply bodies") && !out.exists(), "{refused}");
            let wrote = s.execute("file.export_step", &json!({"path": path, "pmi": true, "visible_only": true})).unwrap();
            assert_eq!((wrote["pmi"]["datums"].as_u64(), wrote["pmi"]["tolerances"].as_u64()), (Some(2), Some(3)), "{wrote}");
        }
        let mut s = Session::default();
        let opened = s.execute("doc.open", &json!({"path": sample})).unwrap();
        assert!(opened.get("pmi").is_none() && !s.doc.annotations.has_pmi(), "{opened}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// #36562: `ap242_edition` is what the file says of itself. Left out it is Edition 1, byte for
    /// byte the file `file.export` writes; 3 and 4 change the schema identifier and the protocol's
    /// year alone, in every kind of STEP file the command writes, and each opens as the same model.
    #[test]
    fn step_export_declares_the_edition_asked_for_and_changes_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("part.step");
        let mut flat = Session::default();
        flat.execute("solid.box", &json!({"length": 80, "width": 40, "height": 30, "body_name": "Block"})).unwrap();
        flat.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [90, 0, 0], "body_name": "Pin"})).unwrap();
        flat.execute("appearance.assign", &json!({"bodies": ["Pin"], "color": "#ff0000"})).unwrap();
        let plane = flat.execute("annotation.plane.add", &json!({"on": {"view": "front"}})).unwrap()["plane"].clone();
        flat.execute("annotation.datum.add", &json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, -10]})).unwrap();
        let mut placed = Session::default();
        placed.execute("component.create", &json!({"name": "Arm"})).unwrap();
        placed.execute("solid.box", &json!({"length": 10, "width": 4, "height": 4, "body_name": "Pin"})).unwrap();
        for (assembly, params) in [
            (false, json!({})),
            (false, json!({"bodies": ["Pin"]})),
            (false, json!({"persistent_face_names": true})),
            (false, json!({"structure": "products"})),
            (false, json!({"pmi": true})),
            (true, json!({})),
            (true, json!({"bodies": ["Pin"]})),
            (true, json!({"structure": "component"})),
        ] {
            let s = if assembly { &mut placed } else { &mut flat };
            let mut write = |command: &str, edition: Value| {
                let mut p = params.clone();
                p["path"] = json!(path);
                if !edition.is_null() {
                    p["ap242_edition"] = edition.clone();
                }
                let reply = s.execute(command, &p).unwrap();
                assert_eq!(reply.get("ap242_edition"), Some(&edition).filter(|e| !e.is_null()), "{p}: {reply}");
                std::fs::read_to_string(&path).unwrap()
            };
            let default = write("file.export_step", Value::Null);
            assert!(default.contains("{ 1 0 10303 442 1 1 4 }"), "{params}");
            assert!(default == write("file.export_step", json!(1)), "{params}: Edition 1 is what is written unless asked otherwise");
            if params.get("bodies").is_some() || params.as_object().unwrap().is_empty() {
                assert!(default == write("file.export", Value::Null), "{params}: the file `file.export` writes");
            }
            let model = |text: &str| {
                let read = solidcraft_kernel::step_import(text).unwrap();
                assert!(read.warnings.is_empty(), "{params}: {:?}", read.warnings);
                let bodies: Vec<_> =
                    read.bodies.iter().map(|b| (b.name.clone(), b.color, solidcraft_kernel::measure(&b.body).unwrap().volume)).collect();
                (bodies, solidcraft_kernel::step_read_pmi(text, &read.bodies).unwrap())
            };
            let first = model(&default);
            assert_eq!(first.1.pmi.datums.len(), usize::from(params.get("pmi").is_some()), "{params}");
            for (edition, version, year) in [(3, 4, 2022), (4, 7, 2025)] {
                let text = write("file.export_step", json!(edition));
                let changed: Vec<_> = default.lines().zip(text.lines()).filter(|(a, b)| a != b).map(|(_, b)| b).collect();
                assert_eq!((default.lines().count(), changed.len()), (text.lines().count(), 2), "{params}: {changed:?}");
                assert!(changed[0].starts_with("FILE_SCHEMA(") && changed[0].contains(&format!("{{ 1 0 10303 442 {version} 1 4 }}")), "{changed:?}");
                assert!(changed[1].contains("APPLICATION_PROTOCOL_DEFINITION(") && changed[1].contains(&format!(",{year},")), "{changed:?}");
                assert_eq!(model(&text), first, "{params}: edition {edition}");
            }
        }
        // Any other edition is refused and leaves the file there as it was.
        let before = std::fs::read(&path).unwrap();
        for edition in [json!(2), json!(5), json!("3"), json!(3.5), json!(true)] {
            let error = flat.execute("file.export_step", &json!({"path": path, "ap242_edition": edition})).unwrap_err().to_string();
            assert!(error.contains("`ap242_edition` must be 1, 3 or 4"), "{edition}: {error}");
        }
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    /// `doc.open` brings a STEP file's PMI in exactly when `pmi: true` is given, whether the import
    /// is fresh or reused from the cache, and whatever an earlier open of the file asked for.
    #[test]
    fn a_reused_import_has_the_files_pmi_exactly_when_asked() {
        let dir = std::env::temp_dir().join(format!("solidcraft-reuse-import-pmi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cache = solidcraft_io::ImportCache::new(dir.join("imports"));
        // A box with datum A on its bottom face, written with its PMI.
        let mut source = Session::default();
        source.execute("solid.box", &json!({"length": 80, "width": 40, "height": 30})).unwrap();
        let plane = source.execute("annotation.plane.add", &json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
        source.execute("annotation.datum.add", &json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, -10]})).unwrap();
        let path = dir.join("Box.step").to_string_lossy().to_string();
        let wrote = source.execute("file.export_step", &json!({"path": path, "pmi": true})).unwrap();
        assert_eq!(wrote["pmi"]["datums"].as_u64(), Some(1), "{wrote}");
        let open = |pmi: bool| {
            let (s, reply) = open_step(&path, &json!({"pmi": pmi}), Some(&cache), solidcraft_kernel::Validation::default()).unwrap();
            let datums: usize = s.doc.annotations.planes.iter().map(|plane| plane.datums.len()).sum();
            (datums, reply.get("pmi").is_some(), reply["import_reused"].clone())
        };
        assert_eq!(open(false), (0, false, json!(false)), "no PMI, fresh import");
        assert_eq!(open(true), (1, true, json!(false)), "PMI, fresh import");
        assert_eq!(open(true), (1, true, json!(true)), "PMI, reused import");
        assert_eq!(open(false), (0, false, json!(true)), "no PMI, reused import");
        cache.wait_for_writes();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn import_digest_is_of_original_bytes_for_open_and_insert() {
        use sha2::{Digest, Sha256};
        let dir = std::env::temp_dir().join(format!("solidcraft-import-digest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("part.step").to_string_lossy().to_string();
        let mut source = Session::default();
        source.execute("solid.box", &json!({"length": 10, "width": 40, "height": 5})).unwrap();
        source.execute("file.export", &json!({"path": path})).unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        for legacy in [false, true] {
            if legacy {
                bytes.extend_from_slice(b"\n/* legacy name: \xe9 */\n");
                std::fs::write(&path, &bytes).unwrap();
            }
            let expected = format!("{:x}", Sha256::digest(&bytes));
            for command in ["doc.open", "file.insert_step"] {
                let mut session = Session::default();
                let result = session.execute(command, &json!({"path": path})).unwrap();
                assert_eq!(result["content_sha256"], expected, "{command}: legacy={legacy}");
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #26619: `visible_only` writes only the bodies the view shows, through `file.export` and the
    /// STEP and STL export commands. With nothing hidden it writes every body. It is refused with
    /// `bodies`, with no visible body, and for a format that writes the complete design.
    #[test]
    fn a_visible_only_export_leaves_the_hidden_bodies_out() {
        let dir = std::env::temp_dir().join(format!("solidcraft-export-visible-only-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let at = |n: &str| dir.join(n).to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Shown"}))
            .unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "center": [30, 0, 5], "operation": "new", "body_name": "Hidden"}))
            .unwrap();
        // A STEP file holds one MANIFOLD_SOLID_BREP per box; in binary STL the two equal boxes
        // have as many triangles each, so one box gives half the triangles of both.
        let solids = |s: &mut Session, cmd: &str, params: Value| {
            s.execute(cmd, &params).unwrap();
            let text = std::fs::read_to_string(params["path"].as_str().unwrap()).unwrap();
            text.matches("MANIFOLD_SOLID_BREP(").count()
        };
        let triangles = |s: &mut Session, cmd: &str, params: Value| {
            s.execute(cmd, &params).unwrap();
            let bytes = std::fs::read(params["path"].as_str().unwrap()).unwrap();
            u32::from_le_bytes(bytes[80..84].try_into().unwrap())
        };
        // Nothing hidden: every body, with or without the option.
        assert_eq!(solids(&mut s, "file.export_step", json!({"path": at("all.step"), "visible_only": true})), 2);
        s.execute("browser.visibility", &json!({"visible": false, "items": ["Hidden"]})).unwrap();
        assert!(!s.body_visible("Hidden") && s.body_visible("Shown"));
        for (cmd, path) in [("file.export_step", "a.step"), ("file.export", "b.step")] {
            assert_eq!(solids(&mut s, cmd, json!({"path": at(path)})), 2, "{cmd}: without the option, the hidden body too");
            assert_eq!(solids(&mut s, cmd, json!({"path": at(path), "visible_only": true})), 1, "{cmd}");
        }
        // `structure: products` keeps its assembly and leaves the hidden body out too.
        let products = json!({"path": at("products.step"), "structure": "products", "visible_only": true});
        assert_eq!(solids(&mut s, "file.export_step", products), 1);
        for (cmd, path) in [("file.export_stl", "a.stl"), ("file.export", "b.stl")] {
            let one = triangles(&mut s, cmd, json!({"path": at(path), "bodies": ["Shown"]}));
            assert_eq!(triangles(&mut s, cmd, json!({"path": at(path)})), 2 * one, "{cmd}: without the option, the hidden body too");
            assert_eq!(triangles(&mut s, cmd, json!({"path": at(path), "visible_only": true})), one, "{cmd}");
        }
        let refused = |s: &mut Session, cmd: &str, params: Value| s.execute(cmd, &params).unwrap_err().to_string();
        for cmd in ["file.export_step", "file.export_stl", "file.export_3mf", "file.export_obj", "file.export"] {
            let path = at("refused.step");
            let e = refused(&mut s, cmd, json!({"path": path, "visible_only": true, "bodies": ["Shown"]}));
            assert!(e.contains("give one of them"), "{cmd}: {e}");
            let e = refused(&mut s, cmd, json!({"path": path, "visible_only": "yes"}));
            assert!(e.contains("`visible_only` must be true or false"), "{cmd}: {e}");
        }
        for path in ["robot.urdf", "design.json"] {
            let e = refused(&mut s, "file.export", json!({"path": at(path), "visible_only": true}));
            assert!(e.contains("not available for design JSON, URDF, MJCF and SDF"), "{path}: {e}");
        }
        // Every body hidden: refused, and the export without the option still writes them all.
        s.execute("browser.visibility", &json!({"visible": false, "items": ["Shown"]})).unwrap();
        for cmd in ["file.export_stl", "file.export_step"] {
            let e = refused(&mut s, cmd, json!({"path": at("none.stl"), "visible_only": true}));
            assert!(e.contains("no body is visible"), "{cmd}: {e}");
        }
        let both = triangles(&mut s, "file.export_stl", json!({"path": at("none.stl")}));
        assert_eq!(both, 2 * triangles(&mut s, "file.export_stl", json!({"path": at("one.stl"), "bodies": ["Shown"]})));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #26619: `model_threads` exports a scratch copy of the design, which keeps what is hidden, so
    /// `visible_only` leaves the hidden body out of that file too.
    #[test]
    fn a_visible_only_export_with_modelled_threads_leaves_the_hidden_bodies_out() {
        let mut s = Session::default();
        let run = |s: &mut Session, c: &str, p: Value| s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"));
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 16, "body_name": "Stud"}));
        run(
            &mut s,
            "solid.thread",
            json!({"face": [3, 0, 8], "designation": "M6", "length": 10, "from": [3, 0, 0], "modeled": false, "name": "Thread"}),
        );
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [30, 0, 5], "operation": "new", "body_name": "Hidden"}));
        run(&mut s, "browser.visibility", json!({"visible": false, "items": ["Hidden"]}));
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("stud.stl");
        let export = |s: &mut Session, extra: Value| {
            let mut p = json!({"path": path, "model_threads": "all"});
            p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let reply = run(s, "file.export", p);
            assert_eq!(reply["modelled_threads"], json!(1), "{reply}");
            // The 80-byte header differs between any two exports.
            std::fs::read(&path).unwrap()[80..].to_vec()
        };
        let visible = export(&mut s, json!({"visible_only": true}));
        assert!(visible == export(&mut s, json!({"bodies": ["Stud"]})), "the file holds the visible stud alone");
        assert!(visible != export(&mut s, json!({})), "without the option, the hidden body too");
    }

    /// #4747: a mesh export's `quality` follows curved faces more closely. A 3 mm hole in a
    /// 200 mm plate gets more triangles at fine and more again at finest, in STL and 3MF alike
    /// (Save As Mesh too); standard is what the export always gave; anything else is refused.
    #[test]
    fn a_mesh_export_follows_round_faces_more_closely_at_a_finer_quality() {
        let dir = std::env::temp_dir().join(format!("solidcraft-mesh-quality-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 200, "width": 100, "height": 5})).unwrap();
        s.execute("solid.cylinder", &json!({"base": [100, 50, -1], "radius": 1.5, "height": 7, "operation": "cut"})).unwrap();
        let stl_triangles = |b: &[u8]| u32::from_le_bytes([b[80], b[81], b[82], b[83]]);
        let mut counts = Vec::new();
        for quality in [None, Some("standard"), Some("fine"), Some("finest")] {
            let path = dir.join(format!("plate-{}.stl", quality.unwrap_or("default"))).to_string_lossy().to_string();
            let mut p = json!({"path": path});
            if let Some(q) = quality {
                p["quality"] = json!(q);
            }
            s.execute("file.export", &p).unwrap();
            counts.push(stl_triangles(&std::fs::read(&path).unwrap()));
        }
        assert_eq!(counts[0], counts[1], "standard is the default: {counts:?}");
        assert!(counts[2] > counts[1] && counts[3] > counts[2], "finer, more triangles: {counts:?}");
        let finest_3mf = dir.join("plate.3mf").to_string_lossy().to_string();
        let standard_3mf = dir.join("plate-standard.3mf").to_string_lossy().to_string();
        s.execute("file.save_mesh", &json!({"path": finest_3mf, "quality": "finest"})).unwrap();
        s.execute("file.save_mesh", &json!({"path": standard_3mf})).unwrap();
        assert!(std::fs::metadata(&finest_3mf).unwrap().len() > std::fs::metadata(&standard_3mf).unwrap().len());
        for bad in [json!("ultra"), json!(3), json!(true)] {
            let e = s.execute("file.export", &json!({"path": dir.join("bad.stl").to_string_lossy(), "quality": bad})).unwrap_err().to_string();
            assert!(e.contains("`quality` must be standard, fine or finest"), "{bad}: {e}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The triangles of the STL at Finest of a side extruded `height` high from the control point
    /// spline through `points`, closed by three lines 4 below it.
    fn spline_side_stl(points: &[[f64; 2]], height: f64) -> Vec<[[f64; 3]; 3]> {
        let length = points.last().map_or(0.0, |p| p[0]);
        let mut s = Session::default();
        let steps = json!([
            {"command": "sketch.create", "params": {"plane": "XY"}},
            {"command": "sketch.spline.control_point", "params": {"points": points}},
            {"command": "sketch.line", "params": {"points": [[length, 0], [length, -4], [0, -4], [0, 0]]}},
            {"command": "sketch.finish", "params": {}},
            {"command": "solid.extrude", "params": {"distance": height}},
        ]);
        for step in steps.as_array().unwrap() {
            s.execute(step["command"].as_str().unwrap(), &step["params"]).unwrap_or_else(|e| panic!("{step}: {e}"));
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("side.stl");
        s.execute("file.export_stl", &json!({"path": path.to_string_lossy(), "quality": "finest", "ascii": true})).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let corners: Vec<[f64; 3]> = text
            .lines()
            .filter_map(|l| l.trim().strip_prefix("vertex "))
            .map(|l| {
                let mut n = l.split_whitespace().map(|x| x.parse::<f64>().unwrap());
                [n.next().unwrap(), n.next().unwrap(), n.next().unwrap()]
            })
            .collect();
        corners.as_chunks::<3>().0.to_vec()
    }

    /// The volume a closed mesh encloses; panics if a side has no neighbour running it back.
    fn closed_volume(mesh: &[[[f64; 3]; 3]]) -> f64 {
        let key = |p: [f64; 3]| p.map(f64::to_bits);
        let mut sides = std::collections::HashMap::new();
        let mut volume = 0.0;
        for [a, b, c] in mesh {
            for (p, q) in [(a, b), (b, c), (c, a)] {
                *sides.entry((key(*p), key(*q))).or_insert(0) += 1;
            }
            volume += (a[0] * (b[1] * c[2] - b[2] * c[1]) + a[1] * (b[2] * c[0] - b[0] * c[2]) + a[2] * (b[0] * c[1] - b[1] * c[0])) / 6.0;
        }
        assert!(sides.iter().all(|((p, q), n)| *n == 1 && sides.contains_key(&(*q, *p))), "the mesh is closed");
        volume
    }

    /// #38082: a side straight but for one or two raised control points of 300 has a bump between any
    /// few points of it. The exported wall follows it over the whole height, on a low block and on a
    /// tall one, though the flat faces below and above it each split their own edge of it.
    ///
    /// Asked for: Finest is 1e-5 of the body's diagonal, never under 0.001 mm. The diagonals are 21, 29
    /// and 41 mm, so 0.001 mm on all three. The edges' chords are looked at in their quarter points and
    /// may run past the tolerance by a twentieth between them. Halving the 40 mm side's edge by that
    /// rule leaves one chord 0.3 % past it, so that side is held to the twentieth.
    #[test]
    fn a_narrow_bump_in_a_spline_side_is_exported_over_the_whole_height() {
        for (length, height, raised, by, within) in
            [(20.0, 3.0, &[134][..], 0.45, 1e-3), (20.0, 20.0, &[134][..], 0.45, 1e-3), (40.0, 2.0, &[131, 132][..], 0.5, 1.05e-3)]
        {
            let points: Vec<[f64; 2]> = (0..300).map(|i| [length * f64::from(i) / 299.0, if raised.contains(&i) { by } else { 0.0 }]).collect();
            let mesh = spline_side_stl(&points, height);
            // Away from the ends the spline's x runs evenly, so it is the raised points' basis
            // functions on even knots `length / 299` apart: 2/3 high at the point, gone two on.
            let step = length / 299.0;
            let spline = |x: f64| {
                raised
                    .iter()
                    .map(|&i| {
                        let t = (x / step - f64::from(i)).abs();
                        let basis = if t < 1.0 {
                            2.0 / 3.0 - t * t + 0.5 * t * t * t
                        } else {
                            (2.0 - t).max(0.0) * (2.0 - t).max(0.0) * (2.0 - t).max(0.0) / 6.0
                        };
                        by * basis
                    })
                    .sum::<f64>()
            };
            let (from, to) = (step * f64::from(raised[0] - 6), step * f64::from(raised[0] + 7));
            // Half height is the cut at 10.
            for cut in 1..20 {
                let z = height * f64::from(cut) / 20.0;
                // The mesh's section at z, the wall's side of it (above y = -1).
                let section: Vec<[[f64; 2]; 2]> = mesh
                    .iter()
                    .filter_map(|t| {
                        let ends: Vec<[f64; 2]> = (0..3)
                            .filter_map(|k| {
                                let (p, q) = (t[k], t[(k + 1) % 3]);
                                ((p[2] > z) != (q[2] > z)).then(|| {
                                    let s = (z - p[2]) / (q[2] - p[2]);
                                    [p[0] + (q[0] - p[0]) * s, p[1] + (q[1] - p[1]) * s]
                                })
                            })
                            .collect();
                        // Only what runs through the stretch looked at below.
                        let there =
                            ends.iter().all(|p| p[1] > -1.0) && ends.iter().any(|p| p[0] > from - 0.01) && ends.iter().any(|p| p[0] < to + 0.01);
                        (ends.len() == 2 && there).then(|| [ends[0], ends[1]])
                    })
                    .collect();
                for i in 0..=1300 {
                    let x = from + (to - from) * f64::from(i) / 1300.0;
                    let y = spline(x);
                    let off = section
                        .iter()
                        .map(|[a, b]| {
                            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                            let s = (((x - a[0]) * dx + (y - a[1]) * dy) / (dx * dx + dy * dy).max(1e-30)).clamp(0.0, 1.0);
                            (x - a[0] - s * dx).det_hypot(y - a[1] - s * dy)
                        })
                        .fold(f64::INFINITY, f64::min);
                    assert!(off <= within, "{length} x {height}: {off} mm off the spline at x {x}, z {z}");
                }
            }
            // The body: the prism 4 deep and the bump, whose area is `by` times a knot spacing of
            // x (`length / 299`) for each raised point.
            let exact = height * (4.0 * length + by * step * raised.len() as f64);
            let volume = closed_volume(&mesh);
            assert!((volume - exact).abs() < 0.03, "{length} x {height}: {volume} mm3, not {exact}");
        }
    }

    /// An ordinary spline side keeps the mesh shaped for it: points inside the wall, not only its
    /// edges' own columns. It bends one way all along, so a triangle's side is farthest off it near
    /// the side's middle, where the shaping looks. (Where a spline goes over from one bend to the
    /// other a side may have its middle on it and its quarters off it, and such a wall may take its
    /// columns.)
    #[test]
    fn an_ordinary_spline_side_keeps_its_shaped_triangles() {
        let mesh = spline_side_stl(&[[0.0, 0.0], [5.0, 3.0], [10.0, 4.0], [15.0, 3.0], [20.0, 0.0]], 10.0);
        closed_volume(&mesh);
        let wall = || mesh.iter().flatten().filter(|p| p[1] > -3.5 && p[0] > 0.0 && p[0] < 20.0);
        let rail: Vec<f64> = wall().filter(|p| p[2] == 0.0).map(|p| p[0]).collect();
        assert!(
            wall().any(|p| p[2] > 0.0 && p[2] < 10.0 && rail.iter().all(|x| (x - p[0]).abs() > 1e-4)),
            "a point inside the wall off the edges' columns"
        );
    }

    /// #24520: `flat_faces: compact` writes the issue's 20 x 10 x 5 box as 12 triangles in STL,
    /// 3MF and OBJ (108 without it, the default unchanged); the same plate with a hole keeps the
    /// hole's wall as it was and has fewer triangles in all; a format that does not write this
    /// mesh, and a value that is neither mode, are refused.
    #[test]
    fn a_compact_flat_face_export_writes_a_box_as_twelve_triangles() {
        let dir = std::env::temp_dir().join(format!("solidcraft-flat-faces-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5, "operation": "new_body"})).unwrap();
        let stl_triangles = |path: &str| {
            let b = std::fs::read(path).unwrap();
            u32::from_le_bytes([b[80], b[81], b[82], b[83]])
        };
        let path = |name: &str| dir.join(name).to_string_lossy().to_string();
        s.execute("file.export", &json!({"path": path("box.stl")})).unwrap();
        s.execute("file.export", &json!({"path": path("box-shaped.stl"), "flat_faces": "shaped"})).unwrap();
        s.execute("file.export", &json!({"path": path("box-compact.stl"), "flat_faces": "compact"})).unwrap();
        assert_eq!(stl_triangles(&path("box.stl")), stl_triangles(&path("box-shaped.stl")), "shaped is the default");
        assert!(stl_triangles(&path("box.stl")) > 12);
        assert_eq!(stl_triangles(&path("box-compact.stl")), 12);
        s.execute("file.export", &json!({"path": path("box-compact.3mf"), "flat_faces": "compact"})).unwrap();
        let (objects, _) = solidcraft_io::read_3mf(&std::fs::read(path("box-compact.3mf")).unwrap()).unwrap();
        assert_eq!(objects.iter().map(|o| o.triangles.len()).sum::<usize>(), 12);
        s.execute("file.export", &json!({"path": path("box-compact.obj"), "flat_faces": "compact"})).unwrap();
        let obj = std::fs::read_to_string(path("box-compact.obj")).unwrap();
        assert_eq!(obj.lines().filter(|l| l.starts_with("f ")).count(), 12);
        s.execute("solid.cylinder", &json!({"base": [10, 5, -1], "radius": 2, "height": 7, "operation": "cut"})).unwrap();
        s.execute("file.export", &json!({"path": path("plate.stl")})).unwrap();
        s.execute("file.export", &json!({"path": path("plate-compact.stl"), "flat_faces": "compact"})).unwrap();
        assert!(stl_triangles(&path("plate-compact.stl")) < stl_triangles(&path("plate.stl")));
        let e = s.execute("file.export", &json!({"path": path("box.glb"), "flat_faces": "compact"})).unwrap_err().to_string();
        assert!(e.contains("`flat_faces: compact` is for STL, 3MF and OBJ"), "{e}");
        let e = s.execute("file.export", &json!({"path": path("bad.stl"), "flat_faces": "flat"})).unwrap_err().to_string();
        assert!(e.contains("`flat_faces` must be shaped or compact"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #24520: `file.save_mesh` reads `flat_faces` as `file.export` does, so its contract declares
    /// it: under strict checking the box saves with `flat_faces: compact` as 12 triangles (an
    /// undeclared key was refused as unknown before the handler ran), and a value that is neither
    /// mode is refused.
    #[test]
    fn save_mesh_takes_flat_faces_under_strict_checking() {
        let dir = std::env::temp_dir().join(format!("solidcraft-save-mesh-flat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5, "operation": "new_body"})).unwrap();
        let path = dir.join("box.stl").to_string_lossy().to_string();
        s.execute("file.save_mesh", &json!({"path": path, "flat_faces": "compact"})).unwrap();
        let b = std::fs::read(&path).unwrap();
        assert_eq!(u32::from_le_bytes([b[80], b[81], b[82], b[83]]), 12);
        assert!(s.execute("file.save_mesh", &json!({"path": path, "flat_faces": "flat"})).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #24520: SDF and URDF do not write the compact mesh, so `flat_faces: compact` is refused
    /// by their own commands as `file.export` refuses it for their extensions, rather than
    /// ignored (they wrote shaped meshes without a word before); `shaped`, the default, is kept.
    #[test]
    fn sdf_and_urdf_refuse_a_compact_mesh_from_either_command() {
        let dir = std::env::temp_dir().join(format!("solidcraft-flat-faces-sdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5, "operation": "new_body"})).unwrap();
        let path = |name: &str| dir.join(name).to_string_lossy().to_string();
        for (cmd, file) in
            [("file.export_sdf", "model.sdf"), ("file.export_urdf", "robot.urdf"), ("file.export", "model.sdf"), ("file.export", "robot.urdf")]
        {
            let e = s.execute(cmd, &json!({"path": path(file), "flat_faces": "compact"})).unwrap_err().to_string();
            assert!(e.contains("`flat_faces: compact` is for STL, 3MF and OBJ"), "{cmd} {file}: {e}");
        }
        s.execute("file.export_urdf", &json!({"path": path("robot.urdf"), "flat_faces": "shaped"})).unwrap();
        assert!(std::fs::read_to_string(path("robot.urdf")).unwrap().contains("<robot"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #24520: a package writes no compact mesh (its meshes, for `as_mesh` bodies, are shaped),
    /// so `flat_faces: compact` is refused rather than ignored; the same package without it is
    /// written as before.
    #[test]
    fn a_package_refuses_a_compact_mesh() {
        let dir = std::env::temp_dir().join(format!("solidcraft-package-flat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5, "operation": "new_body"})).unwrap();
        let path = dir.join("flat.sc").to_string_lossy().to_string();
        let e = s.execute("file.package", &json!({"path": path, "keep_history": false, "flat_faces": "compact"})).unwrap_err().to_string();
        assert!(e.contains("`flat_faces: compact` is for STL, 3MF and OBJ"), "{e}");
        s.execute("file.package", &json!({"path": path, "keep_history": false})).unwrap();
        assert!(std::path::Path::new(&path).is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_drawing_files_creates_an_unsaved_xy_sketch() {
        let dir = name_dir("drawing-open");
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n10\n21\n0\n0\nLINE\n10\n10\n20\n0\n11\n10\n21\n10\n0\nARC\n10\n0\n20\n0\n40\n5\n50\n0\n51\n90\n0\nENDSEC\n0\nEOF\n";
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0 L10 0 L10 10"/><circle cx="5" cy="5" r="2"/></svg>"#;
        for (file, text) in [("outline.DXF", dxf), ("outline.SVG", svg)] {
            let path = dir.join(file);
            std::fs::write(&path, text).unwrap();
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane":"YZ"})).unwrap();
            let result = s.execute("doc.open", &json!({"path":path})).unwrap();
            assert_eq!(result["errors"], 0);
            assert_eq!(s.doc.features.len(), 1);
            let id = s.active_sketch.unwrap();
            let sketch = s.doc.sketch(id).unwrap();
            assert_eq!(s.model.state().sketch(id).unwrap().plane, solidcraft_values::Plane::XY);
            assert_eq!(sketch.curves.len(), 3);
            assert_eq!(s.doc.name, "outline");
            assert!(s.path.is_none(), "Save must ask for a design path");
            assert!(s.is_dirty());
            assert!(s.undo.is_empty());
            let before = s.doc.clone();
            std::fs::write(&path, "invalid drawing").unwrap();
            assert!(s.execute("doc.open", &json!({"path":path})).is_err());
            assert_eq!(s.doc, before, "a failed open preserves the current design");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #18686: Save As with signing on, on a computer without GnuPG, writes the design unsigned and
    /// says why, instead of refusing to save.
    #[test]
    fn signing_failures_save_unsigned_with_a_warning() {
        struct Present;
        impl Drop for Present {
            fn drop(&mut self) {
                crate::gpg::tests_without_gpg::set(false);
            }
        }
        crate::gpg::tests_without_gpg::set(true);
        let _present = Present;
        let dir = std::env::temp_dir().join(format!("solidcraft-18686-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Unsigned.sc");
        let mut s = Session { signing_allowed: true, ..Session::default() };
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let out = s.execute("file.save_as", &json!({"path": path.to_string_lossy(), "sign": true})).unwrap();
        assert!(path.exists(), "the design was written");
        assert!(out["signature"].is_null(), "{out}");
        let warning = out["warnings"][0].as_str().unwrap_or_default();
        assert!(warning.contains("without a signature") && warning.contains("GnuPG was not found"), "{out}");
        assert!(solidcraft_io::read_design_provenance_chain(&std::fs::read(&path).unwrap()).is_none_or(|chain| chain.records.is_empty()));
        let _ = std::fs::remove_file(&path);
    }

    /// #3044: a save run on a scratch copy of the session (on a worker, so the window keeps
    /// drawing) and taken up with `adopt_save` leaves the session as saving it directly does:
    /// the design named after its first file, its file, and nothing unsaved; undo keeps the name.
    ///
    /// Test change: a save here stamps the design with scx's route (owner ruling 2026-12-09:
    /// unstamped means built on solidcore, main's rule; this branch builds on scx, so saves stamp
    /// scx), so the design read back is the session's design plus that stamp ([`stamped`]),
    /// where main's, on the all-solidcore route, had none.
    #[test]
    fn a_save_run_on_a_copy_and_adopted_matches_saving_directly() {
        let dir = std::env::temp_dir().join(format!("solidcraft-adopt-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut direct = Session::default();
        direct.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let mut adopted = Session::new((*direct.doc).clone());
        adopted.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let a = dir.join("Bracket.solidcraft");
        let b = dir.join("Bracket copy.solidcraft");
        direct.execute("file.save_as", &json!({"path": a.to_string_lossy()})).unwrap();
        let mut copy = adopted.scratch();
        copy.path.clone_from(&adopted.path);
        copy.execute("file.save_as", &json!({"path": b.to_string_lossy()})).unwrap();
        assert!(adopted.is_dirty(), "nothing taken up yet");
        adopted.adopt_save(&copy);
        assert!(!adopted.is_dirty());
        assert_eq!(adopted.path.as_deref(), b.to_str());
        assert_eq!(adopted.doc.name, "Bracket copy");
        assert_eq!(direct.doc.name, "Bracket");
        assert_eq!(adopted.undo.iter().map(|u| u.doc.name.clone()).collect::<Vec<_>>(), vec!["Bracket copy".to_string(); adopted.undo.len()]);
        assert_eq!(solidcraft_io::read_design(&std::fs::read(&b).unwrap()).unwrap(), stamped(&adopted.doc, &adopted.model));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preparing_a_host_save_leaves_the_existing_file_and_backup_alone() {
        let dir = std::env::temp_dir().join(format!("solidcraft-prepare-host-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Bracket.sc");
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        let old = std::fs::read(&path).unwrap();
        s.execute("solid.sphere", &json!({"diameter": 5})).unwrap();
        let mut copy = s.scratch();
        copy.path.clone_from(&s.path);
        assert!(copy.prepare_host_save("file.save", &json!({"format": "other"})).is_err());
        let (_, bytes) = copy.prepare_host_save("file.save", &json!({})).unwrap();
        assert_eq!(solidcraft_io::read_design(&bytes).unwrap().features.len(), 2);
        assert!(s.is_dirty() && std::fs::read(&path).unwrap() == old);
        let backup = solidcraft_io::safe_write::backup_path(&path);
        assert!(!backup.exists());
        s.execute("file.save", &json!({})).unwrap();
        assert_eq!(std::fs::read(&backup).unwrap(), old, "the native save still writes its backup");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #6003: a session changed while its save ran on a copy takes up the save's file and name,
    /// but only what the file holds counts as saved: the change stays unsaved, and undoing it
    /// leaves nothing unsaved again. A hidden body is a change too.
    #[test]
    fn a_change_made_while_a_copy_saves_stays_unsaved() {
        let dir = std::env::temp_dir().join(format!("solidcraft-adopt-changed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Bracket.solidcraft");
        for hide in [false, true] {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
            let mut copy = s.scratch();
            copy.execute("file.save_as", &json!({"path": path.to_string_lossy()})).unwrap();
            if hide {
                s.execute("browser.visibility", &json!({"items": ["Block"], "visible": false})).unwrap();
            } else {
                s.execute("solid.sphere", &json!({"diameter": 4})).unwrap();
            }
            s.adopt_save(&copy);
            assert_eq!((s.path.as_deref(), s.doc.name.as_str()), (path.to_str(), "Bracket"));
            assert!(s.is_dirty(), "hide {hide}: the change is not in the file");
            s.execute("edit.undo", &json!({})).unwrap();
            assert!(!s.is_dirty(), "hide {hide}: back to what the file holds");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A `.solidcraft` design from an earlier release opens, takes its file's name, and `file.save`
    /// writes it back to that same file (container format), never to a new `.sc` beside it.
    #[test]
    fn saving_an_opened_legacy_design_keeps_its_name() {
        let dir = std::env::temp_dir().join(format!("solidcraft-legacy-ext-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("Bracket.solidcraft");
        let mut first = Session::default();
        first.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        first.execute("file.save_as", &json!({"path": old.to_string_lossy()})).unwrap();
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": old.to_string_lossy()})).unwrap();
        assert_eq!(s.doc.name, "Bracket");
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
        s.execute("file.save", &json!({})).unwrap();
        assert_eq!(s.path.as_deref(), old.to_str());
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.ends_with(".bak") && !n.ends_with(".lock"))
            .collect();
        assert_eq!(names, ["Bracket.solidcraft"]);
        let bytes = std::fs::read(&old).unwrap();
        assert!(solidcraft_io::is_design_container(&bytes));
        assert_eq!(solidcraft_io::read_design(&bytes).unwrap().features.len(), 2);
        // Save As to the new extension leaves the old file as it was.
        s.execute("file.save_as", &json!({"path": dir.join("Bracket.sc").to_string_lossy()})).unwrap();
        assert!(old.is_file() && dir.join("Bracket.sc").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A design a newer SolidCraft saved opens through the command agents and the app use: the
    /// reply warns, what it can't read shows as that feature's error, work goes on around it, and
    /// saving keeps the feature and the file's number in both encodings.
    #[test]
    fn plugin_data_open_warns_and_save_does_not_replace_the_source() {
        let dir = std::env::temp_dir().join(format!("sc_plugin_data_loss_{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut raw: Value = serde_json::from_str(&Document::new("Readable design").to_json()).unwrap();
        raw["plugin_data"] = json!({"tool/good.bin": "a2VwdA==", "tool/broken.bin": "not base64!"});
        let original = raw.to_string().into_bytes();
        let path = dir.join("original.json");
        let target = dir.join("changed.sc");
        std::fs::write(&path, &original).unwrap();
        let mut opened = Session::default();
        let reply = opened.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!(reply["name"], "Readable design");
        assert!(reply["warnings"].as_array().unwrap().iter().any(|warning| warning.as_str().unwrap().contains("tool/broken.bin")));
        assert_eq!(opened.doc.plugin_data["tool/good.bin"].as_bytes(), b"kept");
        opened.execute("parameters.add", &json!({"name": "width", "expression": "10 mm"})).unwrap();
        for command in ["edit.undo", "edit.redo"] {
            opened.execute(command, &json!({})).unwrap();
            assert!(opened.doc.plugin_data.save_error().is_some(), "{command} must retain omitted-data evidence");
        }
        assert!(opened.execute("file.save", &json!({})).is_err());
        assert!(opened.execute("file.save_as", &json!({"path": dir.join(".").join("original.json").to_string_lossy()})).is_err());
        let saved = opened.execute("file.save_as", &json!({"path": target.to_string_lossy()})).unwrap();
        assert!(saved["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("tool/broken.bin")));
        assert_eq!(solidcraft_io::read_design(&std::fs::read(&target).unwrap()).unwrap().params.len(), 1);
        opened.execute("file.save", &json!({})).unwrap();
        let mut copied = Session::default();
        copied.execute("doc.open", &json!({"path": target.to_string_lossy()})).unwrap();
        assert_eq!(copied.doc.plugin_data["tool/good.bin"].as_bytes(), b"kept");
        copied.execute("file.save", &json!({})).unwrap();
        copied.doc_mut().plugin_data.clear();
        assert!(copied.execute("file.save_as", &json!({"path": path.to_string_lossy(), "format": "json", "overwrite": true})).is_err());
        assert!(copied.execute("file.export", &json!({"path": path.to_string_lossy(), "format": "json"})).is_err());
        let json_copy = dir.join("copy.json");
        copied.execute("file.save_as", &json!({"path": json_copy.to_string_lossy(), "format": "json"})).unwrap();
        let reopened = solidcraft_io::read_design(&std::fs::read(json_copy).unwrap()).unwrap();
        assert!(reopened.plugin_data.save_error().is_some());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn plugin_data_open_keeps_all_omissions_but_save_reports_one_summary() {
        let dir = std::env::temp_dir().join(format!("sc_plugin_data_warning_summary_{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut raw: Value = serde_json::from_str(&Document::new("Many omitted files").to_json()).unwrap();
        let files: std::collections::BTreeMap<_, _> = (0..2048).map(|i| (format!("tool/broken-{i:04}.bin"), "!")).collect();
        raw["plugin_data"] = json!(files);
        let path = dir.join("original.json");
        let original = raw.to_string();
        std::fs::write(&path, &original).unwrap();
        let mut session = Session::default();
        let opened = session.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
        // Test change: a design with no kernel stamp was built on "all solidcore", so opening it
        // on scx adds the one kernel-route note beside the omissions (as `doc.open` says for any
        // such design on this branch); every omission is still kept, in order.
        let route = |w: &Value| w.as_str().is_some_and(|w| w.starts_with("This design was built on the kernel route \"all solidcore\""));
        let all = opened["warnings"].as_array().unwrap();
        assert_eq!(all.iter().filter(|w| route(w)).count(), 1, "the one kernel-route note");
        let warnings: Vec<Value> = all.iter().filter(|w| !route(w)).cloned().collect();
        assert_eq!(warnings.len(), 2048, "doc.open retains every omitted name and reason");
        assert!(warnings.first().unwrap().as_str().unwrap().contains("tool/broken-0000.bin"));
        assert!(warnings.last().unwrap().as_str().unwrap().contains("tool/broken-2047.bin"));
        let target = dir.join("copy.sc");
        session.execute("file.save_as", &json!({"path": target.to_string_lossy()})).unwrap();
        for command in ["file.save", "file.export"] {
            let result = session.execute(command, &json!({"path": target.to_string_lossy(), "format": "json"})).unwrap();
            let warnings = result["warnings"].as_array().unwrap();
            assert_eq!(warnings.len(), 1, "{command} reports one omission summary");
            let summary = warnings[0].as_str().unwrap();
            assert!(summary.contains("2048 plugin files") && summary.contains("tool/broken-0000.bin"), "{summary}");
            assert!(summary.contains("Use Save As") && !summary.contains("tool/broken-0001.bin"), "{summary}");
        }
        assert!(warnings.iter().all(|w| w.as_str().unwrap().contains("Use Save As")));
        let error =
            session.execute("file.save_as", &json!({"path": path.to_string_lossy(), "format": "json", "overwrite": true})).unwrap_err().to_string();
        assert!(error.contains("use Save As") && !error.contains("file.save_as"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn plugin_data_fresh_loss_protects_the_source_even_when_a_saved_record_names_another_file() {
        let dir = std::env::temp_dir().join(format!("sc_plugin_data_origins_{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("source.json");
        let older = dir.join("older.sc");
        let mut raw: Value = serde_json::from_str(&Document::new("Partial").to_json()).unwrap();
        raw["plugin_data"] = json!({"tool/current.bin": "!"});
        raw["plugin_data_omissions"] = json!({
            "files": {"tool/older.bin": "missing from an earlier source"},
            "source_paths": [older.to_string_lossy()]
        });
        let original = raw.to_string().into_bytes();
        std::fs::write(&path, &original).unwrap();
        let mut session = Session::default();
        session.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
        assert!(session.doc.plugin_data.protected_sources().any(|p| p == older.to_string_lossy().as_ref()));
        assert!(session.execute("file.save", &json!({})).is_err());
        session.execute("file.save_as", &json!({"path": dir.join("copy.sc").to_string_lossy()})).unwrap();
        assert!(session.execute("file.save_as", &json!({"path": path.to_string_lossy(), "overwrite": true})).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn plugin_data_newer_partial_copy_remains_saveable_after_reopening() {
        let dir = std::env::temp_dir().join(format!("sc_plugin_data_newer_copy_{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let source = dir.join("original.json");
        let target = dir.join("copy.sc");
        let mut raw: Value = serde_json::from_str(&Document::new("Newer partial design").to_json()).unwrap();
        raw["format"] = json!(solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1));
        raw["plugin_data"] = json!({"tool/good.bin": "a2VwdA==", "tool/missing.bin": "!"});
        raw["future_section"] = json!({"keep": "unchanged"});
        let original = raw.to_string().into_bytes();
        std::fs::write(&source, &original).unwrap();
        let mut session = Session::default();
        session.execute("doc.open", &json!({"path": source.to_string_lossy()})).unwrap();
        session.execute("parameters.add", &json!({"name": "width", "expression": "10 mm"})).unwrap();
        session.execute("file.save_as", &json!({"path": target.to_string_lossy()})).unwrap();
        let mut reopened = Session::default();
        let reply = reopened.execute("doc.open", &json!({"path": target.to_string_lossy()})).unwrap();
        assert!(reply["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("tool/missing.bin")));
        assert_eq!(reopened.doc.params.len(), 1);
        assert_eq!(reopened.doc.plugin_data["tool/good.bin"].as_bytes(), b"kept");
        reopened.execute("file.save", &json!({})).unwrap();
        assert!(reopened.execute("file.save_as", &json!({"path": source.to_string_lossy(), "overwrite": true})).is_err());
        let saved = solidcraft_io::read_design(&std::fs::read(&target).unwrap()).unwrap();
        let json: Value = serde_json::from_str(&saved.to_json_checked().unwrap()).unwrap();
        assert_eq!(json["future_section"], raw["future_section"], "unrelated future fields must stay opaque and intact");
        assert_eq!(std::fs::read(&source).unwrap(), original);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn plugin_data_keeps_the_original_protected_after_its_parent_junction_is_retargeted() {
        use std::os::windows::process::CommandExt;
        let dir = std::env::temp_dir().join(format!("sc_plugin_data_junction_{}", std::process::id()));
        let before = dir.join("before");
        let after = dir.join("after");
        let alias = dir.join("alias");
        std::fs::create_dir(&dir).unwrap();
        std::fs::create_dir(&before).unwrap();
        std::fs::create_dir(&after).unwrap();
        let junction = |target: &std::path::Path| {
            let cmd = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("cmd.exe");
            let output = std::process::Command::new(cmd)
                .raw_arg(r#"/D /V:OFF /C mklink /J "%SC_PLUGIN_LINK%" "%SC_PLUGIN_TARGET%""#)
                .env("SC_PLUGIN_LINK", &alias)
                .env("SC_PLUGIN_TARGET", target)
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(output.status.success(), "junction creation: {}", String::from_utf8_lossy(&output.stderr));
        };
        let mut raw: Value = serde_json::from_str(&Document::new("Aliased design").to_json()).unwrap();
        raw["plugin_data"] = json!({"tool/missing.bin": "!"});
        let original = raw.to_string().into_bytes();
        let source = before.join("design.json");
        std::fs::write(&source, &original).unwrap();
        junction(&before);
        let mut session = Session::default();
        session.execute("doc.open", &json!({"path": alias.join("design.json").to_string_lossy()})).unwrap();
        std::fs::remove_dir(&alias).unwrap();
        junction(&after);
        let error = session.execute("file.save_as", &json!({"path": source.to_string_lossy(), "format": "json", "overwrite": true})).unwrap_err();
        assert!(error.to_string().contains("plugin data"), "{error}");
        assert_eq!(std::fs::read(&source).unwrap(), original);
        drop(session);
        std::fs::remove_dir(&alias).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn plugin_data_source_is_not_replaced_by_a_save_backup() {
        let dir = std::env::temp_dir().join(format!("sc_plugin_data_backup_{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let target = dir.join("copy.sc");
        let source = solidcraft_io::safe_write::backup_path(&target);
        let mut raw: Value = serde_json::from_str(&Document::new("Partial").to_json()).unwrap();
        raw["plugin_data"] = json!({"tool/broken.bin": "!"});
        let original = raw.to_string().into_bytes();
        std::fs::write(&source, &original).unwrap();
        std::fs::write(&target, b"existing target").unwrap();
        let mut session = Session::opened_at(solidcraft_io::read_design(&original).unwrap(), None, Some(&source.to_string_lossy()));
        assert!(session.execute("file.save_as", &json!({"path": target.to_string_lossy(), "overwrite": true})).is_err());
        assert_eq!(std::fs::read(&source).unwrap(), original);
        assert_eq!(std::fs::read(&target).unwrap(), b"existing target");
        std::fs::remove_file(&target).unwrap();
        session.execute("file.save_as", &json!({"path": target.to_string_lossy()})).unwrap();
        assert_eq!(std::fs::read(&source).unwrap(), original, "the first save does not write a backup");
        assert!(session.execute("file.save", &json!({})).is_err(), "the next save would replace the original through its backup");
        assert_eq!(std::fs::read(&source).unwrap(), original);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Simulate a reader one version behind a new Parting Draft input. A native save
    /// preserves it, but a derivative of the visible solid would lose its taper.
    #[test]
    fn unread_parting_draft_input_protects_the_parameter_and_sibling_exports() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mold.sc");
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":40,"width":30,"height":30,"corner":[-20,-15,-10]})).unwrap();
        s.execute("parameters.add", &json!({"name":"back","expression":"6 deg"})).unwrap();
        s.execute("solid.parting_draft", &json!({"plane":"XY","angle":3,"method":"shrink"})).unwrap();
        let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        file["format"] = json!(solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1));
        let open = |v: &Value| Session::opened(Document::from_json(&v.to_string()).unwrap(), None);
        // A newer version by itself is fine.
        open(&file).execute("file.export", &json!({"path":path.with_extension("step")})).unwrap();
        file["features"][1]["future_angle"] = json!("2 * back");
        file["future_metadata"] = json!("front");
        let mut opened = open(&file);
        opened.execute("parameters.add", &json!({"name":"front","expression":"3 deg"})).unwrap();
        opened.execute("parameters.rename", &json!({"name":"front","new_name":"top_angle"})).unwrap();
        let rename = json!({"name":"back","new_name":"tilt"});
        let err = opened.execute("parameters.rename", &rename).unwrap_err();
        assert!(err.to_string().contains("unread input"), "{err}");
        for (ext, command) in [("step", "file.export_step"), ("stl", "file.export_stl"), ("3mf", "file.export_3mf")] {
            let sibling = path.with_extension(ext);
            for cmd in ["file.export", command] {
                let reply = opened.execute(cmd, &json!({"path":sibling})).unwrap();
                let warnings = reply["warnings"].as_array().unwrap();
                assert!(warnings.iter().any(|w| w.as_str().is_some_and(|line| line.contains("future_angle"))), "{reply}");
                assert!(std::fs::metadata(&sibling).unwrap().len() > 0);
            }
            std::fs::write(&sibling, b"previous export").unwrap();
        }
        let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = sent.clone();
        opened.easyprint_upload = Some(std::sync::Arc::new(move |_name, bytes| {
            log.lock().unwrap().push(bytes);
            Ok(())
        }));
        let bodies: Vec<String> = opened.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        let reply = opened.execute("file.open_in_easyprint", &json!({"consent":true,"bodies":bodies})).unwrap();
        let warnings = reply["warnings"].as_array().unwrap();
        assert!(warnings.iter().any(|w| w.as_str().is_some_and(|line| line.contains("future_angle"))), "{reply}");
        assert!(matches!(sent.lock().unwrap().as_slice(), [file] if !file.is_empty()), "{reply}");
        let reply = opened.execute("file.save_as", &json!({"path":path,"also_export":["step","stl","3mf"]})).unwrap();
        let exports = reply["also_exported"].as_array().unwrap();
        assert_eq!(exports.len(), 3);
        assert!(exports.iter().all(|e| e["error"].as_str().is_some_and(|s| s.contains("feature inputs"))), "{reply}");
        for ext in ["step", "stl", "3mf"] {
            assert_eq!(std::fs::read(path.with_extension(ext)).unwrap(), b"previous export");
        }
        let saved = solidcraft_io::read_design(&std::fs::read(path).unwrap()).unwrap();
        let raw: Value = serde_json::from_str(&saved.to_json()).unwrap();
        assert_eq!(raw["features"][1]["future_angle"], "2 * back");
        assert_eq!(raw["params"][0]["name"], "back");
    }

    #[test]
    fn a_newer_design_opens_and_saving_keeps_what_it_cant_read() {
        let dir = std::env::temp_dir().join(format!("sc_newer_design_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 2, "width": 3, "height": 4})).unwrap();
        let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let newer = solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1);
        file["format"] = json!(newer);
        let future = json!({"id": 900, "name": "Lattice1", "type": "gyroid_lattice", "cell": 2.5});
        file["features"].as_array_mut().unwrap().push(future.clone());
        file["future_section"] = json!([1, 2]);
        for name in ["newer.json", "newer.sc"] {
            let path = dir.join(name);
            let source = solidcraft_doc::Document::from_json(&file.to_string()).unwrap();
            let bytes = if name.ends_with(".sc") { solidcraft_io::write_design_container(&source).unwrap() } else { file.to_string().into_bytes() };
            std::fs::write(&path, bytes).unwrap();
            let path = path.to_string_lossy().to_string();
            let mut opened = Session::default();
            let reply = opened.execute("doc.open", &json!({"path": path})).unwrap();
            assert_eq!(reply["errors"], 1, "{reply}");
            assert_eq!(reply["features"], 2, "{reply}");
            assert!(reply["newer_file"]["not_understood"].to_string().contains("gyroid_lattice"), "{reply}");
            let first = reply["warnings"][0].as_str().unwrap();
            assert_eq!(
                first,
                format!(
                    "Saved by a newer SolidCraft (format {}, this version reads up to {}). If something's missing, update.",
                    solidcraft_doc::format::FORMAT + 1,
                    solidcraft_doc::format::FORMAT
                )
            );
            assert_eq!(opened.model.state().bodies.len(), 1, "the box still builds");
            let lattice = opened.doc.features.iter().position(|f| f.name == "Lattice1").unwrap();
            assert!(opened.model.results[lattice].error.as_deref().unwrap().contains("gyroid_lattice"));
            opened.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1})).unwrap();
            let saved = opened.execute("file.save", &json!({})).unwrap();
            assert_eq!(saved["kept_format"], json!(newer), "{saved}");
            assert!(saved.get("not_kept").is_none(), "{saved}");
            let mut again = Session::default();
            again.execute("doc.open", &json!({"path": path})).unwrap();
            assert_eq!(again.doc.features.len(), 3);
            assert_eq!(again.model.state().bodies.len(), 2);
            let written: Value = serde_json::from_str(&again.doc.to_json()).unwrap();
            assert_eq!(written["format"], json!(newer));
            assert_eq!(written["future_section"], json!([1, 2]));
            assert!(written["features"].as_array().unwrap().contains(&future));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #5467: a script, the CLI or the control channel never gets a prompt. A Save over a file
    /// another program or computer changed since it was opened is refused with an error naming
    /// `overwrite`, which replaces it; a design opened read-only only saves to another file.
    #[test]
    fn a_save_over_a_file_changed_on_disk_or_opened_read_only_is_refused() {
        let dir = std::env::temp_dir().join(format!("solidcraft-changed-on-disk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("Bracket.solidcraft");
        let a_str = a.to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("file.save_as", &json!({"path": a_str})).unwrap();
        assert!(!s.disk_changed());
        s.execute("file.save", &json!({})).unwrap();
        // Another computer writes the file.
        let mut other = Session::default();
        other.execute("doc.open", &json!({"path": a_str})).unwrap();
        other.execute("solid.sphere", &json!({"diameter": 4})).unwrap();
        other.execute("file.save", &json!({})).unwrap();
        assert!(s.disk_changed());
        s.execute("solid.sphere", &json!({"diameter": 6})).unwrap();
        let e = s.execute("file.save", &json!({})).unwrap_err().to_string();
        assert!(e.contains("changed by another program or computer") && e.contains("overwrite"), "{e}");
        assert!(s.is_dirty(), "nothing was saved");
        s.execute("file.save", &json!({"overwrite": true})).unwrap();
        assert!(!s.disk_changed() && !s.is_dirty());
        s.execute("file.save", &json!({})).unwrap();

        let mut ro = Session::default();
        let r = ro.execute("doc.open", &json!({"path": a_str, "read_only": true})).unwrap();
        assert_eq!(r["read_only"], json!(true));
        let e = ro.execute("file.save", &json!({"overwrite": true})).unwrap_err().to_string();
        assert!(e.contains("read-only"), "{e}");
        let b = dir.join("Bracket copy.solidcraft");
        ro.execute("file.save_as", &json!({"path": b.to_string_lossy()})).unwrap();
        assert!(!ro.read_only);
        ro.execute("file.save", &json!({})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Another program writes the design's file while a save of it is under way, after the check the
    /// save starts with: the save is refused as one that starts later is, and replaces neither that
    /// version nor the backup. `overwrite` still replaces it, and a file deleted meanwhile is
    /// written again.
    #[test]
    fn a_file_changed_while_its_design_is_being_saved_is_not_replaced() {
        use solidcraft_kernel::watch::{Watch, watching};

        /// The other program: acts once, when the save says it is writing its temporary file.
        struct Meanwhile<F>(std::sync::Mutex<Option<F>>);
        impl<F: FnOnce() + Send> Watch for Meanwhile<F> {
            fn cancelled(&self) -> bool {
                false
            }
            fn progress(&self, stage: &'static str, _: usize, _: usize) {
                if stage == "writing"
                    && let Some(act) = self.0.lock().unwrap().take()
                {
                    act();
                }
            }
        }
        fn meanwhile(act: impl FnOnce() + Send + 'static) -> std::sync::Arc<dyn Watch> {
            std::sync::Arc::new(Meanwhile(std::sync::Mutex::new(Some(act))))
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Bracket.sc");
        let backup = solidcraft_io::backup_path(&path);
        let theirs = b"the other program's version".to_vec();
        let writes = {
            let (path, theirs) = (path.clone(), theirs.clone());
            move || std::fs::write(path, theirs).unwrap()
        };
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        s.execute("file.save", &json!({})).unwrap();
        let first = std::fs::read(&backup).unwrap();
        s.execute("solid.sphere", &json!({"diameter": 4})).unwrap();

        let refused = watching(meanwhile(writes.clone()), || s.execute("file.save", &json!({})));
        assert_eq!(std::fs::read(&path).unwrap(), theirs, "the other program's version is not replaced");
        assert!(matches!(&refused, Err(EngineError::FileChangedOnDisk(p)) if std::path::Path::new(p) == path), "{refused:?}");
        assert_eq!(std::fs::read(&backup).unwrap(), first, "nor is the backup");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2, "no temporary file is left");
        assert!(s.is_dirty() && s.disk_changed(), "nothing was saved, and the next save is refused too");

        watching(meanwhile(writes.clone()), || s.execute("file.save", &json!({"overwrite": true}))).unwrap();
        assert_eq!(std::fs::read(&backup).unwrap(), theirs, "replaced as asked, and kept as the backup");
        assert!(!s.is_dirty() && !s.disk_changed());

        let gone = path.clone();
        watching(meanwhile(move || std::fs::remove_file(gone).unwrap()), || s.execute("file.save", &json!({}))).unwrap();
        assert!(path.is_file() && !s.disk_changed());

        s.execute("solid.sphere", &json!({"diameter": 5})).unwrap();
        let all = watching(meanwhile(writes), || s.execute("file.save_all", &json!({}))).unwrap();
        assert_eq!(
            (&all["saved_count"], &all["skipped"][0]["reason"], &all["skipped"][0]["error"]),
            (&json!(0), &json!("changed_on_disk"), &Value::Null)
        );
        assert_eq!(std::fs::read(&path).unwrap(), theirs);
    }

    /// A design whose file is read-only on disk opens read-only, as `read_only: true` does, and the
    /// reply says why; saving to its own file is refused and the file stays byte for byte, while
    /// Save As to another file works. A writable file opens as before (#35308).
    #[test]
    fn a_design_read_only_on_disk_opens_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("part.sc");
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("file.save_as", &json!({"path": own})).unwrap();

        let mut writable = Session::default();
        let r = writable.execute("doc.open", &json!({"path": own})).unwrap();
        assert!(r.get("read_only").is_none() && r.get("read_only_on_disk").is_none(), "{r}");
        assert!(!writable.read_only);

        let before = std::fs::read(&own).unwrap();
        let mut permissions = std::fs::metadata(&own).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&own, permissions.clone()).unwrap();
        let mut ro = Session::default();
        let r = ro.execute("doc.open", &json!({"path": own})).unwrap();
        assert_eq!((&r["read_only"], &r["read_only_on_disk"]), (&json!(true), &json!(true)), "{r}");
        assert!(ro.read_only);
        ro.execute("solid.sphere", &json!({"diameter": 4})).unwrap();
        let e = ro.execute("file.save", &json!({"overwrite": true})).unwrap_err().to_string();
        assert!(e.contains("read-only") && e.contains("file.save_as"), "{e}");
        assert_eq!(std::fs::read(&own).unwrap(), before, "the read-only file is untouched");
        let copy = dir.path().join("part copy.sc");
        ro.execute("file.save_as", &json!({"path": copy})).unwrap();
        assert!(!ro.is_dirty() && !ro.read_only && copy.is_file());

        // Asked for read-only, the reply has no reason of the disk's to give.
        let mut asked = Session::default();
        let r = asked.execute("doc.open", &json!({"path": own, "read_only": true})).unwrap();
        assert!(r["read_only"] == json!(true) && r.get("read_only_on_disk").is_none(), "{r}");

        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&own, permissions).unwrap();
    }

    /// A file marked read-only on disk (mode 444, or the read-only attribute on Windows) is never
    /// replaced by a save: it stays byte for byte, and Save As to another file still works. The
    /// same file made writable again saves as before.
    #[test]
    fn a_save_over_a_file_read_only_on_disk_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("part.sc");
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("file.save_as", &json!({"path": own})).unwrap();
        let before = std::fs::read(&own).unwrap();
        let mut permissions = std::fs::metadata(&own).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&own, permissions.clone()).unwrap();

        s.execute("solid.sphere", &json!({"diameter": 4})).unwrap();
        let e = s.execute("file.save", &json!({"overwrite": true})).unwrap_err().to_string();
        assert!(e.contains("read-only on disk") && e.contains("file.save_as"), "{e}");
        assert_eq!(std::fs::read(&own).unwrap(), before, "the read-only file is untouched");
        assert!(!solidcraft_io::safe_write::backup_path(&own).exists(), "no backup was written");
        assert!(s.is_dirty(), "nothing was saved");

        let copy = dir.path().join("part copy.sc");
        s.execute("file.save_as", &json!({"path": copy})).unwrap();
        assert!(!s.is_dirty() && copy.exists());

        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&own, permissions).unwrap();
        s.execute("file.save_as", &json!({"path": own})).unwrap();
        assert_ne!(std::fs::read(&own).unwrap(), before, "a writable file still saves");
    }

    /// The design's own file under another spelling (`dir/./part.sc`, and `PART.sc` where the file
    /// system ignores case) is still its own file: neither a read-only open nor a change made on
    /// disk is passed by.
    #[test]
    fn another_spelling_of_the_designs_own_file_is_refused_like_its_own_name() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("part.sc");
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("file.save_as", &json!({"path": own})).unwrap();
        let mut spellings = vec![dir.path().join(".").join("part.sc")];
        let upper = dir.path().join("PART.sc");
        if upper.exists() {
            spellings.push(upper);
        }

        let mut ro = Session::default();
        ro.execute("doc.open", &json!({"path": own, "read_only": true})).unwrap();
        ro.execute("solid.sphere", &json!({"diameter": 4})).unwrap();
        let mut changed = Session::default();
        changed.execute("doc.open", &json!({"path": own})).unwrap();
        changed.execute("solid.sphere", &json!({"diameter": 6})).unwrap();
        s.execute("solid.sphere", &json!({"diameter": 8})).unwrap();
        s.execute("file.save", &json!({})).unwrap();
        assert!(changed.disk_changed());
        let bytes = std::fs::read(&own).unwrap();

        for other in &spellings {
            for command in ["file.save", "file.save_as"] {
                let e = ro.execute(command, &json!({"path": other})).unwrap_err().to_string();
                assert!(e.contains("read-only"), "{command} {}: {e}", other.display());
                let e = changed.execute(command, &json!({"path": other})).unwrap_err().to_string();
                assert!(e.contains("changed by another program or computer"), "{command} {}: {e}", other.display());
                assert_eq!(std::fs::read(&own).unwrap(), bytes, "{command} {}", other.display());
            }
        }
        changed.execute("file.save_as", &json!({"path": spellings[0], "overwrite": true})).unwrap();
        assert!(!changed.disk_changed());
    }

    /// A sync service can change the timestamp alone. Only different bytes should need an overwrite.
    #[test]
    fn saving_a_synced_design_checks_a_same_length_edit_after_a_timestamp_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Synced.sc");
        let mut saved = Session::default();
        saved.execute("file.save_as", &json!({"path": path})).unwrap();
        let mut opened = Session::default();
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        // Two seconds also changes the timestamp on filesystems with coarse precision.
        let modified = path.metadata().unwrap().modified().unwrap() + std::time::Duration::from_secs(2);
        let retime = || std::fs::File::options().write(true).open(&path).unwrap().set_modified(modified).unwrap();
        retime();
        assert!(!saved.disk_changed(), "the bytes are the ones just saved");
        assert!(!opened.disk_changed(), "the bytes are the ones just opened");
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[0] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        retime();
        for session in [&mut saved, &mut opened] {
            let error = session.execute("file.save", &json!({})).unwrap_err();
            assert!(error.to_string().contains("overwrite"), "{error}");
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "the external edit survives");
        }

        bytes[0] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        retime();
        opened.execute("file.save", &json!({})).expect("the original bytes are back");
    }

    /// An agent's save into the system's temporary folder (the MCP server's scratch folder is
    /// in it) succeeds and warns that the design is not kept safe there, naming where to save it
    /// instead (#35583). The user's own save there, with no agent's scope, has no such warning.
    #[test]
    fn an_agents_save_into_the_temporary_folder_warns_that_it_is_not_kept() {
        use solidcraft_io::vfs;
        let dir = vfs::temp_dir().join(format!("solidcraft-mcp-save-warn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Bracket.sc").to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let warned = |r: &Value| r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|w| w.contains("temporary folder"));
        let agent = vfs::scoped(Some(vfs::PathScope::new([dir.clone()])), || s.execute("file.save", &json!({"path": path}))).unwrap();
        assert!(warned(&agent), "{agent}");
        let w = agent["warnings"][0].as_str().unwrap();
        assert!(w.contains("--allow-path") && w.contains("Storage Sense"), "{w}");
        assert!(std::path::Path::new(&path).is_file(), "the design is saved all the same");
        s.execute("solid.sphere", &json!({"diameter": 6})).unwrap();
        let user = s.execute("file.save", &json!({})).unwrap();
        assert!(!warned(&user), "{user}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A Save into a folder that refuses the write says "can't write <file>" once, keeps the
    /// file as it was and keeps the design unsaved.
    #[cfg(unix)]
    #[test]
    fn a_save_into_a_folder_that_refuses_it_says_so() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("solidcraft-save-refused-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("Bracket.solidcraft");
        let a_str = a.to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("file.save_as", &json!({"path": a_str})).unwrap();
        let saved = std::fs::read(&a).unwrap();
        s.execute("solid.sphere", &json!({"diameter": 6})).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        // Someone who may write anywhere (root) cannot be refused, so there is nothing to test.
        if std::fs::File::create(dir.join("probe")).is_ok() {
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let e = s.execute("file.save", &json!({"overwrite": true})).unwrap_err().to_string();
        assert!(e.starts_with("can't write ") && e.contains("Bracket.solidcraft") && e.contains("permission"), "{e}");
        assert_eq!(e.matches("Bracket.solidcraft").count(), 1, "the file is named once: {e}");
        assert_eq!(std::fs::read(&a).unwrap(), saved);
        assert!(s.is_dirty(), "nothing was saved");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        s.execute("file.save", &json!({"overwrite": true})).unwrap();
        assert!(!s.is_dirty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #30315: an exploded view shown only places the components on screen, so Save and Save As
    /// keep the model cache of the assembled design, the same one a save without the view keeps,
    /// with no warning. The file opens from that cache with the components in their own places.
    /// The file's picture is still left out while a view is shown: it is drawn from the placed
    /// meshes.
    #[test]
    fn a_save_with_an_exploded_view_shown_keeps_the_model_cache() {
        let dir = std::env::temp_dir().join(format!("solidcraft-exploded-cache-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |n: &str| dir.join(n).to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("component.create", &json!({"name": "A", "activate": true})).unwrap();
        s.execute("solid.box", &json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "A1"})).unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        s.execute("component.create", &json!({"name": "B", "activate": true})).unwrap();
        s.execute("solid.box", &json!({"corner": [20, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "B1"})).unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        s.execute("explode.create", &json!({"name": "Spread"})).unwrap();
        let assembled = s.execute("file.save_as", &json!({"path": path("assembled.sc")})).unwrap();
        assert!(assembled.get("cache_not_saved").is_none(), "{assembled}");
        s.execute("explode.show", &json!({"view": "Spread"})).unwrap();
        assert!(!s.pending_moves.is_empty() && !s.moved_uncaptured(), "an exploded view shown");
        let placements = |d: &Document| d.occurrences.iter().map(|o| (o.name.clone(), o.transform)).collect::<Vec<_>>();
        // Each body by name with its box rounded to 0.1 µm, in the model and placed in the world.
        let boxes = |bodies: &[solidcraft_doc::ModelBody]| {
            let r = |x: f64| (x * 1e4).round() / 1e4;
            let mut out: Vec<_> = bodies
                .iter()
                .map(|b| {
                    let bb = solidcraft_geom::MeshGeom::bounds(&*b.mesh());
                    (b.name.clone(), [r(bb.min.x), r(bb.min.y), r(bb.min.z), r(bb.max.x), r(bb.max.y), r(bb.max.z)])
                })
                .collect();
            out.sort_by(|a, b| a.0.cmp(&b.0));
            out
        };
        let opened = |file: &str| {
            let mut reopened = Session::default();
            reopened.execute("doc.open", &json!({"path": path(file)})).unwrap();
            reopened
        };
        let reference = opened("assembled.sc");
        let model_boxes = boxes(&reference.model.state().bodies);
        let world_boxes = boxes(&reference.world_state().unwrap().bodies);
        assert_eq!(model_boxes.len(), 2);
        for (cmd, file) in [("file.save_as", "exploded.sc"), ("file.save", "exploded.sc"), ("file.save_as", "exploded-as.sc")] {
            let saved = s.execute(cmd, &json!({"path": path(file)})).unwrap();
            assert!(saved.get("cache_not_saved").is_none() && saved.get("warnings").is_none(), "{cmd}: {saved}");
            let bytes = std::fs::read(path(file)).unwrap();
            let mut reader = solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(&bytes)).unwrap();
            assert!(reader.has_model_cache(), "{cmd}: the assembled model is kept");
            assert!(reader.thumbnail().is_none(), "{cmd}: the picture would show the view");
            let reopened = opened(file);
            assert_eq!(reopened.model.recomputed, 0, "{cmd}: opens from the cache");
            assert!(reopened.pending_moves.is_empty(), "{cmd}: the view is not shown");
            assert_eq!(placements(&reopened.doc), placements(&s.doc), "{cmd}: the components in their own places");
            assert_eq!(boxes(&reopened.model.state().bodies), model_boxes, "{cmd}: the same model as without the view");
            assert_eq!(boxes(&reopened.world_state().unwrap().bodies), world_boxes, "{cmd}: assembled, not apart");
        }
        // Send to App writes its copy the same way.
        let copy = design_copy_bytes(&s, "app.send", &path("copy.sc")).unwrap();
        assert!(solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(&copy)).unwrap().has_model_cache());
        // A view deleted while shown leaves its placements shown: still display only.
        s.execute("explode.delete", &json!({"view": "Spread"})).unwrap();
        assert!(!crate::cmd::motion::shows_exploded_view(&s), "the deleted view's placements match no view");
        assert_a_shown_view_saves_the_assembled_cache(&mut s, "deleted-view");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #30315: Undo puts a shown view's placements back, with the view's own record of them
    /// (`Session::exploded`); they are display only, so the save keeps the cache.
    #[test]
    fn a_view_shown_again_by_undo_saves_with_the_model_cache() {
        let mut s = Session::default();
        s.execute("component.create", &json!({"name": "A", "activate": true})).unwrap();
        s.execute("solid.box", &json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "A1"})).unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        s.execute("component.create", &json!({"name": "B", "activate": true})).unwrap();
        s.execute("solid.box", &json!({"corner": [20, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "B1"})).unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        s.execute("explode.create", &json!({"name": "Spread"})).unwrap();
        s.execute("explode.show", &json!({"view": "Spread"})).unwrap();
        s.execute("solid.box", &json!({"corner": [0, 40, 0], "length": 5, "width": 5, "height": 5, "body_name": "Extra"})).unwrap();
        s.execute("explode.show", &json!({})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.exploded == s.pending_moves && !s.pending_moves.is_empty(), "Undo shows the view's placements again");
        assert!(s.model.state().bodies.iter().all(|b| b.name != "Extra"), "the edit is undone");
        assert_a_shown_view_saves_the_assembled_cache(&mut s, "undo");
    }

    /// #9736: a component moved and not captured yet is a change the file doesn't hold. The
    /// design reads as unsaved, and Save and Save As refuse, naming the component, until the move
    /// is captured (then the file has it) or reverted (then the design is as saved).
    #[test]
    fn a_move_not_captured_is_unsaved_and_saving_waits_for_it() {
        let dir = std::env::temp_dir().join(format!("solidcraft-pending-move-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("two.sc").to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "BaseB"})).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 30, "corner": [15, 15, 10], "body_name": "ArmB"})).unwrap();
        s.execute("component.from_bodies", &json!({"bodies": ["BaseB", "ArmB"]})).unwrap();
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        assert!(!s.is_dirty());
        let arm = s.doc.occurrences.iter().find(|o| o.name.starts_with("ArmB")).unwrap().name.clone();
        let arm_x = |s: &Session| {
            let world = s.world_state().unwrap();
            let body = world.bodies.iter().find(|b| b.name.starts_with("ArmB")).unwrap();
            solidcraft_kernel::measure(&body.body).unwrap().centroid.x
        };
        for answer in ["component.revert_position", "component.capture_position"] {
            s.execute("occurrence.move", &json!({"occurrence": arm, "translate": [7, 0, 0], "capture": false})).unwrap();
            assert!(s.is_dirty(), "{answer}: the move is a change to save");
            for (cmd, p) in [("file.save", json!({})), ("file.save_as", json!({"path": dir.join("other.sc").to_string_lossy()}))] {
                let e = s.execute(cmd, &p).unwrap_err().to_string();
                assert!(e.contains(&arm) && e.contains("not captured") && e.contains("component.capture_position"), "{cmd}: {e}");
            }
            assert!(!dir.join("other.sc").exists(), "nothing written");
            s.execute(answer, &json!({})).unwrap();
            s.execute("file.save", &json!({})).unwrap();
            assert!(!s.is_dirty(), "{answer}");
        }
        let opened = Session::new(crate::io::read_design(&std::fs::read(&path).unwrap()).unwrap());
        assert!((arm_x(&opened) - 27.0).abs() < 1e-6, "the captured move is in the file: {}", arm_x(&opened));
        // An exploded view shown places the components only while it is shown: no change to
        // save, and the design saves as it is. A move on top of it is one.
        s.execute("explode.create", &json!({"name": "Apart", "moves": [{"occurrence": arm, "translate": [0, 0, 40]}]})).unwrap();
        s.execute("file.save", &json!({})).unwrap();
        s.execute("explode.show", &json!({"view": "Apart"})).unwrap();
        assert!(!s.pending_moves.is_empty() && !s.is_dirty(), "an exploded view shown");
        let saved = s.execute("file.save", &json!({})).unwrap();
        // The view is display only: the model the save keeps is the design's (#30315).
        assert!(saved.get("cache_not_saved").is_none() && saved.get("warnings").is_none(), "{saved}");
        s.execute("occurrence.move", &json!({"occurrence": arm, "translate": [5, 0, 0], "capture": false})).unwrap();
        assert!(s.is_dirty());
        assert!(s.execute("file.save", &json!({})).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "manual warmed engine save and provisional-open benchmark"]
    fn benchmark_warm_design_save_with_preview() {
        let target = std::env::var_os("CARGO_TARGET_DIR").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("target"));
        // The mesh storage fixture intentionally does not evaluate geometry. Use
        // original valid STEP boxes for the engine/display-cache measurement.
        let input = target.join("issue303-step.json");
        let doc = solidcraft_io::read_design(&std::fs::read(input).unwrap()).unwrap();
        let mut session = Session::new(doc);
        for body in &session.world_state().unwrap().bodies {
            body.mesh();
        }
        let mut samples = [Vec::new(), Vec::new()];
        for round in 0..9 {
            for index in if round % 2 == 0 { [0, 1] } else { [1, 0] } {
                let path = target.join(if index == 0 { "issue303-warm.json" } else { "issue303-warm.solidcraft" });
                let began = std::time::Instant::now();
                session.execute("file.save", &json!({"path":path,"preview":true,"cache":false})).unwrap();
                samples[index].push(began.elapsed().as_secs_f64() * 1000.0);
            }
        }
        for s in &mut samples {
            s.sort_by(f64::total_cmp);
        }
        let bytes = std::fs::read(target.join("issue303-warm.solidcraft")).unwrap();
        assert!(solidcraft_io::read_design_preview(&bytes).is_some());
        assert_eq!(solidcraft_io::read_design(&bytes).unwrap(), *session.doc);
        let mut reads = Vec::new();
        for _ in 0..9 {
            let began = std::time::Instant::now();
            assert!(solidcraft_io::read_design_preview(&bytes).is_some());
            reads.push(began.elapsed().as_secs_f64() * 1000.0);
        }
        reads.sort_by(f64::total_cmp);
        eprintln!(
            "warmed engine median atomic save ms json={:.3} container_with_preview={:.3}; preview_decode_ms={:.3}; container_bytes={}",
            samples[0][4],
            samples[1][4],
            reads[4],
            bytes.len()
        );
    }

    /// A design file whose model cache another build computed (an earlier version, or the same
    /// one on another platform) is evaluated again by `doc.open`, as before; the caller that asked
    /// is first given the design as that cache has it, view only: nothing that would change, save
    /// or export it runs, so a body another build computed is never saved as this build's.
    #[test]
    fn a_stale_model_cache_is_shown_view_only_while_the_open_rebuilds_the_design() {
        use std::io::{Read as _, Write as _};
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        let path = dir.path().join("stale.sc");
        s.execute("file.save", &json!({"path": path})).unwrap();
        let opening = |path: &std::path::Path| {
            let shown = std::sync::Arc::new(std::sync::Mutex::new(None));
            let given = shown.clone();
            let mut opened = Session {
                open_stale: Some(Box::new(move |provisional| {
                    if let Ok(mut slot) = given.lock() {
                        *slot = Some(provisional);
                    }
                })),
                ..Session::default()
            };
            opened.execute("doc.open", &json!({"path": path})).unwrap();
            let provisional = shown.lock().unwrap().take();
            (opened, provisional)
        };
        // This build's own cache is the model: nothing provisional is shown.
        let (current, provisional) = opening(&path);
        assert!(provisional.is_none());
        assert_eq!(current.model.last_recomputed, 0, "a current cache is adopted");
        // The same file with another build's evaluation key (`change` edits its manifest too).
        let saved = std::fs::read(&path).unwrap();
        let restamp = |at: &std::path::Path, change: &dyn Fn(&mut Value)| {
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&saved)).unwrap();
            let mut out = std::io::Cursor::new(Vec::new());
            let mut zip = zip::ZipWriter::new(&mut out);
            for i in 0..archive.len() {
                let mut entry = archive.by_index(i).unwrap();
                let name = entry.name().unwrap().to_string();
                let mut data = Vec::new();
                entry.read_to_end(&mut data).unwrap();
                if name == "cache/model.json" {
                    let mut manifest: Value = serde_json::from_slice(&data).unwrap();
                    manifest["evaluation"] = json!(format!("{}/x86_64-windows", "0".repeat(64)));
                    change(&mut manifest);
                    data = serde_json::to_vec(&manifest).unwrap();
                }
                zip.start_file(name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
                zip.write_all(&data).unwrap();
            }
            zip.finish().unwrap();
            std::fs::write(at, out.into_inner()).unwrap();
        };
        // A model of other features (ids this design does not have): its results are not taken, and its
        // final state is shown, a model that is never evaluated or kept.
        let other = dir.path().join("other-fingerprints.sc");
        restamp(&other, &|manifest| {
            for feature in manifest["model"]["features"].as_array_mut().unwrap() {
                feature["id"] = json!(999_999);
            }
        });
        let (_, shown) = opening(&other);
        let mut shown = shown.expect("its final state is shown");
        assert!(shown.provisional && shown.model.is_shown_only());
        assert_eq!(shown.world_state().unwrap().bodies.len(), 1);
        assert!(shown.model.saved(&shown.doc).is_none(), "nothing of it is ever kept as a model");
        shown.refresh();
        assert!(shown.model.is_shown_only(), "nor evaluated");
        // One this build cannot take as it is (other features) is shown view-only while the
        // open rebuilds the design; one it can take opens as it is
        // (`a_design_another_build_saved_opens_as_saved_at_once_and_rebuilds_beside_the_window`).
        restamp(&path, &|manifest| {
            for feature in manifest["model"]["features"].as_array_mut().unwrap() {
                feature["id"] = json!(999_999);
            }
        });
        let (opened, provisional) = opening(&path);
        let mut provisional = provisional.expect("the stale model is shown");
        // The open itself evaluated the design: the stale cache is not its model.
        assert!(!opened.provisional && !opened.read_only);
        let file = solidcraft_io::read_design_file_once(&path.to_string_lossy(), None::<fn(solidcraft_io::DesignPreview)>, false).unwrap();
        assert!(file.model.is_none() && file.stale.is_some(), "the stale cache is never the model: the open evaluates the design");
        assert!(provisional.provisional && provisional.read_only);
        assert_eq!(provisional.model.last_recomputed, 0, "showing it evaluated nothing");
        assert_eq!(provisional.path.as_deref(), Some(path.to_string_lossy().as_ref()));
        let shown = provisional.world_state().unwrap().bodies.len();
        assert_eq!(shown, opened.world_state().unwrap().bodies.len());
        assert!(provisional.execute("doc.info", &json!({})).is_ok(), "reading it is fine");
        let copy = dir.path().join("copy.sc");
        let stl = dir.path().join("copy.stl");
        for (command, params) in [
            ("solid.box", json!({"length": 1, "width": 1, "height": 1})),
            ("file.save", json!({})),
            ("file.save_as", json!({"path": copy})),
            ("file.export", json!({"path": stl})),
            ("inspect.minimum_radius", json!({})),
            ("selection.get", json!({})),
        ] {
            let refused = provisional.execute(command, &params).unwrap_err().to_string();
            assert!(refused.contains(crate::PROVISIONAL_REFUSAL), "{command}: {refused}");
        }
        assert!(!copy.exists() && !stl.exists());
        assert_eq!(provisional.world_state().unwrap().bodies.len(), shown);
    }

    /// Two ellipses crossed at right angles about one centre (a = 40, b = 20) cut a lens of area
    /// 4ab atan(b/a) and four lobes of (pi ab - lens) / 2 each. Builds before #29898 listed the
    /// lobes in an order the rounding of their areas decided, which changed with where they were
    /// drawn (recorded from such a build): about (0, 0) lens, +y, -x, -y, +x; about (100, 70)
    /// lens, +x, -y, -x, +y. An older design picking them by place takes the same lobes now
    /// (`format/pending/tied-profile-order.rs`).
    #[test]
    fn an_older_design_picking_lobes_by_place_takes_the_lobes_it_was_saved_with() {
        let (a, b) = (40.0_f64, 20.0_f64);
        let lens = 4.0 * a * b * solidcraft_math::det::atan(b / a);
        let lobe = (std::f64::consts::PI * a * b - lens) / 2.0;
        let open = |o: [f64; 2], first: Value, second: Value| {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY", "name": "E"})).unwrap();
            s.execute("sketch.ellipse", &json!({"center": o, "major": [o[0], o[1] + a], "minor_radius": b})).unwrap();
            s.execute("sketch.ellipse", &json!({"center": o, "major": [o[0] + a, o[1]], "minor_radius": b})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("solid.extrude", &json!({"sketch": "E", "profiles": [0], "distance": 40})).unwrap();
            s.execute("solid.extrude", &json!({"sketch": "E", "profiles": [0], "distance": 20, "operation": "join"})).unwrap();
            // As a build before the rewrite saved it: the picks by place.
            let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
            let features = file["features"].as_array_mut().unwrap();
            let n = features.len();
            features[n - 2]["profiles"] = json!({"type": "indices", "indices": first});
            features[n - 1]["profiles"] = json!({"type": "indices", "indices": second});
            // Saved before #29898: format 88, the last one folded before it merged.
            file["format"] = json!("solidcraft/88");
            file.as_object_mut().unwrap().remove("format_pending");
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("lobes.sc");
            std::fs::write(&path, file.to_string()).unwrap();
            let mut opened = Session::default();
            opened.execute("doc.open", &json!({"path": path})).unwrap();
            let st = opened.model.state();
            assert_eq!(st.bodies.len(), 1);
            let body = st.bodies[0].body.clone();
            let m = solidcraft_kernel::measure(&body).unwrap();
            (m.volume, m.centroid.x - o[0], m.centroid.y - o[1])
        };
        // About the origin: the lens with the -x and +x lobes 40 high, the -y lobe 20 high.
        let (volume, x, y) = open([0.0, 0.0], json!([0, 2, 4]), json!([3]));
        let want = 40.0 * (lens + 2.0 * lobe) + 20.0 * lobe;
        assert!((volume - want).abs() < 1e-6 * want, "volume {volume}, want {want}");
        assert!(x.abs() < 1e-6 && y < -1.0, "centre off by ({x}, {y})");
        // About (100, 70): the lens with the +x lobe 40 high, the -y lobe 20 high.
        let (volume, x, y) = open([100.0, 70.0], json!([0, 1]), json!([2]));
        let want = 40.0 * (lens + lobe) + 20.0 * lobe;
        assert!((volume - want).abs() < 1e-6 * want, "volume {volume}, want {want}");
        assert!(x > 1.0 && y < -1.0, "centre off by ({x}, {y}): the +x and -y lobes");
    }

    /// A design saved from 0.62.0 on (format 89 and later) saved its picks by place in the order
    /// after #29898, so they are kept as saved (`format/pending/tied-profile-order.rs`): two
    /// crossed ellipses about (100, 70), the picks [0, 1] and [2] as 0.62.0 saved them.
    #[test]
    fn a_design_saved_after_the_lobe_order_changed_keeps_its_picks_by_place() {
        let (a, b, o) = (40.0_f64, 20.0_f64, [100.0_f64, 70.0]);
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "E"})).unwrap();
        s.execute("sketch.ellipse", &json!({"center": o, "major": [o[0], o[1] + a], "minor_radius": b})).unwrap();
        s.execute("sketch.ellipse", &json!({"center": o, "major": [o[0] + a, o[1]], "minor_radius": b})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"sketch": "E", "profiles": [0], "distance": 40})).unwrap();
        s.execute("solid.extrude", &json!({"sketch": "E", "profiles": [0], "distance": 20, "operation": "join"})).unwrap();
        let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let features = file["features"].as_array_mut().unwrap();
        let n = features.len();
        features[n - 2]["profiles"] = json!({"type": "indices", "indices": [0, 1]});
        features[n - 1]["profiles"] = json!({"type": "indices", "indices": [2]});
        file["format"] = json!("solidcraft/89");
        file.as_object_mut().unwrap().remove("format_pending");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lobes.sc");
        std::fs::write(&path, file.to_string()).unwrap();
        let mut opened = Session::default();
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        let saved: Value = serde_json::from_str(&opened.doc.to_json()).unwrap();
        let features = saved["features"].as_array().unwrap();
        let n = features.len();
        assert_eq!(features[n - 2]["profiles"], json!({"type": "indices", "indices": [0, 1]}));
        assert_eq!(features[n - 1]["profiles"], json!({"type": "indices", "indices": [2]}));
    }

    /// Which lobe is at each place after the lens, for two crossed ellipses (half axes 40 and 20)
    /// about these centres.
    type Lobes = [([f64; 2], [&'static str; 4]); 5];

    /// Two ellipses about one centre make a lens, place 0, and four lobes of one area, which are at
    /// other places depending on who saved the design. Each lobe picked by its place is the one it
    /// was when saved (APP-196, behaviour decision 258). Which one that was was read off the body
    /// each release extrudes; for the test builds on scx it is the order their loops are found in.
    #[test]
    fn a_lobe_picked_by_its_place_is_the_one_it_was_when_saved() {
        const UNTIL_0_61: Lobes = [
            ([0.0, 0.0], ["+y", "-x", "-y", "+x"]),
            ([1.0, 0.0], ["+x", "+y", "-x", "-y"]),
            ([100.0, 70.0], ["+x", "-y", "-x", "+y"]),
            ([-35.0, 12.0], ["+x", "+y", "-y", "-x"]),
            ([137.31, -52.77], ["+x", "-y", "+y", "-x"]),
        ];
        const SINCE_0_62: Lobes = [
            ([0.0, 0.0], ["-x", "-y", "+x", "+y"]),
            ([1.0, 0.0], ["-y", "+y", "-x", "+x"]),
            ([100.0, 70.0], ["-x", "+x", "+y", "-y"]),
            ([-35.0, 12.0], ["-y", "+y", "-x", "+x"]),
            ([137.31, -52.77], ["+y", "-y", "+x", "-x"]),
        ];
        const TEST_BUILDS: Lobes = {
            const BY_LOOP: [&str; 4] = ["+y", "-x", "-y", "+x"];
            [([0.0, 0.0], BY_LOOP), ([1.0, 0.0], BY_LOOP), ([100.0, 70.0], BY_LOOP), ([-35.0, 12.0], BY_LOOP), ([137.31, -52.77], BY_LOOP)]
        };
        let now = solidcraft_doc::format::pending_names();
        let without = |names: &[&str]| -> Value { now.iter().filter(|n| !names.contains(&n.as_str())).cloned().collect::<Vec<_>>().into() };
        let format = solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT);
        let saved_by = [
            ("0.60.2", "solidcraft/88".to_string(), json!(["model-cache-surface-kind-and-sketch-frames", "step-node-occurrence-names"]), UNTIL_0_61),
            ("0.61.0", "solidcraft/88".into(), Value::Null, UNTIL_0_61),
            ("0.62.0", "solidcraft/89".into(), Value::Null, SINCE_0_62),
            ("0.64.0", "solidcraft/91".into(), Value::Null, SINCE_0_62),
            ("0.76.0", "solidcraft/105".into(), Value::Null, SINCE_0_62),
            ("0.77.0", "solidcraft/107".into(), Value::Null, SINCE_0_62),
            ("a build of main after 0.77.0", format.clone(), without(&["tied-profile-order", "tied-profiles-largest-first"]), SINCE_0_62),
            ("a test build on scx", format.clone(), without(&["tied-profiles-largest-first"]), TEST_BUILDS),
            ("this build", format, without(&[]), SINCE_0_62),
        ];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lobe.sc");
        for (by, format, pending, lobes) in saved_by {
            for (o, sides) in lobes {
                let mut s = Session::default();
                s.execute("sketch.create", &json!({"plane": "XY", "name": "E"})).unwrap();
                s.execute("sketch.ellipse", &json!({"center": o, "major": [o[0], o[1] + 40.0], "minor_radius": 20})).unwrap();
                s.execute("sketch.ellipse", &json!({"center": o, "major": [o[0] + 40.0, o[1]], "minor_radius": 20})).unwrap();
                s.execute("sketch.finish", &json!({})).unwrap();
                s.execute("solid.extrude", &json!({"sketch": "E", "profiles": [0], "distance": 5})).unwrap();
                let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
                file["format"] = json!(format);
                file.as_object_mut().unwrap().remove("format_pending");
                if !pending.is_null() {
                    file["format_pending"] = pending.clone();
                }
                for (place, side) in (1..).zip(sides) {
                    file["features"].as_array_mut().unwrap().last_mut().unwrap()["profiles"] = json!({"type": "indices", "indices": [place]});
                    std::fs::write(&path, file.to_string()).unwrap();
                    let mut opened = Session::default();
                    opened.execute("doc.open", &json!({"path": path})).unwrap();
                    let lobe = opened.model.state().bodies[0].body.clone();
                    let c = solidcraft_kernel::measure(&lobe).unwrap().centroid;
                    let d = (c.x - o[0], c.y - o[1]);
                    let is = if d.0.abs() > d.1.abs() {
                        if d.0 > 0.0 { "+x" } else { "-x" }
                    } else if d.1 > 0.0 {
                        "+y"
                    } else {
                        "-y"
                    };
                    assert_eq!(is, side, "saved by {by}, about {o:?}, place {place}: the lobe's middle is {d:?} from the centre");
                    // Saved again by this build, it stays that lobe.
                    if place == 1 {
                        std::fs::write(&path, opened.doc.to_json()).unwrap();
                        let mut again = Session::default();
                        again.execute("doc.open", &json!({"path": path})).unwrap();
                        let c2 = solidcraft_kernel::measure(&again.model.state().bodies[0].body.clone()).unwrap().centroid;
                        assert!((c2.x - c.x).abs() < 1e-6 && (c2.y - c.y).abs() < 1e-6, "saved by {by}, opened again: {c2:?}, not {c:?}");
                    }
                }
            }
        }
    }

    /// A design by a release of format `format` that extrudes the region at `place` of a sketch: a
    /// circle of radius `big` about the origin and one of radius `small` about each of `centres`.
    fn rim_design(big: f64, small: f64, centres: &[[f64; 2]], place: usize, format: u32) -> Value {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "R"})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [0, 0], "radius": big})).unwrap();
        for c in centres {
            s.execute("sketch.circle.center", &json!({"center": c, "radius": small})).unwrap();
        }
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"sketch": "R", "profiles": [place], "distance": 5})).unwrap();
        let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        file["format"] = json!(format!("solidcraft/{format}"));
        file.as_object_mut().unwrap().remove("format_pending");
        file["features"].as_array_mut().unwrap().last_mut().unwrap()["profiles"] = json!({"type": "indices", "indices": [place]});
        file
    }

    /// Circles on the rim of a larger one, cut by it into pieces of one size. Until 0.63.0 the
    /// system's maths library decided their order, and the design does not say which that was. A
    /// piece picked by its place is the one 0.62.0 had there on Linux (the middles were read off
    /// what it extrudes), and the feature says to check it where 0.64.0's own library gives another
    /// piece, at the piece picked; where both give the same one, nothing is said (APP-196).
    #[test]
    fn a_region_that_the_maths_libraries_place_differently_is_said_to_be_checked() {
        use solidcraft_math::det::DetMath as _;
        let six = [[105.0, 147.0], [-105.0, 147.0], [105.0, -147.0], [-105.0, -147.0], [147.0, 105.0], [-147.0, 105.0]];
        let other = [[46.0, 176.0], [-46.0, 176.0], [46.0, -176.0], [-46.0, -176.0], [176.0, 46.0], [-176.0, 46.0]];
        let words = "Extrude1 picks a region by its number, and several regions here have the same size. Check that it's the right one.";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rim.sc");
        let open = |file: String| {
            std::fs::write(&path, file).unwrap();
            let mut s = Session::default();
            s.execute("doc.open", &json!({"path": path})).unwrap();
            s
        };
        let cases: [(f64, f64, &[[f64; 2]], u32, usize, [f64; 2], bool); 6] = [
            (181.0, 8.6, &six, 89, 7, [105.0, -147.0], true),
            (181.0, 8.6, &six, 90, 8, [-105.0, 147.0], true),
            (181.0, 8.6, &six, 91, 7, [-105.0, 147.0], false),
            (182.0, 4.2, &other, 89, 1, [176.0, 46.0], false),
            (182.0, 4.2, &other, 90, 9, [46.0, -176.0], false),
            (182.0, 4.2, &other, 91, 4, [46.0, 176.0], false),
        ];
        for (big, small, centres, format, place, on, told) in cases {
            let case = format!("format {format}, radius {big}, place {place}");
            let s = open(rim_design(big, small, centres, place, format).to_string());
            let c = solidcraft_kernel::measure(&s.model.state().bodies[0].body.clone()).unwrap().centroid;
            assert!((c.x - on[0]).det_hypot(c.y - on[1]) < small, "{case}: the piece is at ({}, {}), not at {on:?}", c.x, c.y);
            let r = s.model.results.last().unwrap();
            assert_eq!(r.warning.as_deref(), told.then_some(words), "{case}");
            let at = r.location.as_ref().and_then(|l| l.point);
            assert_eq!(at.is_some(), told, "{case}: {at:?}");
            if let Some([x, y, z]) = at {
                // Inside the piece: in the small circle, and on the piece's own side of the rim.
                assert!((x - on[0]).det_hypot(y - on[1]) < small && z.abs() < 1e-9, "{case}: {at:?}");
                assert_eq!(x.det_hypot(y) > big, c.x.det_hypot(c.y) > big, "{case}: {at:?}");
                // Saved again, its place is today's, and nothing is left to check.
                let again = open(s.doc.to_json());
                let c2 = solidcraft_kernel::measure(&again.model.state().bodies[0].body.clone()).unwrap().centroid;
                assert!((c2.x - c.x).det_hypot(c2.y - c.y) < 1e-6, "{case}, opened again");
                assert_eq!(again.model.results.last().unwrap().warning, None, "{case}, opened again");
            }
        }
    }

    /// An outline that crosses itself in the origin gives two triangles that touch there, one of
    /// them larger by 2^-22 in each direction, which is well within the tolerance that calls two
    /// areas one size. One Extrude makes a body of each and names them in the order the regions are
    /// listed in, largest first, so Body2 is the smaller triangle, whichever side it is on. A
    /// design without saved bodies that moves Body2 up by 50 moves that one (APP-196).
    #[test]
    fn the_second_body_of_two_regions_of_one_size_is_the_smaller_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("crossed.sc");
        let more = 1.0 + 2.0_f64.powi(-22);
        // The half that is larger, and the lowest corner of the other one, 50 up.
        for (left, right, corner) in [(1.0, more, [-8.0, -4.0, 50.0]), (more, 1.0, [0.0, -4.0, 50.0])] {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY", "name": "X"})).unwrap();
            let outline = [[-8.0 * left, -4.0 * left], [8.0 * right, 4.0 * right], [8.0 * right, -4.0 * right], [-8.0 * left, 4.0 * left]];
            s.execute("sketch.line", &json!({"points": outline, "closed": true})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("solid.extrude", &json!({"sketch": "X", "distance": 2})).unwrap();
            s.execute("solid.move", &json!({"bodies": ["Body2"], "translate": [0, 0, 50]})).unwrap();
            for format in [88, 89, 90, 91, 98, 107] {
                let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
                file["format"] = json!(format!("solidcraft/{format}"));
                file.as_object_mut().unwrap().remove("format_pending");
                std::fs::write(&path, file.to_string()).unwrap();
                let mut opened = Session::default();
                opened.execute("doc.open", &json!({"path": path})).unwrap();
                let state = opened.model.state();
                assert_eq!(state.bodies.len(), 2, "format {format}, left {left}, right {right}");
                let moved = solidcraft_kernel::measure(&state.body("Body2").unwrap().body.clone()).unwrap().bbox.min;
                let off = (moved.x - corner[0]).abs().max((moved.y - corner[1]).abs()).max((moved.z - corner[2]).abs());
                assert!(off < 1e-9, "format {format}, left {left}, right {right}: Body2 is at {moved:?}, not at {corner:?}");
            }
        }
    }

    /// Three diameters cut a disc into six sectors, two and two of one area. A design from before
    /// 0.62.0 (format 36) turns the second of them a whole turn about one of the diameters. That
    /// sector lies between the first two diameters, on the side where 0.61.0 built it; the one
    /// across the centre gives the same volume with its middle on the other side (APP-196).
    /// The sector covers the polar angles `from` to `to` about the axis, so its solid measures
    /// 2/3 pi r^3 (cos from - cos to), and its middle lies along the axis by its first moment,
    /// pi/4 r^4 (cos^2 from - cos^2 to), over that.
    #[test]
    fn an_older_revolve_of_a_sector_picked_by_place_stays_on_its_side() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/revolve-360-join-other-axis.sc");
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
        let body = s.model.state().bodies[0].body.clone();
        let m = solidcraft_kernel::measure(&body).unwrap();
        // The far ends of the diameters `l1` and `l2`, and the start of `l3`, the axis.
        let r = 12.5_f64;
        let unit = |x: f64, y: f64| (x / r, y / r);
        let (l1, l2, axis) = (
            unit(12.499_375_046_871_092, 0.124_993_750_468_775_91),
            unit(0.123_756_310_495_097_79, 12.499_387_360_011_395),
            unit(9.304_772_414_970_133, -8.346_928_195_786_212),
        );
        let along = |d: (f64, f64)| d.0 * axis.0 + d.1 * axis.1;
        let (from, to) = (along(l1), along(l2));
        let pi = std::f64::consts::PI;
        let volume = 2.0 / 3.0 * pi * r.powi(3) * (from - to);
        let middle = pi / 4.0 * r.powi(4) * (from * from - to * to) / volume;
        assert!((m.volume - volume).abs() < 1e-6 * volume, "volume {}, want {volume}", m.volume);
        assert!(middle > 0.3, "the two sides are told apart: {middle}");
        let got = along((m.centroid.x, m.centroid.y));
        assert!((got - middle).abs() < 1e-6, "the middle is {got} along the axis, want {middle}");
    }

    /// An older design holding a name with a number in it (`#2`, as a numbered reference's) is
    /// evaluated as it is read, to rewrite its numbered references to today's numbers (`format/pending/exact-piece-numbers.rs`). `doc.open` and
    /// the window's stepped open take that evaluation as the design's, so opening it builds each
    /// feature once, and gives the bodies a design opened without the rewrite's results does.
    #[test]
    fn opening_a_design_with_numbered_references_builds_each_feature_once() {
        let dir = tempfile::tempdir().unwrap();
        let kind = |v: Value| -> solidcraft_doc::FeatureKind { serde_json::from_value(v).unwrap() };
        let mut doc = solidcraft_doc::Document::new("numbered");
        let add = |doc: &mut solidcraft_doc::Document, v: Value| {
            doc.add_feature(kind(v), None).unwrap();
        };
        add(&mut doc, json!({"type": "box", "corner": [-20.0, -20.0, 0.0], "length": "40", "width": "40", "height": "10", "operation": "new_body"}));
        add(&mut doc, json!({"type": "torus", "center": [0.0, 0.0, 10.0], "major": "8", "minor": "3", "operation": "cut"}));
        add(&mut doc, json!({"type": "fillet", "edges": [[20.0, 20.0, 5.0]], "radius": "0.5"}));
        add(&mut doc, json!({"type": "box", "corner": [30.0, 0.0, 0.0], "length": "5", "width": "5", "height": "5", "operation": "new_body"}));
        // A name with a number in it, as a numbered reference's (`F1:top#2`).
        doc.features[2].name = "Round #2".into();
        let n = doc.features.len();
        // As a build before the rewrite saved it.
        let mut file: Value = serde_json::from_str(&doc.to_json()).unwrap();
        let pending: Vec<String> = solidcraft_doc::format::pending_names().into_iter().filter(|n| n != "exact-piece-numbers").collect();
        file["format_pending"] = json!(pending);
        let volumes = |m: &solidcraft_doc::Model| -> Vec<(String, f64)> {
            m.state().bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).unwrap().volume)).collect()
        };
        let mut fresh = solidcraft_doc::Model::new();
        fresh.no_cache = true;
        fresh.evaluate(&solidcraft_doc::Document::from_json(&file.to_string()).unwrap());
        let want = volumes(&fresh);
        let errors = |m: &solidcraft_doc::Model| m.results.iter().map(|r| r.error.clone()).collect::<Vec<_>>();
        for stepped in [false, true] {
            let path = dir.path().join(if stepped { "stepped.sc" } else { "opened.sc" });
            std::fs::write(&path, file.to_string()).unwrap();
            let built = solidcraft_doc::features_built_here();
            let mut s = Session::default();
            // Not from a model an earlier open kept: the open evaluates the design.
            let p = json!({"path": path, "reuse_import": false});
            if stepped {
                let mut steps = super::open_steps::OpenSteps::start(&p, solidcraft_kernel::Validation::default()).unwrap().unwrap();
                while steps.step() {}
                steps.finish(&mut s).unwrap();
            } else {
                s.execute("doc.open", &p).unwrap();
            }
            assert_eq!(solidcraft_doc::features_built_here() - built, n, "stepped {stepped}: each feature is built once");
            assert_eq!(errors(&s.model), errors(&fresh));
            let got = volumes(&s.model);
            assert_eq!(got.len(), want.len());
            for (g, w) in got.iter().zip(&want) {
                assert_eq!(g.0, w.0);
                assert!((g.1 - w.1).abs() <= 1e-12 * w.1.abs(), "{g:?} {w:?}");
            }
        }
    }

    /// No copy is made of an opened model whose sketches alone are more than a copy holds
    /// (#37011): it took several times the memory of the open, and was then not kept. One the
    /// limit has room for is made as before.
    #[test]
    fn no_copy_is_made_of_a_model_whose_sketches_are_too_large_to_keep() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.line", &json!({"points": [[0, 0], [40, 10]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        let (saved, _) = saved_geometry_now(&s, &s.doc).expect("an ordinary design is kept");
        let sketches = saved.records["sketches"].as_array().unwrap();
        let text: usize = sketches.iter().map(|r| serde_json::to_vec(&r["sketch"]).unwrap().len()).sum();
        assert!(!sketches.is_empty() && text > 0);
        assert!(kept_copy(&s, &s.doc, text).is_some(), "the sketches are just what the limit allows");
        assert!(kept_copy(&s, &s.doc, text - 1).is_none(), "the sketches alone are past the limit");
        // Nor does a save put such a model together: its file has none, as before.
        assert!(saved_geometry_within(&s, &s.doc, text).is_some());
        assert!(saved_geometry_within(&s, &s.doc, text - 1).is_none());
    }

    /// A design whose file keeps no model this build takes (saved without one, or another build
    /// saved it and a feature failed there) is rebuilt on its first open only: that open keeps
    /// the model in the local cache, and every later open in this build takes it, evaluating
    /// nothing, as `doc.open` and the stepped open both do. The file is never written, the design
    /// opens unchanged, and an edit to the design (its document) is another design, rebuilt again.
    #[test]
    fn a_design_rebuilt_on_open_opens_from_the_kept_model_the_next_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 50, "operation": "join"})).unwrap();
        let mut saved = s.model.saved(&s.doc).unwrap();
        saved.records["features"][1]["error"] = json!("it failed in that build");
        let path = with_stale_model(dir.path(), "older-build.sc", &s.doc, &saved);
        let bytes = std::fs::read(&path).unwrap();
        let open = |path: &std::path::Path| {
            let mut opened = Session::default();
            opened.execute("doc.open", &json!({"path": path})).unwrap();
            opened
        };
        let first = open(&path);
        assert!(first.model.recomputed > 0, "the first open rebuilds the design");
        assert!(!first.is_dirty(), "rebuilding it changes nothing in the design");
        for _ in 0..2 {
            let again = open(&path);
            assert_eq!(again.model.recomputed, 0, "a reopen takes the kept model and evaluates nothing");
            assert!(!again.is_dirty());
            assert_eq!(volumes(&again), volumes(&first));
        }
        // The stepped open takes it too.
        let mut steps = super::open_steps::OpenSteps::start(&json!({"path": path}), solidcraft_kernel::Validation::default()).unwrap().unwrap();
        assert!(steps.done(), "nothing is left to evaluate");
        assert!(steps.take_provisional().is_none(), "nor is a stale model shown meanwhile");
        let mut stepped = Session::default();
        steps.finish(&mut stepped).unwrap();
        assert_eq!(stepped.model.recomputed, 0);
        assert_eq!(volumes(&stepped), volumes(&first));
        // Asked not to reuse it, the open rebuilds the design.
        let mut fresh = Session::default();
        fresh.execute("doc.open", &json!({"path": path, "reuse_import": false})).unwrap();
        assert!(fresh.model.recomputed > 0);
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "the design file is never written");
        // The same file name with another design in it is rebuilt.
        let mut other = Session::default();
        other.execute("solid.box", &json!({"length": 3, "width": 3, "height": 3})).unwrap();
        let path = dir.path().join("older-build.sc");
        other.execute("file.save", &json!({"path": path, "cache": false})).unwrap();
        let changed = open(&path);
        assert!(changed.model.recomputed > 0, "another design is rebuilt");
        assert_eq!(volumes(&changed).len(), 1);
    }

    /// #40124: a chamfer on the upper end of a two-sided extrude, named F10:bottom#2
    /// before format 52. Settling the pick on open must not rebuild the chamfer on every reopen.
    fn reopen_old_cap_chamfer(distance: &str, fails: bool) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("post.json");
        let fixture = include_bytes!("../tests/fixtures/two-sided-caps-0.18.2.sc");
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(fixture)).unwrap();
        let mut design: Value = serde_json::from_reader(zip.by_name("document.json").unwrap()).unwrap();
        // Keep the post, replace its round with a chamfer on the same edge, then make a second post.
        design["features"].as_array_mut().unwrap().retain(|f| (9..=13).contains(&f["id"].as_u64().unwrap()));
        let chamfer = &mut design["features"][2];
        chamfer.as_object_mut().unwrap().remove("radius");
        chamfer["type"] = json!("chamfer");
        chamfer["name"] = json!("Chamfer");
        chamfer["distance"] = json!(distance);
        std::fs::write(&path, design.to_string()).unwrap();
        let open = || {
            let mut s = Session::default();
            s.execute("doc.open", &json!({"path": path})).unwrap();
            assert_eq!(s.model.result(11).unwrap().error.is_some(), fails);
            assert!(s.model.results.iter().all(|r| r.id == 11 || r.error.is_none()));
            assert_eq!(s.doc.feature(11).unwrap().edge_names, ["F10:side:l2|F10:top"]);
            assert!(!s.is_dirty());
            s
        };
        let first = open();
        assert!(first.model.recomputed > 0);
        let reopens = [open(), open()];
        for s in &reopens {
            assert_eq!(volumes(s), volumes(&first));
        }
        assert_eq!(reopens.each_ref().map(|s| s.model.recomputed), [0, 0]);
        let steps = super::open_steps::OpenSteps::start(&json!({"path": path}), solidcraft_kernel::Validation::default()).unwrap().unwrap();
        assert!(steps.done());
        let mut stepped = Session::default();
        steps.finish(&mut stepped).unwrap();
        assert_eq!(stepped.model.recomputed, 0);
        assert_eq!(stepped.doc.feature(11), first.doc.feature(11));
        assert_eq!(volumes(&stepped), volumes(&first));
    }

    /// #36528: each way a design opens gives a step on an older build's name for a face beside a round
    /// the name of today, whether its joins' pieces are still to be named too or, as in a design 0.73.0
    /// saved, are not. The step copies the top of a 40 x 30 mm block less its round of 2: 38 x 30 mm^2.
    /// Where only the pieces are still to be named, no round's name is looked at. Opening leaves
    /// nothing to save.
    #[test]
    fn each_way_of_opening_gives_round_faces_their_names_of_today() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "Body1"})).unwrap();
        s.execute("solid.fillet", &json!({"edges": [[40, 15, 10]], "radius": 2})).unwrap();
        let copy = json!({"faces": [[20, 15, 10]], "distance": 0, "body": "Body1", "body_name": "Copy", "name": "Copied"});
        s.execute("surface.offset", &copy).unwrap();
        let validation = solidcraft_kernel::Validation::default();
        for (rounds, pieces) in [(true, false), (true, true), (false, true)] {
            let mut doc = (*s.doc).clone();
            let copied = doc.features.iter_mut().find(|f| f.name == "Copied").unwrap();
            assert_eq!(copied.face_names, ["F1:+z"]);
            copied.face_names = vec!["F2:blend(F1:+x|F1:+z)#3".to_string()];
            let named = if rounds { ["F1:+z".to_string()] } else { [copied.face_names[0].clone()] };
            (doc.rounds_named_before, doc.pieces_named_before) = (rounds, pieces);
            let bytes = solidcraft_io::write_design_container(&doc).unwrap();
            let dir = tempfile::tempdir().unwrap();
            for way in ["command", "stepped", "headless"] {
                let path = dir.path().join(format!("{way}.sc"));
                std::fs::write(&path, &bytes).unwrap();
                let params = json!({"path": path});
                // Opened again, it is the same: the file still has the older name.
                for time in ["first", "again"] {
                    let mut opened = Session::default();
                    match way {
                        "command" => drop(opened.execute("doc.open", &params).unwrap()),
                        "stepped" => {
                            let mut steps = super::open_steps::OpenSteps::start(&params, validation).unwrap().unwrap();
                            while steps.step() {}
                            steps.finish(&mut opened).unwrap();
                        }
                        _ => opened = Session::opened_container_at(&bytes, path.to_str().unwrap(), validation, true).unwrap().0,
                    }
                    let what = format!("{way}, {time}, rounds: {rounds}, pieces: {pieces}");
                    let step = opened.doc.find_feature("Copied").unwrap();
                    assert_eq!(step.face_names, named, "{what}");
                    if rounds {
                        assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{what}");
                        let area = solidcraft_kernel::measure(&opened.model.state().body("Copy").unwrap().body).unwrap().area;
                        assert!((area - 38.0 * 30.0).abs() < 1e-6, "{what}: {area}");
                    }
                    assert!(!opened.doc.rounds_named_before && !opened.doc.pieces_named_before, "{what}");
                    assert!(!opened.is_dirty() && opened.undo.is_empty(), "{what}");
                }
            }
        }
    }

    #[test]
    fn an_old_cap_chamfer_reopens_from_cache() {
        reopen_old_cap_chamfer("2", false);
    }

    #[test]
    fn a_failed_old_cap_chamfer_reopens_from_cache() {
        reopen_old_cap_chamfer("50", true);
    }

    #[test]
    fn a_headless_open_reuses_the_model_with_settled_cap_names() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("posts.sc");
        let bytes = include_bytes!("../tests/fixtures/two-sided-caps-0.18.2.sc");
        let open = || Session::opened_container_at(bytes, path.to_str().unwrap(), solidcraft_kernel::Validation::default(), true).unwrap().0;
        let first = open();
        assert!(first.model.recomputed > 0);
        assert!(first.doc.features.iter().all(|f| f.old_cap_names.is_empty()));
        let again = open();
        assert_eq!(again.model.recomputed, 0);
        assert_eq!(again.doc.features, first.doc.features);
        assert_eq!(volumes(&again), volumes(&first));
    }

    fn post_with_old_cap_pick() -> Document {
        let bytes = include_bytes!("../tests/fixtures/two-sided-caps-0.18.2.sc");
        let mut doc = solidcraft_io::read_design_with_model(bytes).unwrap().0;
        doc.features.retain(|f| (9..=11).contains(&f.id));
        assert!(!doc.feature(11).unwrap().old_cap_names.is_empty());
        doc
    }

    #[test]
    fn an_old_cap_pick_reopens_with_linked_bodies_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("part.sc");
        let path = dir.path().join("assembly.sc");
        let mut source = Session::default();
        source.execute("solid.box", &json!({"length": 2, "width": 3, "height": 4})).unwrap();
        source.execute("file.save", &json!({"path": part})).unwrap();
        let post = post_with_old_cap_pick();
        let mut assembly = Session::opened(post.clone(), None);
        assembly.execute("component.insert_design", &json!({"path": part})).unwrap();
        assembly.execute("file.save", &json!({"path": path, "linked_bodies": false})).unwrap();
        // Inserting the link settled the pick. Put the original pick back in the file.
        let mut doc = solidcraft_io::read_design_with_model(&std::fs::read(&path).unwrap()).unwrap().0;
        assert!(doc.linked_bodies_left_out);
        doc.feature_mut(11).unwrap().clone_from(post.feature(11).unwrap());
        let bytes = solidcraft_io::write_design_container(&doc).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let params = json!({"path": path});
        let open = || {
            let mut s = Session::default();
            s.execute("doc.open", &params).unwrap();
            s
        };
        let first = open();
        assert!(first.model.recomputed > 0);
        assert_eq!(first.model.state().bodies.len(), 2);
        assert!(first.doc.feature(11).unwrap().old_cap_names.is_empty());
        let validation = first.validation();
        let steps = super::open_steps::OpenSteps::start(&params, validation).unwrap().unwrap();
        assert!(steps.done());
        let mut stepped = Session::default();
        steps.finish(&mut stepped).unwrap();
        let headless = Session::opened_container_at(&bytes, path.to_str().unwrap(), validation, true).unwrap().0;
        for reopened in [open(), stepped, headless] {
            assert_eq!(reopened.model.recomputed, 0);
            assert_eq!(reopened.doc.feature(11), first.doc.feature(11));
            assert_eq!(volumes(&reopened), volumes(&first));
            assert!(!reopened.is_dirty());
        }
    }

    #[test]
    fn an_old_cap_pick_replaces_a_model_cached_before_settlement() {
        let dir = tempfile::tempdir().unwrap();
        let validation = solidcraft_kernel::Validation::default();
        let before = Session::opened_at(post_with_old_cap_pick(), None, None);
        let bytes = solidcraft_io::write_design_container(&before.doc).unwrap();
        let saved = before.model.saved(&before.doc).unwrap();
        for name in ["command.sc", "stepped.sc", "headless.sc"] {
            let path = dir.path().join(name);
            std::fs::write(&path, &bytes).unwrap();
            let path = path.to_str().unwrap();
            let (mut doc, _, key) = solidcraft_io::read_design_for_rebuild(&bytes, true).unwrap();
            let kept = OpenedEvaluation::find(path, key.as_deref(), false, false, &mut doc, validation).unwrap();
            kept.cache.write(&kept.key, &before.doc, &saved, &json!({})).unwrap();
            let (_, current, checked) = kept.cache.read_design_with_model(&kept.key).unwrap();
            assert!(current && checked.is_current(&doc));
            let params = json!({"path": path});
            let mut opened = Session::default();
            match name {
                "stepped.sc" => {
                    let steps = super::open_steps::OpenSteps::start(&params, validation).unwrap().unwrap();
                    assert!(steps.done());
                    steps.finish(&mut opened).unwrap();
                }
                "headless.sc" => opened = Session::opened_container_at(&bytes, path, validation, true).unwrap().0,
                _ => {
                    opened.execute("doc.open", &params).unwrap();
                }
            }
            assert!(opened.doc.feature(11).unwrap().old_cap_names.is_empty());
            assert!(opened.model.recomputed > 0);
            for _ in 0..2 {
                let mut again = Session::default();
                again.execute("doc.open", &params).unwrap();
                assert_eq!(again.model.recomputed, 0, "{name}");
                assert_eq!(again.doc.feature(11), opened.doc.feature(11));
                assert!(!again.is_dirty());
            }
        }
    }

    /// A design saved before its joined patterns were marked (#36370), or before its bodies' names
    /// were stored (#6403), gets both as it opens. Its file has neither, and the next open still
    /// takes the model kept for it, whichever way either opens it, with the same names (#38967).
    /// Only where the open stores which piece of a body a cut or a join split keeps the name is it
    /// rebuilt each time: a kept model does not say that.
    #[test]
    fn a_design_named_as_it_opens_opens_from_the_kept_model_the_next_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        for (command, params) in [
            ("solid.box", json!({"length": 40, "width": 40, "height": 5, "name": "PlateBox", "body_name": "Plate"})),
            (
                "solid.pattern.rectangular",
                json!({"features": ["PlateBox"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 100, "join": true, "skip": [2], "name": "Row"}),
            ),
            ("solid.box", json!({"corner": [0, 100, 0], "length": 100, "width": 10, "height": 10, "name": "Bar", "body_name": "Bar"})),
        ] {
            s.execute(command, &params).unwrap();
        }
        let mut unmarked = (*s.doc).clone();
        assert!(unmarked.find_feature("Row").unwrap().pattern_names_by_place);
        unmarked.features.iter_mut().for_each(|f| f.pattern_names_by_place = false);
        let mut rolled_back = unmarked.clone();
        rolled_back.marker = Some(2);
        let mut unnamed = unmarked.clone();
        unnamed.features.iter_mut().for_each(|f| f.body_names.clear());
        unnamed.reserved_body_names.clear();
        let slot = json!({"corner": [30, 95, -5], "length": 10, "width": 20, "height": 20, "operation": "cut", "targets": ["Bar"], "name": "Slot"});
        s.execute("solid.box", &slot).unwrap();
        let mut undecided = (*s.doc).clone();
        let cut = undecided.features.last_mut().unwrap();
        assert!(cut.name_kept_by.as_ref().is_some_and(|kept_by| !kept_by.is_empty()), "{:?}", cut.name_kept_by);
        cut.name_kept_by = Some(Vec::new());
        // A join that splits a body and has no record, in a design whose joins are settled.
        let tab = json!({"corner": [100, 110, 0], "length": 10, "width": 10, "height": 10, "operation": "join", "targets": ["Bar"], "name": "Tab"});
        s.execute("solid.box", &tab).unwrap();
        let mut unrecorded = (*s.doc).clone();
        unrecorded.features.last_mut().unwrap().name_kept_by = None;
        assert!(!unrecorded.pieces_named_before);

        let open: fn(&str) -> Session = |path| {
            let mut opened = Session::default();
            opened.execute("doc.open", &json!({"path": path})).unwrap();
            opened
        };
        let in_steps: fn(&str) -> Session = |path| {
            let steps = super::open_steps::OpenSteps::start(&json!({"path": path}), solidcraft_kernel::Validation::default()).unwrap().unwrap();
            let mut opened = Session::default();
            steps.finish(&mut opened).unwrap();
            opened
        };
        let headless: fn(&str) -> Session =
            |path| Session::opened_container_at(&std::fs::read(path).unwrap(), path, solidcraft_kernel::Validation::default(), true).unwrap().0;
        let ways = [("open", open), ("in steps", in_steps), ("headless", headless)];
        let longer = |s: &mut Session| {
            let before = s.model.recomputed;
            s.execute("timeline.edit", &json!({"feature": "Bar", "set": {"length": 120}})).unwrap();
            s.model.recomputed - before
        };
        for (design, doc, taken) in [
            ("unmarked", &unmarked, true),
            ("rolled back", &rolled_back, true),
            ("unnamed", &unnamed, true),
            ("undecided", &undecided, false),
            ("unrecorded", &unrecorded, false),
        ] {
            let bytes = solidcraft_io::write_design_container_with_cache(doc, solidcraft_io::DesignCompression::Fast, None, None).unwrap();
            for (i, (first_way, first_open)) in ways.iter().enumerate() {
                let path = dir.path().join(format!("{design} {i}.sc"));
                std::fs::write(&path, &bytes).unwrap();
                let path = path.to_str().unwrap();
                let mut first = first_open(path);
                assert!(first.model.recomputed > 0 && !first.is_dirty(), "{design}, {first_way}");
                assert!(first.doc.find_feature("Row").unwrap().pattern_names_by_place, "{design}, {first_way}");
                assert_ne!(first.doc.features, doc.features, "{design}, {first_way}: opening it stores something");
                let recorded = |f: &solidcraft_doc::Feature| f.name_kept_by.as_ref().is_some_and(|kept_by| !kept_by.is_empty());
                assert!(first.doc.find_feature("Tab").is_none_or(recorded), "{design}, {first_way}: which piece is Bar");
                let mut last = None;
                for (way, open) in ways {
                    let again = open(path);
                    assert_eq!(again.model.recomputed == 0, taken, "{design}, {first_way}, then {way}: {}", again.model.recomputed);
                    assert!(!again.is_dirty(), "{design}, {first_way}, then {way}");
                    assert_eq!(again.doc.features, first.doc.features, "{design}, {first_way}, then {way}");
                    assert_eq!(again.doc.reserved_body_names, first.doc.reserved_body_names, "{design}, {first_way}, then {way}");
                    assert_eq!(volumes(&again), volumes(&first), "{design}, {first_way}, then {way}");
                    last = Some(again);
                }
                // A change after it evaluates the changed feature, not the whole design again.
                if doc.marker.is_none() && taken {
                    let mut again = last.unwrap();
                    let evaluated = longer(&mut again);
                    assert!(evaluated < doc.features.len(), "{design}, {first_way}: {evaluated}");
                    assert_eq!(evaluated, longer(&mut first), "{design}, {first_way}");
                    assert_eq!(volumes(&again), volumes(&first), "{design}, {first_way}");
                }
            }
        }
    }

    /// Nor is an older design rebuilt each time when the check of its STEP file heals the part as
    /// it opens (#38276, whose test works out the healed part's 8707 mm3): the kept model holds it.
    #[test]
    fn a_design_whose_step_part_is_healed_as_it_opens_opens_from_the_kept_model_the_next_time() {
        let dir = tempfile::tempdir().unwrap();
        let step = include_str!("../../../../tests/step-regressions/wavy_wall_breaks_close_together.step");
        let mut doc = Document::new("Holder");
        doc.add_feature(solidcraft_io::step_import_feature(step.as_bytes(), "part.step").unwrap().kind, None).unwrap();
        let path = dir.path().join("holder.sc");
        std::fs::write(&path, solidcraft_io::write_design_container(&doc).unwrap()).unwrap();
        // The check is the first open's own, not that of this process's last read.
        solidcraft_kernel::forget_recent_step_imports();
        let open = || {
            let mut s = Session::default();
            s.execute("doc.open", &json!({"path": path})).unwrap();
            wait_for_kept_designs();
            s
        };
        let (first, again) = (open(), open());
        assert!(doc.features[0].body_names.is_empty() && !first.doc.features[0].body_names.is_empty(), "opening it names the part");
        assert!(first.model.recomputed > 0);
        assert_eq!(again.model.recomputed, 0);
        assert_eq!(again.doc.features, first.doc.features);
        for s in [&first, &again] {
            assert!(!s.is_dirty());
            let volume = solidcraft_kernel::measure_mass(&s.model.state().bodies[0].body).unwrap().volume;
            assert!((volume - 8707.0).abs() < 0.55, "{volume}");
        }
    }

    /// Taking the parts a check healed evaluates the import again, with its read taken from the
    /// recent reads of this process. Where those have let go of it, as when another test empties
    /// them, the file is read again and a second check of its parts starts: `file.insert_step` and
    /// `doc.open` wait for that one too (#41498). The healed part measures 8707 mm3 (#38276, whose
    /// test works it out).
    ///
    /// Test change (decision 11): the file states an accuracy of 1e-6 mm (its `distance_accuracy_value`), and its
    /// wavy wall lies up to 1.24e-3 mm off the curve its edges follow. solidcore's check failed the part for that
    /// and healed it. By decision 11 such a gap is read as the edge's own accuracy, so the part is sound as read and
    /// the check has nothing to heal. The file is still read again and its second check waited for, and the part
    /// measures the same 8707 mm3.
    #[test]
    fn an_import_read_again_as_its_healed_parts_are_taken_is_not_left_being_checked() {
        let step = include_str!("../../../../tests/step-regressions/wavy_wall_breaks_close_together.step");
        let mut doc = Document::new("Holder");
        let id = doc.add_feature(solidcraft_io::step_import_feature(step.as_bytes(), "part.step").unwrap().kind, None).unwrap();
        for command in ["file.insert_step", "doc.open"] {
            solidcraft_kernel::forget_recent_step_imports();
            let mut s = Session::opened(doc.clone(), None);
            let checks = s.model.result(id).and_then(|r| r.import_report.clone()).unwrap().checks.clone();
            checks.wait();
            assert!(checks.heals().is_none() && checks.issues().is_some_and(|i| i.is_empty()), "{command}: the part is sound as read");
            solidcraft_kernel::forget_recent_step_imports();
            let stop = s.stop_token();
            if command == "doc.open" {
                assert!(settle_opened_imports(&mut s, &stop));
            } else {
                add_import_check_warnings(&mut s, &stop, &mut json!({"feature": id, "warnings": []}));
            }
            assert!(!s.model.checking_imports(), "{command}: a check is still running");
            assert!(!s.model.has_pending_import_checks(), "{command}: what a check found is not in");
            let volume = solidcraft_kernel::measure_mass(&s.model.state().bodies[0].body).unwrap().volume;
            assert!((volume - 8707.0).abs() < 0.55, "{command}: {volume}");
        }
    }

    /// A window opening a design another day's build saved (another source digest, commit and
    /// version: nothing the model is taken by): the saved model is the design's model at once,
    /// ready to edit (not a view-only picture while it rebuilds), with nothing evaluated first
    /// and nothing shown before it. This build rebuilds it beside the window once the window is
    /// idle, and when that ends the model is this build's: a body that came out the same changes
    /// nothing, and one that came out differently is kept as it was saved and said, as an open
    /// that rebuilt first does. A feature that failed in that build is tried again by the
    /// rebuild. A save waits for the rebuild. A script's `doc.open` (no window) rebuilds first,
    /// as before, so the rig, the corpora and exports evaluate with this build.
    #[test]
    fn a_design_another_build_saved_opens_as_saved_at_once_and_rebuilds_beside_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let windowed = || Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30})).unwrap();
        s.execute("solid.fillet", &json!({"edges": [[10, 10, 30]], "radius": 2})).unwrap();
        let saved = s.model.saved(&s.doc).unwrap();
        let path = with_stale_model(dir.path(), "another-build.sc", &s.doc, &saved);
        let mut opened = windowed();
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        assert_eq!(opened.model.recomputed, 0, "nothing is rebuilt before it opens");
        assert!(!opened.read_only && !opened.provisional && !opened.is_dirty());
        assert!(opened.rechecking(), "it is rebuilt beside the window");
        assert!(opened.recheck_waiting(), "once the window is idle: not before");
        assert_eq!(volumes(&opened), volumes(&s));
        assert!(opened.settle_recheck(true).is_empty(), "the same bodies: nothing to say");
        // That build numbered every result as this one does: its results are kept, nothing evaluated.
        assert!(opened.model.recomputed == 0 && !opened.rechecking() && !opened.is_dirty());
        assert_eq!(opened.doc.features.len(), 2);
        assert_eq!(volumes(&opened), volumes(&s));
        // That build's fillets were numbered otherwise: the rebuild evaluates the fillet alone.
        let mut fillets_otherwise = s.model.saved(&s.doc).unwrap();
        let blend = &mut fillets_otherwise.records["features"][1]["results"]["blend"];
        *blend = json!(blend.as_u64().unwrap() + 1);
        let refilleted = with_stale_model(dir.path(), "fillets-otherwise.sc", &s.doc, &fillets_otherwise);
        let mut rebuilt = windowed();
        rebuilt.execute("doc.open", &json!({"path": refilleted})).unwrap();
        assert_eq!(rebuilt.model.recomputed, 0, "taken at once");
        assert!(rebuilt.settle_recheck(true).is_empty());
        assert_eq!(rebuilt.model.recomputed, 1, "only the fillet is evaluated beside the window");
        assert_eq!(volumes(&rebuilt), volumes(&s));
        // That build wrote its fingerprints otherwise (a field added since, a hash worked out
        // another way): the same document's model is taken all the same.
        let mut refingerprinted = s.model.saved(&s.doc).unwrap();
        for feature in refingerprinted.records["features"].as_array_mut().unwrap() {
            feature["fingerprint"] = json!("0000000000000001");
        }
        let other_hash = with_stale_model(dir.path(), "other-fingerprints.sc", &s.doc, &refingerprinted);
        let mut leapt = windowed();
        leapt.execute("doc.open", &json!({"path": other_hash})).unwrap();
        assert_eq!(leapt.model.recomputed, 0, "taken at once whatever that build's fingerprints");
        assert!(leapt.rechecking());
        assert!(leapt.settle_recheck(true).is_empty());
        assert_eq!(volumes(&leapt), volumes(&s));
        // The stepped open does the same.
        let mut steps = super::open_steps::OpenSteps::start(&json!({"path": path}), solidcraft_kernel::Validation::default()).unwrap().unwrap();
        assert!(steps.done() && steps.take_provisional().is_none());
        let mut stepped = Session::default();
        steps.finish(&mut stepped).unwrap();
        assert_eq!(stepped.model.recomputed, 0);
        assert!(stepped.rechecking());
        assert_eq!(volumes(&stepped), volumes(&s));
        // Without a window, the open rebuilds first.
        let mut scripted = Session::default();
        scripted.execute("doc.open", &json!({"path": path, "reuse_import": false})).unwrap();
        assert!(scripted.model.recomputed > 0 && !scripted.rechecking());

        // A saved model whose Block came out 40 tall in that build (its features' fingerprints
        // are this design's): shown as saved at once, and kept as saved when the rebuild, 30
        // tall, ends, with what differed said.
        let mut other = Session::default();
        other.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 40})).unwrap();
        other.execute("solid.fillet", &json!({"edges": [[10, 10, 40]], "radius": 2})).unwrap();
        let mut differs = s.model.saved(&s.doc).unwrap();
        differs.bodies = other.model.saved(&other.doc).unwrap().bodies;
        // A build that makes other bodies of the same features numbers its results otherwise.
        bump_result_numbers(&mut differs);
        let path = with_stale_model(dir.path(), "differs.sc", &s.doc, &differs);
        let mut opened = windowed();
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        assert_eq!(opened.model.recomputed, 0);
        assert_eq!(volumes(&opened), volumes(&other), "shown as saved");
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("Block") && said.contains("Block Saved Model"), "{said}");
        let names: Vec<&str> = opened.doc.features.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Box1", "Fillet1", "Remove Block", "Block Saved Model"]);
        assert!((volumes(&opened)[0].1 - volumes(&other)[0].1).abs() < 1e-6, "kept as saved");

        // Saved while the rebuild runs: the save waits for it, and saves this build's model.
        let mut saving = windowed();
        saving.execute("doc.open", &json!({"path": path})).unwrap();
        let mut copy = saving.scratch();
        assert!(copy.rechecking(), "a copy (a save's) shares the rebuild");
        let again = dir.path().join("again.sc");
        copy.execute("file.save_as", &json!({"path": again})).unwrap();
        assert!(!copy.rechecking());
        assert_eq!(copy.doc.features.len(), 4, "the rebuild was taken before the bytes were made");
        let reread = solidcraft_io::read_design_file_once(&again.to_string_lossy(), None::<fn(solidcraft_io::DesignPreview)>, false).unwrap();
        assert!(reread.model.is_some(), "this build's model, saved as this build's");

        // The window takes the save up without the copy's document: it settles its own rebuild,
        // which realigns its history and commits the design token (#29330 review).
        saving.adopt_save(&copy);
        assert!(saving.rechecking(), "the window's own rebuild is still pending");
        assert!(!std::sync::Arc::ptr_eq(&saving.doc, &copy.doc), "the copy's document is not taken up");
        assert_eq!(saving.doc.features.len(), 2, "only the save's name is taken up before the window settles");
        assert_eq!(saving.doc.name, copy.doc.name);
        let _ = saving.settle_recheck(true);
        assert!(!saving.rechecking());
        assert_eq!(saving.doc.features.len(), 4, "the window settles the rebuild itself");

        // A feature that failed in that build: taken as it is, and tried again by the rebuild.
        let mut failed = s.model.saved(&s.doc).unwrap();
        // As a failing feature is saved: its error, and the state it left (the one before it).
        let before = failed.records["features"][0]["state"].clone();
        failed.records["features"][1]["errored"] = json!(true);
        failed.records["features"][1]["error"] = json!("it failed in that build");
        failed.records["features"][1]["state"] = before;
        // In its own build, as a build with decision 100 says (one saved without the bit, by a
        // build before it, is taken as saved too, its cause not known: round 40's D100 tests).
        failed.records["features"][1]["inputs_lost"] = json!(false);
        // A failure is saved without a tag of the kernel families it used: never kept as made the same.
        failed.records["features"][1].as_object_mut().unwrap().remove("results");
        let path_failed = with_stale_model(dir.path(), "failed.sc", &s.doc, &failed);
        let mut opened = windowed();
        opened.execute("doc.open", &json!({"path": path_failed})).unwrap();
        assert_eq!(opened.model.recomputed, 0);
        assert!(opened.model.results[1].error.is_some(), "shown as that build left it");
        let _ = opened.settle_recheck(true);
        assert!(opened.model.results.iter().all(|r| r.error.is_none()), "this build builds it");

        // An edit while it rebuilds: the edited design is rebuilt again, then taken. The edit
        // changed Block, so it is shown as edited, not replaced by the older saved shape: the box
        // alone, 10 x 20 x 30.
        let mut edited = windowed();
        edited.execute("doc.open", &json!({"path": path})).unwrap();
        let fillet = edited.doc.features[1].id;
        edited.execute("timeline.suppress", &json!({"feature": fillet, "suppressed": true})).unwrap();
        let said = edited.settle_recheck(true).join(" ");
        assert!(!edited.rechecking());
        assert!(said.contains("edited before that was known"), "{said}");
        assert_eq!(edited.doc.features.len(), 2, "no saved Block over the edit");
        assert!(edited.doc.features[1].suppressed, "the edit stays");
        assert!((volumes(&edited)[0].1 - 6000.0).abs() < 1e-6, "{:?}", volumes(&edited));

        // Rolled back while it rebuilds: rebuilt again as it stands, the marker left where it was put
        // and nothing shown past it. The saved Block is kept there, for when the marker moves on.
        let mut rolled = windowed();
        rolled.execute("doc.open", &json!({"path": path})).unwrap();
        rolled.execute("timeline.rollback", &json!({"position": 0})).unwrap();
        let _ = rolled.settle_recheck(true);
        assert!(!rolled.rechecking());
        assert_eq!(rolled.doc.features.len(), 4);
        assert!(rolled.doc.marker == Some(0) && volumes(&rolled).is_empty(), "{:?} {:?}", rolled.doc.marker, volumes(&rolled));
        rolled.execute("timeline.rollback", &json!({"position": "end"})).unwrap();
        assert!(volumes(&rolled).len() == 1 && (volumes(&rolled)[0].1 - volumes(&other)[0].1).abs() < 1e-6, "{:?}", volumes(&rolled));

        // Kept as saved (worked out on the rebuild's thread): another design for a plugin's
        // token, and one undo step that gives the rebuilt body back.
        let mut kept = windowed();
        kept.execute("doc.open", &json!({"path": path})).unwrap();
        let token = kept.design_token();
        let undo = kept.undo.len();
        assert!(!kept.settle_recheck(true).is_empty());
        assert_eq!(kept.doc.features.len(), 4);
        assert_ne!(kept.design_token(), token, "the token moves with the design");
        assert_eq!(kept.undo.len(), undo + 1);

        // The stepped open under another check mode than the window's: the model is not taken,
        // the design is evaluated, and compared with it as an open that rebuilt first is.
        let mut steps = super::open_steps::OpenSteps::start(&json!({"path": path}), solidcraft_kernel::Validation::Off).unwrap().unwrap();
        while steps.step() {}
        let mut stepped = Session::default();
        assert_ne!(stepped.validation(), solidcraft_kernel::Validation::Off);
        steps.finish(&mut stepped).unwrap();
        assert!(!stepped.rechecking());
        assert_eq!(stepped.doc.features.len(), 4, "the body is kept as saved");
    }

    /// A design saved by another build while a 3D sketch's wire solve failed (`report.wires.ok`
    /// not `true`) re-solves that 3D sketch and rebuilds downstream features on open (both in a
    /// window's background rebuild and in a scripted open): 0.62.0 saved its sketches with an
    /// empty tag (`results: {}`), which names no sketch solve, so they are solved again.
    #[test]
    fn a_design_saved_with_a_failing_3d_wire_report_resolves_on_open() {
        use solidcraft_geom::Vec3Geom as _;
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        s.execute(
            "solid.box",
            &json!({"length": 60, "width": 20, "height": 10, "corner": [-30, -30, -40], "operation": "new", "body_name": "BaseBox"}),
        )
        .unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -25, -5], "operation": "new", "body_name": "ArmBox"}))
            .unwrap();
        s.execute("component.create", &json!({"name": "Base", "grounded": true, "activate": false})).unwrap();
        s.execute("component.move_bodies", &json!({"bodies": ["BaseBox"], "component": "Base"})).unwrap();
        s.execute("component.create", &json!({"name": "Arm", "activate": false})).unwrap();
        s.execute("component.move_bodies", &json!({"bodies": ["ArmBox"], "component": "Arm"})).unwrap();
        s.execute(
            "joint.create",
            &json!({
                "type": "revolute",
                "name": "Hinge",
                "flip": true,
                "limits": [[-10, 100]],
                "a": {"occurrence": "Base:1", "point": [0, 0, 0], "z": [0, 1, 0]},
                "b": {"occurrence": "Arm:1", "point": [0, 0, 0], "z": [0, 1, 0]}
            }),
        )
        .unwrap();
        s.execute("component.activate", &json!({"component": "Arm"})).unwrap();
        s.execute("sketch.create3d", &json!({"name": "Mk_arm"})).unwrap();
        s.execute("sketch.point3d", &json!({"point": [0, 0, -10]})).unwrap();
        s.execute("sketch.point3d", &json!({"point": [0, 0, -20]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("component.activate", &json!({"component": "Base"})).unwrap();
        s.execute("sketch.create3d", &json!({"name": "Mk_base"})).unwrap();
        s.execute("sketch.point3d", &json!({"point": [20, 0, -10]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();

        s.execute("construct.plane.offset", &json!({"base": "XY", "offset": 50, "name": "B_plane"})).unwrap();
        let route = s.execute("sketch.create", &json!({"plane": "B_plane", "name": "B_route"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.options", &json!({"sketch_3d": true})).unwrap();
        let included = s
            .execute(
                "sketch.include_3d",
                &json!({"refs": [{"point": "q2", "sketch": "Mk_arm"}, {"point": "q1", "sketch": "Mk_arm"}, {"point": "q1", "sketch": "Mk_base"}]}),
            )
            .unwrap();
        let links: Vec<String> = included["links"].as_array().unwrap().iter().map(|l| l["link"].as_str().unwrap().to_string()).collect();
        let q_wires: Vec<String> = {
            let st = s.model.state();
            let k = &st.sketch(route).unwrap().sketch;
            links.iter().map(|link| k.wires[k.link_wires(link)[0]].id.clone()).collect()
        };
        let lines: Vec<String> = s.execute("sketch.line3d", &json!({"points": [[0, 0, -20], [0, 0, -10], [20, 0, -10]]})).unwrap()["curves"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap().to_string())
            .collect();
        s.execute("sketch.constraint.coincident", &json!({"a": format!("{}.start", lines[0]), "b": &q_wires[0]})).unwrap();
        s.execute("sketch.constraint.coincident", &json!({"a": format!("{}.end", lines[0]), "b": &q_wires[1]})).unwrap();
        s.execute("sketch.constraint.coincident", &json!({"a": format!("{}.end", lines[1]), "b": &q_wires[2]})).unwrap();
        let arc =
            s.execute("sketch.fillet", &json!({"a": &lines[0], "b": &lines[1], "radius": 3})).unwrap()["curves"][0].as_str().unwrap().to_string();
        s.execute("sketch.finish", &json!({})).unwrap();

        s.execute("construct.plane.along_path", &json!({"path": {"curve": &lines[0], "sketch": "B_route"}, "t": 0, "name": "B_start"})).unwrap();
        s.execute("sketch.create", &json!({"plane": "B_start", "name": "B_section"})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [0, 0], "radius": 1})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute(
            "solid.sweep",
            &json!({"name": "B_sweep", "sketch": "B_section", "path_sketch": "B_route", "path": [&lines[0], &arc, &lines[1]], "operation": "new", "body_name": "B_pipe"}),
        )
        .unwrap();

        s.execute("joint.drive", &json!({"joint": "Hinge", "value": 40})).unwrap();
        let expected_fit = s.model.state().sketch(route).unwrap().sketch.wires.iter().find(|w| w.id == arc).unwrap().fit.clone();
        let expected_vol = solidcraft_kernel::measure(&s.model.state().body("B_pipe").unwrap().body).unwrap().volume;

        // Simulate a 0.62.0 save where B_route's 3D wire solve failed at 40° (warning + wires.ok ==
        // false + stale arc fit points, with an empty `results` tag).
        let mut saved = s.model.saved(&s.doc).unwrap();
        for sk_rec in saved.records["sketches"].as_array_mut().unwrap() {
            if sk_rec["feature"].as_u64() == Some(route) {
                sk_rec["report"]["wires"]["ok"] = json!(false);
                sk_rec["report"]["wires"]["failing"] = json!(["k5"]);
                for w in sk_rec["sketch"]["wires"].as_array_mut().unwrap() {
                    if w["id"].as_str() == Some(arc.as_str()) {
                        for pt in w["fit"].as_array_mut().unwrap() {
                            for coord in pt.as_array_mut().unwrap() {
                                *coord = json!(coord.as_f64().unwrap() + 5.0);
                            }
                        }
                    }
                }
            }
        }
        // 0.62.0 saved every sketch with an empty tag: its sketches named no sketch solve.
        let sketches: Vec<u64> =
            s.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).map(|f| f.id).collect();
        for feat in saved.records["features"].as_array_mut().unwrap() {
            if feat["id"].as_u64() == Some(route) {
                feat["warning"] = json!("the 3D sketch constraints conflict (k5)");
            }
            if feat["id"].as_u64().is_some_and(|id| sketches.contains(&id)) {
                feat["results"] = json!({});
            }
        }
        let path = with_stale_model(dir.path(), "failed-3d-wires.sc", &s.doc, &saved);

        // Windowed open: shows the saved model immediately, then re-solves B_route in the
        // background rebuild while keeping features before it.
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        opened.execute("doc.open", &json!({"path": path, "reuse_import": false})).unwrap();
        assert_eq!(opened.model.recomputed, 0);
        assert!(opened.rechecking());
        assert!(!opened.model.state().sketch(route).unwrap().report.wires_ok());
        assert!(opened.model.result(route).unwrap().warning.is_some());

        let said = opened.settle_recheck(true);
        assert!(said.is_empty(), "{said:?}");
        assert!(!opened.rechecking());
        assert!(opened.model.recomputed > 0 && opened.model.recomputed < opened.doc.features.len());
        let st = opened.model.state();
        let rep = st.sketch(route).unwrap().report.wires.as_ref().expect("wire report");
        assert!(rep.ok && rep.dof == 0, "{rep:?}");
        let route_res = opened.model.result(route).unwrap();
        assert!(route_res.error.is_none() && route_res.warning.is_none(), "{route_res:?}");
        let actual_fit = &st.sketch(route).unwrap().sketch.wires.iter().find(|w| w.id == arc).unwrap().fit;
        assert_eq!(actual_fit.len(), expected_fit.len());
        for (a, e) in actual_fit.iter().zip(&expected_fit) {
            assert!(a.distance(*e) < 1e-6, "arc fit point mismatch: {a:?} vs {e:?}");
        }
        let body = &st.body("B_pipe").expect("B_pipe built").body;
        assert_eq!(body.topology().face_count(), 5);
        let measured = solidcraft_kernel::measure(body).unwrap();
        assert!((measured.volume - expected_vol).abs() < 1e-4, "volume {} vs {expected_vol}", measured.volume);

        // Scripted (non-windowed) open: re-solves immediately on open.
        let mut scripted = Session::default();
        scripted.execute("doc.open", &json!({"path": path, "reuse_import": false})).unwrap();
        assert!(!scripted.rechecking());
        let st = scripted.model.state();
        let rep = st.sketch(route).unwrap().report.wires.as_ref().expect("wire report");
        assert!(rep.ok && rep.dof == 0, "{rep:?}");
        let route_res = scripted.model.result(route).unwrap();
        assert!(route_res.error.is_none() && route_res.warning.is_none(), "{route_res:?}");
        let actual_fit = &st.sketch(route).unwrap().sketch.wires.iter().find(|w| w.id == arc).unwrap().fit;
        for (a, e) in actual_fit.iter().zip(&expected_fit) {
            assert!(a.distance(*e) < 1e-6, "scripted arc fit point mismatch: {a:?} vs {e:?}");
        }
    }

    /// A window opening a design with an imported STEP file that another build saved takes that
    /// build's model at once, like any other design (#13382 no longer makes it rebuild first).
    #[test]
    fn a_design_with_an_import_another_build_saved_opens_at_once_in_a_window() {
        let dir = tempfile::tempdir().unwrap();
        let step = dir.path().join("part.step");
        let mut src = Session::default();
        src.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30, "body_name": "Part"})).unwrap();
        src.execute("file.export", &json!({"path": step})).unwrap();
        let mut s = Session::default();
        s.execute("file.insert_step", &json!({"path": step})).unwrap();
        let saved = s.model.saved(&s.doc).unwrap();
        let path = with_stale_model(dir.path(), "imported.sc", &s.doc, &saved);
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        assert_eq!(opened.model.recomputed, 0, "nothing is rebuilt before it opens");
        assert!(opened.rechecking() && !opened.read_only && !opened.is_dirty());
        assert!(opened.settle_recheck(true).is_empty());
        assert!(!opened.rechecking() && !opened.is_dirty());
        assert_eq!(volumes(&opened), volumes(&s));

        // That build read the file otherwise (its exchange number differs), after a feature this
        // build makes the same: the import is not evaluated again without the realign, the design
        // is rebuilt whole.
        let mut after = Session::default();
        after.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "body_name": "Base"})).unwrap();
        after.execute("file.insert_step", &json!({"path": step})).unwrap();
        let mut read_otherwise = after.model.saved(&after.doc).unwrap();
        let exchange = &mut read_otherwise.records["features"][1]["results"]["exchange"];
        *exchange = json!(exchange.as_u64().unwrap() + 1);
        let path = with_stale_model(dir.path(), "read-otherwise.sc", &after.doc, &read_otherwise);
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        assert_eq!(opened.model.recomputed, 0);
        let _ = opened.settle_recheck(true);
        assert_eq!(opened.model.recomputed, after.doc.features.len(), "rebuilt whole");
        assert_eq!(volumes(&opened), volumes(&after));
    }

    /// #37949: designs 0.70.0 saved with a STEP ball that it read as the rest of the ball, 0.147 of
    /// 2.936 mm³. The ball inserted with a link shows as this version reads it. The one without a
    /// link is a body of the design's own, so it stays as it was saved, and Undo gives the ball as
    /// read now. Either way the open says that it came out differently. A script's open ends the
    /// same way.
    #[test]
    fn a_design_saved_with_a_ball_read_as_the_rest_of_it_says_so_when_it_opens() {
        const WHOLE: f64 = 2.936_398_536_8;
        const REST: f64 = 0.147_260_411_1;
        let dir = tempfile::tempdir().unwrap();
        let balls = [
            ("linked.sc", &include_bytes!("../tests/fixtures/ball-through-hole-linked-0.70.0.sc")[..], WHOLE, "it is shown as rebuilt"),
            ("embedded.sc", &include_bytes!("../tests/fixtures/ball-through-hole-embedded-0.70.0.sc")[..], REST, "Saved Model"),
        ];
        let is = |s: &Session, volume: f64| {
            let now = volumes(s);
            now.len() == 1 && (now[0].1 - volume).abs() < 1e-6
        };
        for (name, bytes, settled, says) in balls {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
            opened.execute("doc.open", &json!({"path": path})).unwrap();
            assert!(is(&opened, REST), "{name}, as saved: {:?}", volumes(&opened));
            let said = opened.settle_recheck(true).join(" ");
            assert!(said.contains("0.147 mm³ saved, 2.936 mm³ rebuilt") && said.contains(says), "{name}: {said}");
            assert!(is(&opened, settled), "{name}, rebuilt: {:?}", volumes(&opened));
            if settled == REST {
                opened.execute("edit.undo", &json!({})).unwrap();
                assert!(is(&opened, WHOLE), "{name}, undone: {:?}", volumes(&opened));
            }
            let mut scripted = Session::default();
            scripted.execute("doc.open", &json!({"path": path, "reuse_import": false})).unwrap();
            assert!(is(&scripted, settled), "{name}, by a script: {:?}", volumes(&scripted));
            // A script that opens it again is told again, and so is the app that opens it after a script.
            let told = |s: &Session, said: &str, when: &str| {
                assert!(is(s, settled), "{name}, {when}: {:?}", volumes(s));
                assert!(said.contains("0.147 mm³ saved, 2.936 mm³ rebuilt"), "{name}, {when}: {said}");
            };
            for when in ["first", "again"] {
                let mut scripted = Session::default();
                let reply = scripted.execute("doc.open", &json!({"path": path})).unwrap();
                super::wait_for_kept_designs();
                told(&scripted, &reply["warnings"].to_string(), when);
            }
            let mut steps = super::open_steps::OpenSteps::start(&json!({"path": path}), solidcraft_kernel::Validation::default()).unwrap().unwrap();
            while steps.step() {}
            let mut app = Session::default();
            steps.finish(&mut app).unwrap();
            let said = app.settle_recheck(true).join(" ");
            told(&app, &said, "in the app");
        }
    }

    /// #39255: a design 0.71.0 saved with a STEP ball inserted, one hole touching the sphere's seam
    /// and one across it, opens and rebuilds to the same ball, 3739.898 mm³ (√20 and 4 mm from the
    /// centre to the holes' axes, integrated). It rebuilt as the walls of the two holes, with no volume.
    #[test]
    fn a_design_saved_with_a_ball_whose_hole_touches_its_seam_opens_as_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ball.sc");
        std::fs::write(&path, include_bytes!("../tests/fixtures/ball-two-holes-touching-seam-0.71.0.sc")).unwrap();
        let is_whole = |s: &Session, when: &str| {
            let now = volumes(s);
            assert!(now.len() == 1 && (now[0].1 - 3_739.897_664).abs() < 1e-5, "{when}: {now:?}");
        };
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        is_whole(&opened, "as saved");
        let said = opened.settle_recheck(true);
        assert!(said.is_empty(), "{said:?}");
        is_whole(&opened, "rebuilt beside the window");
        opened.execute("timeline.compute_all", &json!({})).unwrap();
        is_whole(&opened, "computed anew");
        let mut scripted = Session::default();
        scripted.execute("doc.open", &json!({"path": path, "reuse_import": false})).unwrap();
        is_whole(&scripted, "by a script");
    }

    /// An edit made before the rebuild beside the window lands keeps the model another build saved
    /// with its undo step. Once this build's rebuild is taken, undo and redo never bring that model
    /// back: the step is evaluated by this build, so a save never writes the other build's bodies
    /// as this build's model. A command that ran on a copy of the design while it rebuilt, and
    /// comes back after the rebuild landed, carries the other build's results too: the design is
    /// rebuilt beside the window again.
    #[test]
    fn a_step_taken_before_the_rebuild_beside_the_window_never_brings_another_builds_model_back() {
        let dir = tempfile::tempdir().unwrap();
        let windowed = || Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30})).unwrap();
        s.execute("solid.fillet", &json!({"edges": [[10, 10, 30]], "radius": 2})).unwrap();
        // That build made Block 40 tall from the same features (this build makes it 30 tall).
        let mut other = Session::default();
        other.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 40})).unwrap();
        other.execute("solid.fillet", &json!({"edges": [[10, 10, 40]], "radius": 2})).unwrap();
        let mut differs = s.model.saved(&s.doc).unwrap();
        differs.bodies = other.model.saved(&other.doc).unwrap().bodies;
        // A build that makes other bodies of the same features numbers its results otherwise.
        bump_result_numbers(&mut differs);
        let path = with_stale_model(dir.path(), "differs.sc", &s.doc, &differs);
        let fillet = s.doc.features[1].id;
        let close = |a: &[(String, f64)], b: &[(String, f64)]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x.1 - y.1).abs() < 1e-6);

        // Undo after the rebuild landed.
        let mut opened = windowed();
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        assert!(close(&volumes(&opened), &volumes(&other)), "shown as saved");
        opened.execute("timeline.suppress", &json!({"feature": fillet, "suppressed": true})).unwrap();
        // Edited meanwhile: rebuilt as it is now. The edit changed Block, so the older saved
        // shape does not replace it, and the only undo step is the edit's.
        let _ = opened.settle_recheck(true);
        assert!(!opened.rechecking());
        assert!(opened.doc.features.len() == 2 && opened.doc.features[1].suppressed, "the edit stays");
        opened.execute("edit.undo", &json!({})).unwrap();
        assert!(!opened.doc.features[1].suppressed);
        assert!(close(&volumes(&opened), &volumes(&s)), "undo evaluates with this build: {:?}", volumes(&opened));
        let again = dir.path().join("undone.sc");
        opened.execute("file.save_as", &json!({"path": again})).unwrap();
        let mut reread = Session::default();
        reread.execute("doc.open", &json!({"path": again})).unwrap();
        assert_eq!(reread.model.recomputed, 0, "saved as this build's model");
        assert!(close(&volumes(&reread), &volumes(&s)), "the saved model is this build's: {:?}", volumes(&reread));

        // Redo after the rebuild landed.
        let mut redone = windowed();
        redone.execute("doc.open", &json!({"path": path})).unwrap();
        redone.execute("timeline.suppress", &json!({"feature": fillet, "suppressed": true})).unwrap();
        redone.execute("edit.undo", &json!({})).unwrap();
        let _ = redone.settle_recheck(true);
        assert!(!redone.rechecking());
        redone.execute("edit.redo", &json!({})).unwrap();
        assert!(redone.doc.features[1].suppressed);
        let mut box_only = Session::default();
        box_only.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30})).unwrap();
        assert!(close(&volumes(&redone), &volumes(&box_only)), "redo evaluates with this build: {:?}", volumes(&redone));

        // A command run on a copy while it rebuilt, accepted after the rebuild landed.
        let mut accepted = windowed();
        accepted.execute("doc.open", &json!({"path": path})).unwrap();
        accepted.execute("timeline.suppress", &json!({"feature": fillet, "suppressed": true})).unwrap();
        let mut copy = accepted.scratch();
        copy.execute("timeline.suppress", &json!({"feature": fillet, "suppressed": false})).unwrap();
        let _ = accepted.settle_recheck(true);
        assert!(!accepted.rechecking());
        accepted.accept_computed(copy).unwrap();
        assert!(accepted.rechecking(), "built on the other build's model: rebuilt beside the window again");
        let _ = accepted.settle_recheck(true);
        assert!(!accepted.rechecking());
        assert!(close(&volumes(&accepted), &volumes(&s)), "this build's model: {:?}", volumes(&accepted));
    }

    /// A window opening a signed design shows the final state its file keeps at once, view-only
    /// (its signature does not cover the cache), and evaluates the design from its timeline as
    /// before: the design's model is this build's, and nothing is taken from the cache. A
    /// script's open never reads that cache.
    #[test]
    fn a_signed_design_is_shown_view_only_at_once_while_it_is_evaluated() {
        use std::io::{Read as _, Write as _};
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30})).unwrap();
        // The cache holds a Block 40 tall, the timeline makes it 30 tall: what is shown and what
        // the design ends with tell the two apart.
        let mut other = Session::default();
        other.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 40})).unwrap();
        let mut saved = s.model.saved(&s.doc).unwrap();
        saved.bodies = other.model.saved(&other.doc).unwrap().bodies;
        let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
        // The file as a signed save writes it, as far as opening goes: a provenance entry.
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
        let mut out = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut out);
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().to_string();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(&data).unwrap();
        }
        zip.start_file("provenance/log.cbor", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"unverified").unwrap();
        zip.finish().unwrap();
        let path = dir.path().join("signed.sc");
        std::fs::write(&path, out.into_inner()).unwrap();
        let shown = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = shown.clone();
        let mut opened = Session {
            open_stale: Some(Box::new(move |provisional: Session| {
                seen.lock().unwrap().push((provisional.provisional, provisional.model.is_shown_only(), volumes(&provisional)));
            })),
            ..Session::default()
        };
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        assert_eq!(*shown.lock().unwrap(), vec![(true, true, volumes(&other))], "the cache's final state, shown view-only at once");
        assert!(opened.model.recomputed > 0 && !opened.provisional && !opened.rechecking(), "evaluated from its timeline");
        assert_eq!(volumes(&opened), volumes(&s), "the timeline's result, not the cache's");
        // The stepped open shows it too.
        let mut steps = super::open_steps::OpenSteps::start(&json!({"path": path}), solidcraft_kernel::Validation::default()).unwrap().unwrap();
        let provisional = steps.take_provisional().expect("shown at once");
        assert!(provisional.provisional && provisional.model.is_shown_only());
        assert_eq!(volumes(&provisional), volumes(&other));
        while steps.step() {}
        let mut stepped = Session::default();
        steps.finish(&mut stepped).unwrap();
        assert!(stepped.model.recomputed > 0 && !stepped.rechecking());
        assert_eq!(volumes(&stepped), volumes(&s), "the timeline's result, not the cache's");
        // A script's open (no window) evaluates it, and the cache is not read.
        let mut scripted = Session::default();
        scripted.execute("doc.open", &json!({"path": path})).unwrap();
        assert!(scripted.model.recomputed > 0);
        assert_eq!(volumes(&scripted), volumes(&s));
        let file = solidcraft_io::read_design_file_once(&path.to_string_lossy(), None::<fn(solidcraft_io::DesignPreview)>, false).unwrap();
        assert!(file.signed && file.shown.is_none() && file.model.is_none());
        // A provenance entry also rules out reading or keeping a local rebuild for --in.
        let bytes = std::fs::read(&path).unwrap();
        for _ in 0..2 {
            let (cli, _) = Session::opened_container_at(&bytes, &path.to_string_lossy(), solidcraft_kernel::Validation::default(), true).unwrap();
            assert!(cli.model.recomputed > 0);
            assert_eq!(volumes(&cli), volumes(&s));
        }
    }

    /// The model a design file keeps, computed by another build, as `doc.open` reads it: the
    /// bytes of `doc` saved with `saved` as its model cache, stamped as another build's.
    /// `saved` as a build that numbers each kernel family's results one higher wrote it: none of
    /// its results is one this build makes the same.
    fn bump_result_numbers(saved: &mut solidcraft_doc::SavedModel) {
        for feature in saved.records["features"].as_array_mut().unwrap() {
            if let Some(tag) = feature.get_mut("results").and_then(Value::as_object_mut) {
                for number in tag.values_mut() {
                    *number = json!(number.as_u64().unwrap() + 1);
                }
            }
        }
    }

    fn with_stale_model(dir: &std::path::Path, name: &str, doc: &Document, saved: &solidcraft_doc::SavedModel) -> std::path::PathBuf {
        let bytes = solidcraft_io::write_design_container_with_cache(doc, solidcraft_io::DesignCompression::Fast, None, Some(saved)).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, by_another_build(&bytes)).unwrap();
        path
    }

    /// The design file `bytes`, its model written by another day's build.
    fn by_another_build(bytes: &[u8]) -> Vec<u8> {
        use std::io::{Read as _, Write as _};
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut out = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut out);
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let entry_name = entry.name().unwrap().to_string();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            if entry_name == "cache/model.json" {
                // Another day's build: another source digest, commit and version.
                let mut manifest: Value = serde_json::from_slice(&data).unwrap();
                manifest["evaluation"] = json!(format!("{}/x86_64-windows", "0".repeat(64)));
                manifest["build"] = json!(format!("{}/x86_64-windows", "1".repeat(40)));
                manifest["app"] = json!("0.1.0-nightly.20200101");
                data = serde_json::to_vec(&manifest).unwrap();
            }
            zip.start_file(entry_name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
            zip.write_all(&data).unwrap();
        }
        zip.finish().unwrap();
        out.into_inner()
    }

    /// #37253: a wheel 0.70.0 saved, as JSON, whose model another build kept on this computer: the window
    /// takes that model at once, and no saved body says which piece had which name. Once the rebuild
    /// beside it ends the step to check is said, once, and the join and the pattern store the names,
    /// with nothing unsaved, also where the count changed before it ended. `Wheel` then stays on its
    /// piece when the count changes, once saved and opened twice.
    #[test]
    fn a_wheel_whose_model_an_earlier_build_kept_here_stores_its_names() {
        use std::io::Read as _;
        let dir = tempfile::tempdir().unwrap();
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spoked-wheel-4-0.70.0.sc");
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(fixture).unwrap())).unwrap();
        let mut text = String::new();
        zip.by_name("document.json").unwrap().read_to_string(&mut text).unwrap();
        let path = dir.path().join("wheel.json");
        std::fs::write(&path, text).unwrap();
        let name = path.to_str().unwrap();
        // Kept by an open, then marked as another build's.
        Session::default().execute("doc.open", &json!({"path": path})).unwrap();
        super::wait_for_kept_designs();
        let mut file = super::read_design(&mut Session::default(), name, false, true).unwrap().0;
        let validation = solidcraft_kernel::Validation::default();
        let kept = super::OpenedEvaluation::find(name, file.content.as_deref(), false, true, &mut file.doc, validation).unwrap();
        assert!(kept.current && kept.model.is_some(), "this build kept its model");
        let entry = std::env::temp_dir()
            .join(format!("solidcraft-test-imports-{}", std::process::id()))
            .join(super::OPENED_DESIGNS)
            .join(format!("{}.sc", kept.key));
        std::fs::write(&entry, by_another_build(&std::fs::read(&entry).unwrap())).unwrap();

        // The number of faces of the piece called `Wheel` is 3 where it is the hub.
        let on_the_hub = |s: &Session| s.model.state().body("Wheel").unwrap().body.face_count() == 3;
        let stored = |s: &Session| {
            let of = |n: &str| s.doc.features.iter().find(|f| f.name == n).unwrap().name_kept_by.as_ref().map(Vec::len);
            assert_eq!([of("J"), of("Pat")], [Some(1), Some(1)]);
        };
        let said_once = |said: &[String]| {
            let said = said.join(" ");
            assert_eq!(said.matches("check that Mv, made on one of them").count(), 1, "{said}");
        };
        let count = |s: &mut Session, to: usize| {
            s.execute("timeline.edit", &json!({"feature": "Pat", "set": {"pattern.count": to}})).unwrap();
        };
        let windowed = || Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };

        // Opened by a command, and in steps as the app does it.
        let mut opened = windowed();
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        let mut steps = super::open_steps::OpenSteps::start(&json!({"path": path}), solidcraft_kernel::Validation::default()).unwrap().unwrap();
        while steps.step() {}
        let mut stepped = Session::default();
        steps.finish(&mut stepped).unwrap();
        for s in [&mut stepped, &mut opened] {
            assert!(s.model.recomputed == 0 && s.rechecking(), "the kept model is shown at once");
            said_once(&s.settle_recheck(true));
            stored(s);
            assert!(!s.is_dirty() && s.undo.is_empty(), "nothing unsaved and nothing to undo");
        }
        // Saved while its names were still to be settled: by this build, which says so in the file, and by
        // the build before, which had the records and said nothing. The next open settles them.
        let mut waiting = windowed();
        waiting.execute("doc.open", &json!({"path": path})).unwrap();
        let unsettled = waiting.doc.to_json();
        drop(waiting);
        let mut before: Value = serde_json::from_str(&unsettled).unwrap();
        assert_eq!(before.as_object_mut().unwrap().remove("pieces_named_before"), Some(json!(true)));
        crate::format_test_util::saved_without(&mut before, "join-piece-names-settled");
        for (file, text) in [("this-build.json", unsettled), ("the-build-before.json", before.to_string())] {
            let file = dir.path().join(file);
            std::fs::write(&file, text).unwrap();
            let mut s = Session::default();
            let reply = s.execute("doc.open", &json!({"path": file})).unwrap();
            assert_eq!(reply["warnings"].to_string().matches("check that Mv, made on one of them").count(), 1, "{reply}");
            stored(&s);
            assert!(!s.is_dirty() && s.undo.is_empty());
        }
        let hub = on_the_hub(&opened);
        let again = dir.path().join("again.json");
        opened.execute("file.save_as", &json!({"path": again})).unwrap();
        for to in [5, 3] {
            // The second open takes the model the first one kept.
            for _ in 0..2 {
                let mut s = Session::default();
                let reply = s.execute("doc.open", &json!({"path": again})).unwrap();
                assert!(reply.get("warnings").is_none(), "{reply}");
                super::wait_for_kept_designs();
                count(&mut s, to);
                assert_eq!(on_the_hub(&s), hub, "{to} spokes");
            }
        }

        // The count changed before the rebuild ended: the names are those of the design as it opened.
        let mut early = windowed();
        early.execute("doc.open", &json!({"path": path})).unwrap();
        assert!(early.rechecking());
        count(&mut early, 5);
        said_once(&early.settle_recheck(true));
        stored(&early);
        assert_eq!(on_the_hub(&early), hub, "edited early");
        early.execute("edit.undo", &json!({})).unwrap();
        stored(&early);
        assert_eq!(on_the_hub(&early), hub, "undone");
    }

    /// A model saved while the checks of its features ran ([`solidcraft_doc::Model::saved_unchecked`])
    /// is written as another build's: no build takes it as the design's model, so a script's open
    /// evaluates the design, while a window shows it at once and rebuilds the design beside
    /// itself. The rebuild is never compared with it: a body the checks would have changed is
    /// not kept as it was saved.
    #[test]
    fn a_model_saved_while_its_checks_ran_opens_at_once_in_a_window_and_is_never_kept_as_saved() {
        let dir = tempfile::tempdir().unwrap();
        let windowed = || Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30})).unwrap();
        s.execute("solid.fillet", &json!({"edges": [[10, 10, 30]], "radius": 2})).unwrap();
        assert!(s.model.saved_unchecked(&s.doc).is_none(), "no check runs: the model is saved as checked");
        // The bodies as shown before a check ended: 40 tall.
        let mut other = Session::default();
        other.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 40})).unwrap();
        other.execute("solid.fillet", &json!({"edges": [[10, 10, 40]], "radius": 2})).unwrap();
        let mut unchecked = s.model.saved(&s.doc).unwrap();
        unchecked.bodies = other.model.saved(&other.doc).unwrap().bodies;
        unchecked.records["unchecked"] = json!(true);
        let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&unchecked)).unwrap();
        let path = dir.path().join("unchecked.sc");
        std::fs::write(&path, bytes).unwrap();
        let file = solidcraft_io::read_design_file_once(&path.to_string_lossy(), None::<fn(solidcraft_io::DesignPreview)>, false).unwrap();
        assert!(file.model.is_none() && file.stale.as_ref().is_some_and(solidcraft_doc::SavedModel::is_unchecked), "read as another build's");
        let mut scripted = Session::default();
        scripted.execute("doc.open", &json!({"path": path, "reuse_import": false})).unwrap();
        assert!(scripted.model.recomputed > 0 && !scripted.rechecking());
        assert_eq!(scripted.doc.features.len(), 2, "nothing is kept as saved");
        let mut opened = windowed();
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        assert_eq!(opened.model.recomputed, 0);
        assert_eq!(volumes(&opened), volumes(&other), "shown as saved at once");
        // What came out differently is said, and shown as rebuilt: nothing is kept as saved.
        let said = opened.settle_recheck(true).join(" ");
        assert!(!said.contains("Saved Model"), "{said}");
        assert_eq!(opened.doc.features.len(), 2);
        assert_eq!(volumes(&opened), volumes(&s), "this build's model once rebuilt");
    }

    fn volumes(s: &Session) -> Vec<(String, f64)> {
        s.model.state().bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).unwrap().volume)).collect()
    }

    /// #39055: a rebuild that finds one body more names those after it one on. The bodies kept as
    /// saved are not in the design a second time under their new names. A body the saved design
    /// never had, of a step that built when it was saved, is left out too (#37589).
    #[test]
    fn a_rebuild_with_one_body_more_leaves_no_saved_body_in_twice() {
        let dir = tempfile::tempdir().unwrap();
        // One extrude, 1 mm high, of the rectangles (x, width, height) in one sketch.
        let plates = |rects: &[(f64, f64, f64)]| {
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
            for (x, w, h) in rects {
                s.execute("sketch.rectangle.two_point", &json!({"p0": [x, 0], "p1": [x + w, h]})).unwrap();
            }
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("solid.extrude", &json!({"sketch": "S", "profiles": "all", "distance": 1})).unwrap();
            s
        };
        let rounded = |s: &Session| volumes(s).iter().map(|(_, v)| v.round()).collect::<Vec<_>>();
        let open = |name: &str, now: &Session, saved: &Session| {
            let path = with_stale_model(dir.path(), name, &now.doc, &saved.model.saved(&saved.doc).unwrap());
            let mut opened = Session::default();
            let reply = opened.execute("doc.open", &json!({"path": path})).unwrap();
            let said = reply["warnings"].to_string();
            assert!(said.contains("came out differently") && !said.contains("could not be kept"), "{reply}");
            (opened, said)
        };
        let (a, b, c) = ((0.0, 10.0, 10.0), (20.0, 5.0, 6.0), (30.0, 4.0, 5.0));
        let now = plates(&[a, b, c]);
        assert_eq!(rounded(&now), [100.0, 30.0, 20.0]);

        // Saved without the first: Body1 and Body2 are what is now Body2 and Body3.
        let saved = plates(&[b, c]);
        assert_eq!(rounded(&saved), [30.0, 20.0]);
        let (mut opened, said) = open("one-more.sc", &now, &saved);
        assert_eq!(volumes(&opened).len(), 2, "{:?}", volumes(&opened));
        assert!(said.contains("also builds a body (100.000 mm³) from"), "the new one is named: {said}");
        for body in &saved.model.state().bodies {
            assert_eq!(crate::cmd::open_saved_model::difference(body, opened.model.state().body(&body.name)), None);
        }
        opened.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(rounded(&opened), [100.0, 30.0, 20.0]);

        // Saved without the last, the first wider: the last is no saved body, and is left out. It is
        // named, and Undo brings it in.
        let (mut opened, said) = open("a-new-one.sc", &now, &plates(&[(0.0, 12.0, 10.0), b]));
        let mut kept = rounded(&opened);
        kept.sort_by(f64::total_cmp);
        assert_eq!(kept, [30.0, 120.0]);
        assert!(said.contains("This version also builds Body3") && said.contains("left out with Body1"), "{said}");
        opened.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(rounded(&opened), [100.0, 30.0, 20.0]);
    }

    /// A bar `long` by 10 by `high`, "A", with two slots across it from its top down to z = `floor`,
    /// at 45 to 50 and 70 to 75, and its edge at x = 0, y = 0 rounded by `round`.
    fn slotted_bar(long: f64, high: f64, floor: f64, round: f64) -> Session {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "A", "length": long, "width": 10, "height": high})).unwrap();
        s.execute("solid.fillet", &json!({"edges": [[0, 0, high / 2.0]], "radius": round})).unwrap();
        let plane = json!({"origin": [0, 0, floor], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        s.execute("sketch.create", &json!({"plane": plane, "name": "S"})).unwrap();
        for x in [45, 70] {
            s.execute("sketch.rectangle.two_point", &json!({"p0": [x, -1], "p1": [x + 5, 11]})).unwrap();
        }
        s.execute("sketch.finish", &json!({})).unwrap();
        let cut = json!({"sketch": "S", "profiles": "all", "distance": 20, "operation": "cut", "targets": ["A"]});
        s.execute("solid.extrude", &cut).unwrap();
        s
    }

    /// What `now`'s design shows once opened from a file with the model of `saved`, sorted by volume,
    /// what the open says, and how many bodies one Undo shows.
    fn opened_with(now: &Document, saved: &Session, unsure: bool) -> (Vec<(String, f64)>, String, usize) {
        let dir = tempfile::tempdir().unwrap();
        let path = with_stale_model(dir.path(), "bar.sc", now, &saved.model.saved(&saved.doc).unwrap());
        if unsure {
            crate::cmd::open_saved_model::SHORT_OF_WORK.with(|names| names.borrow_mut().push("A".into()));
        }
        let mut opened = Session::default();
        let said = opened.execute("doc.open", &json!({"path": path})).unwrap()["warnings"].to_string();
        crate::cmd::open_saved_model::SHORT_OF_WORK.with(|names| names.borrow_mut().clear());
        let mut shown = volumes(&opened);
        shown.sort_by(|a, b| a.1.total_cmp(&b.1));
        let _ = opened.execute("edit.undo", &json!({}));
        (shown, said, volumes(&opened).len())
    }

    /// APP-182, decision 247: pieces only the rebuild has are shown and named, however the saved body
    /// they were split from compares with its rebuild: the same, not verified, different, and beside a
    /// step that no longer builds. The bar of 100 comes in pieces of 45, 20 and 25; the one saved was
    /// only 47 long, so its slots left it one.
    #[test]
    fn pieces_only_the_rebuild_has_are_shown_and_named_beside_a_kept_body() {
        let now = slotted_bar(100.0, 10.0, -1.0, 1.0);
        let first = 45.0 * 10.0 * 10.0 - (1.0 - std::f64::consts::FRAC_PI_4) * 10.0;
        let fails = {
            let mut doc = (*now.doc).clone();
            let fillet = doc.features.iter_mut().find_map(|f| match &mut f.kind {
                solidcraft_doc::FeatureKind::Fillet { radius, .. } => Some(radius),
                _ => None,
            });
            *fillet.unwrap() = "5000".into();
            doc
        };
        let cases: [(&str, &Document, f64, bool, &str); 4] = [
            ("the same", &now.doc, 10.0, false, ""),
            ("not verified", &now.doc, 10.0, true, "could not be verified"),
            ("different", &now.doc, 9.0, false, "A came out differently"),
            ("a step fails", &fails, 10.0, false, "can't be rebuilt in this version"),
        ];
        for (case, doc, high, unsure, words) in cases {
            let (shown, said, undone) = opened_with(doc, &slotted_bar(47.0, high, -1.0, 1.0), unsure);
            let want = [2000.0, 2500.0, first * high / 10.0];
            assert!(shown.len() == 3 && shown.iter().zip(want).all(|((_, v), want)| (v - want).abs() < 1e-6), "{case}: {shown:?}, {said}");
            for (name, size) in [(&shown[0].0, "2000.000"), (&shown[1].0, "2500.000")] {
                assert!(said.contains(&format!("{name} ({size} mm³) was not in the design when it was saved")), "{case}: {said}");
            }
            assert!(said.contains(words) && !said.contains("also builds"), "{case}: {said}");
            assert_eq!(undone, 3, "{case}");
        }
    }

    /// Of a bar saved in one piece that the rebuild parts, the pieces go with the saved bar, whose
    /// material they are, and nothing is said of them. Where they stick out of it (it was saved 8 high,
    /// they are 10), they can't be shown beside it, so each is named. The other way round, the pieces
    /// that only the saved design has are kept, and said to be no longer built.
    #[test]
    fn pieces_of_a_body_saved_whole_are_not_shown_beside_it_and_saved_pieces_are_kept() {
        let parted = slotted_bar(100.0, 10.0, -1.0, 1.0);
        let whole = slotted_bar(100.0, 10.0, 5.0, 1.0);
        let (shown, said, undone) = opened_with(&parted.doc, &whole, false);
        assert!(shown.len() == 1 && said.contains("A came out differently"), "{shown:?}, {said}");
        assert!(!said.contains("also builds") && !said.contains("was not in the design"), "{said}");
        assert_eq!(undone, 3);

        let (shown, said, _) = opened_with(&parted.doc, &slotted_bar(100.0, 8.0, 5.0, 1.0), false);
        assert_eq!(shown.len(), 1, "{shown:?}, {said}");
        let overlaps =
            "as a body of its own. It may overlap a body that is kept as it was saved, so it is left out; Undo or Use Rebuilt Body shows it";
        assert_eq!(said.matches(overlaps).count(), 2, "{said}");
        assert!(said.contains("(2000.000 mm³)") && said.contains("(2500.000 mm³)"), "{said}");

        let (shown, said, undone) = opened_with(&whole.doc, &parted, false);
        assert_eq!(shown.len(), 3, "{shown:?}, {said}");
        assert_eq!(said.matches("it is no longer built").count(), 2, "{said}");
        assert_eq!(undone, 1);
    }

    /// A design opened from a model another build saved, whose rebuild here gives a body another
    /// shape, keeps the body as it was saved (the model the user saw): a Remove feature and a base
    /// feature holding the saved B-rep, one undo step that gives the rebuilt body back, an unsaved
    /// design, and a warning naming the body and what differed. A rebuild that matches changes
    /// nothing.
    ///
    /// Test change: the matching rebuild opens an unstamped design, and unstamped means built on
    /// solidcore (main's rule); this branch builds on scx, so the warning is expected: its one
    /// warning is the kernel route's, where main's had none.
    #[test]
    fn a_rebuild_that_differs_from_the_saved_model_keeps_the_saved_model() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30})).unwrap();
        s.execute("solid.fillet", &json!({"edges": [[10, 10, 30]], "radius": 2})).unwrap();
        let rebuilt = volumes(&s);
        // The same timeline, built as the other build built it: 40 tall.
        let mut other = Session::default();
        other.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 40})).unwrap();
        other.execute("solid.fillet", &json!({"edges": [[10, 10, 40]], "radius": 2})).unwrap();
        let as_saved = volumes(&other);
        assert!((as_saved[0].1 - rebuilt[0].1).abs() > 1.0);
        // The same block built another way (a sketch extruded: its faces numbered and held
        // otherwise) is the same body; the 40 tall one is not.
        let mut extruded = Session::default();
        extruded.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        extruded.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [10, 20]})).unwrap();
        extruded.execute("sketch.finish", &json!({})).unwrap();
        extruded.execute("solid.extrude", &json!({"profiles": [{"point": [5, 5]}], "distance": 30, "body_name": "Block"})).unwrap();
        let mut plain = Session::default();
        plain.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30})).unwrap();
        let (a, b) = (plain.model.state(), extruded.model.state());
        let differs = crate::cmd::open_saved_model::difference;
        assert_eq!(differs(a.body("Block").unwrap(), b.body("Block")), None);
        assert!(differs(a.body("Block").unwrap(), other.model.state().body("Block")).is_some());
        // A hole moved 5 mm keeps the volume and the area: still a different body, and the saved
        // one wins on open.
        let holed = |x: f64| {
            let mut h = Session::default();
            h.execute("solid.box", &json!({"body_name": "Block", "length": 40, "width": 20, "height": 10})).unwrap();
            h.execute("solid.cylinder", &json!({"radius": 3, "height": 20, "base": [x, 10, -5], "operation": "cut"})).unwrap();
            h
        };
        let (here, moved) = (holed(10.0), holed(15.0));
        let (vh, vm) = (volumes(&here), volumes(&moved));
        assert!((vh[0].1 - vm[0].1).abs() < 1e-9 * vh[0].1, "{vh:?} {vm:?}");
        assert!(differs(moved.model.state().body("Block").unwrap(), here.model.state().body("Block")).is_some());
        let hole = with_stale_model(dir.path(), "hole.sc", &here.doc, &moved.model.saved(&moved.doc).unwrap());
        let mut opened = Session::default();
        let reply = opened.execute("doc.open", &json!({"path": hole})).unwrap();
        assert!(opened.doc.find_feature("Block Saved Model").is_some(), "{reply}");
        assert!(differs(moved.model.state().body("Block").unwrap(), opened.model.state().body("Block")).is_none(), "the hole where it was saved");

        // The rebuild matches the saved model: the design opens as it is, nothing to undo.
        let same = with_stale_model(dir.path(), "same.sc", &s.doc, &s.model.saved(&s.doc).unwrap());
        let mut opened = Session::default();
        let reply = opened.execute("doc.open", &json!({"path": same})).unwrap();
        assert_eq!(opened.doc.features.len(), 2, "{reply}");
        assert!(opened.undo.is_empty() && !opened.is_dirty());
        let warnings: Vec<&str> = reply.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
        assert_eq!(warnings.len(), 1, "{reply}");
        assert!(warnings[0].starts_with("This design was built on the kernel route \"all solidcore\""), "{reply}");

        // It differs: the saved model wins.
        let differs = with_stale_model(dir.path(), "differs.sc", &s.doc, &other.model.saved(&other.doc).unwrap());
        // --in uses the timeline, then its own kept rebuild. Neither open can let
        // the next doc.open skip comparing and keeping the older body (#29965).
        let bytes = std::fs::read(&differs).unwrap();
        for first in [true, false] {
            let (cli, _) = Session::opened_container_at(&bytes, &differs.to_string_lossy(), solidcraft_kernel::Validation::default(), true).unwrap();
            assert_eq!(cli.model.recomputed > 0, first);
            assert_eq!(volumes(&cli), rebuilt);
            assert!(!cli.is_dirty());
        }
        let mut opened = Session::default();
        let reply = opened.execute("doc.open", &json!({"path": differs})).unwrap();
        let names: Vec<&str> = opened.doc.features.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Box1", "Fillet1", "Remove Block", "Block Saved Model"], "{reply}");
        assert!(opened.model.results.iter().all(|r| r.error.is_none()));
        let kept = volumes(&opened);
        assert_eq!(kept.len(), 1);
        assert!((kept[0].1 - as_saved[0].1).abs() < 1e-6, "{kept:?} {as_saved:?}");
        let saved_state = other.model.state();
        assert!(crate::cmd::open_saved_model::difference(saved_state.body("Block").unwrap(), opened.model.state().body("Block")).is_none());
        let warning = reply["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ");
        assert!(warning.contains("Block") && warning.contains("Undo") && warning.contains("Block Saved Model"), "{warning}");
        assert!(warning.contains("volume"), "says what differed: {warning}");
        assert!(opened.is_dirty(), "keeping the saved model is a change to save");
        assert_eq!(opened.undo.len(), 1, "one undo step");
        // Editable at once, and Undo gives the rebuilt body.
        opened.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(opened.doc.features.len(), 2);
        assert!((volumes(&opened)[0].1 - rebuilt[0].1).abs() < 1e-6);
        opened.execute("edit.redo", &json!({})).unwrap();
        assert!((volumes(&opened)[0].1 - as_saved[0].1).abs() < 1e-6);

        // Saved and opened again (by this build), the kept body stays as it was saved.
        let again = dir.path().join("again.sc");
        opened.execute("file.save_as", &json!({"path": again})).unwrap();
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path": again})).unwrap();
        reopened.model = solidcraft_doc::Model::default();
        reopened.refresh();
        assert!((volumes(&reopened)[0].1 - as_saved[0].1).abs() < 1e-6);

        // Hostile: a saved model with a body the timeline no longer builds at all, and one the
        // design never had: each comes back as it was saved, nothing panics.
        let mut extra = Session::default();
        extra.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30})).unwrap();
        extra.execute("solid.fillet", &json!({"edges": [[10, 10, 30]], "radius": 2})).unwrap();
        extra
            .execute("solid.box", &json!({"body_name": "Ghost", "corner": [50, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"}))
            .unwrap();
        let hostile = with_stale_model(dir.path(), "hostile.sc", &s.doc, &extra.model.saved(&extra.doc).unwrap());
        let mut opened = Session::default();
        let reply = opened.execute("doc.open", &json!({"path": hostile})).unwrap();
        let names: Vec<&str> = opened.doc.features.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Box1", "Fillet1", "Ghost Saved Model"], "Block matches; Ghost is brought back: {reply}");
        assert!(reply["warnings"].to_string().contains("Ghost"), "{reply}");
        assert_eq!(opened.model.state().bodies.len(), 2);
    }

    /// A caller that goes on with the rebuild (the command line's `--in`) is told of the same
    /// differences `doc.open` finds, and keeps the rebuilt bodies: a body of another size with
    /// both volumes, a moved hole (the same volume), and a body no longer built. Nothing is said of
    /// a rebuild that matches, nor against a model saved while its checks ran (#36738).
    #[test]
    fn a_rebuild_used_as_it_is_says_how_it_differs_from_the_saved_model() {
        let block = |height: f64, hole: f64| {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"body_name": "Block", "length": 40, "width": 20, "height": height})).unwrap();
            s.execute("solid.cylinder", &json!({"radius": 3, "height": 60, "base": [hole, 10, -5], "operation": "cut"})).unwrap();
            s
        };
        let here = block(10.0, 10.0);
        let said = |other: &Session| here.rebuilt_differently(&other.model.saved(&other.doc).unwrap());
        assert_eq!(said(&here), Vec::<String>::new());

        // 40 x 20 less the 3 mm hole, 20 and 10 mm tall: (800 - 9 pi) x height.
        let taller = said(&block(20.0, 10.0));
        let area = 800.0 - 9.0 * std::f64::consts::PI;
        let volumes_said = |saved: f64| format!("volume {:.3} mm³ saved, {:.3} mm³ rebuilt", saved * area, 10.0 * area);
        let moved = said(&block(10.0, 15.0));
        for (lines, saved) in [(&taller, 20.0), (&moved, 10.0)] {
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert!(lines[0].starts_with("Block came out differently") && lines[0].ends_with("the rebuilt body is used"), "{lines:?}");
            assert_eq!(lines[0].matches(&volumes_said(saved)).count(), 1, "{lines:?}");
            assert_eq!(lines[0].matches("volume").count(), 1, "{lines:?}");
        }

        let mut extra = block(10.0, 10.0);
        extra
            .execute("solid.box", &json!({"body_name": "Ghost", "corner": [50, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"}))
            .unwrap();
        let gone = said(&extra);
        assert_eq!(gone.len(), 1, "Block matches: {gone:?}");
        assert!(gone[0].starts_with("Ghost ") && gone[0].ends_with("used without it"), "{gone:?}");
        assert!(gone[0].contains("(it is no longer built; volume 125.000 mm³ saved)"), "{gone:?}");

        // From a file: only the model of another build is read, never one this build takes.
        let dir = tempfile::tempdir().unwrap();
        let other = block(20.0, 10.0);
        let stale = with_stale_model(dir.path(), "stale.sc", &here.doc, &other.model.saved(&other.doc).unwrap());
        let read = solidcraft_io::read_stale_model(&std::fs::read(stale).unwrap()).unwrap();
        assert_eq!(here.rebuilt_differently(&read), taller);
        let current = here.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
        assert!(DesignContainerReader::new(Cursor::new(current.as_slice())).unwrap().has_model_cache());
        assert!(solidcraft_io::read_stale_model(&current).is_none());

        // A mesh body has its volumes in the line once: 10 x 20 x 40 saved, 10 x 20 x 30 rebuilt.
        let mesh = |height: f64| {
            let stl = dir.path().join("Cast.stl");
            let mut solid = Session::default();
            solid.execute("solid.box", &json!({"body_name": "Cast", "length": 10, "width": 20, "height": height})).unwrap();
            solid.execute("file.export", &json!({"path": stl})).unwrap();
            let mut s = Session::default();
            s.execute("file.insert_mesh", &json!({"path": stl})).unwrap();
            assert!(s.model.state().bodies.iter().all(|b| b.body.is_mesh()) && s.model.state().bodies.len() == 1);
            s
        };
        let (rebuilt, saved) = (mesh(30.0), mesh(40.0));
        let lines = rebuilt.rebuilt_differently(&saved.model.saved(&saved.doc).unwrap());
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("volume 8000.000 mm³ saved, 6000.000 mm³ rebuilt"), "{lines:?}");
        assert_eq!(lines[0].matches("volume").count(), 1, "{lines:?}");

        let taller = block(20.0, 10.0);
        let mut unchecked = taller.model.saved(&taller.doc).unwrap();
        unchecked.records["unchecked"] = json!(true);
        assert!(unchecked.is_unchecked());
        assert_eq!(here.rebuilt_differently(&unchecked), Vec::<String>::new());
    }

    /// A pattern copy with no material of its own takes its seed's. Kept as saved on open (a
    /// Remove feature and a base feature), it is no copy any more: it keeps the seed's material
    /// as its own, so the part's mass does not change; Undo gives the rebuilt copy, still
    /// inheriting.
    #[test]
    fn a_copy_kept_as_saved_keeps_the_material_it_inherited() {
        let dir = tempfile::tempdir().unwrap();
        let build = |spacing: f64| {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new"}))
                .unwrap();
            s.execute("solid.pattern.rectangular", &json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": 2, "spacing1": spacing})).unwrap();
            s.execute("material.assign", &json!({"bodies": ["Block"], "material": "Steel"})).unwrap();
            s
        };
        let measure = |s: &mut Session| -> (f64, Vec<(String, String)>) {
            let m = s.execute("inspect.measure", &json!({})).unwrap();
            let bodies = m["bodies"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| (b["name"].as_str().unwrap_or_default().to_string(), b["material"].as_str().unwrap_or_default().to_string()))
                .collect();
            (m["total"]["mass_g"].as_f64().unwrap(), bodies)
        };
        let mut s = build(25.0);
        assert!(!s.doc.materials.contains_key("Block (2)"), "the copy inherits: {:?}", s.doc.materials);
        assert_eq!(s.doc.body_material("Block (2)"), "Steel");
        let (mass, _) = measure(&mut s);
        // The other build placed the copy 30 mm away: the copy differs, the seed does not.
        let other = build(30.0);
        let path = with_stale_model(dir.path(), "copy.sc", &s.doc, &other.model.saved(&other.doc).unwrap());
        let mut opened = Session::default();
        let reply = opened.execute("doc.open", &json!({"path": path})).unwrap();
        assert!(opened.doc.find_feature("Block (2) Saved Model").is_some(), "{reply}");
        assert!(opened.doc.find_feature("Block Saved Model").is_none(), "{reply}");
        assert_eq!(opened.doc.body_material("Block (2)"), "Steel", "{:?}", opened.doc.materials);
        assert_eq!(opened.doc.body_material("Block"), "Steel");
        let (kept_mass, bodies) = measure(&mut opened);
        assert_eq!(bodies.len(), 2, "{bodies:?}");
        assert!(bodies.iter().all(|(_, m)| m == "Steel"), "{bodies:?}");
        assert!((kept_mass - mass).abs() < 1e-6 * mass, "{kept_mass} g kept, {mass} g as saved");
        // Undo gives the rebuilt copy, which inherits again.
        opened.execute("edit.undo", &json!({})).unwrap();
        assert!(!opened.doc.materials.contains_key("Block (2)"));
        assert_eq!(opened.doc.body_material("Block (2)"), "Steel");
    }

    /// Opening a design saved by another build with `read_only: true` keeps any differing saved
    /// body as saved without marking the read-only session dirty, in both synchronous open and
    /// windowed `settle_recheck`, so `document.close` succeeds; deliberate edits on a read-only
    /// session still stay dirty (#30071).
    #[test]
    fn read_only_open_keeping_saved_model_stays_clean_and_closes() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 30})).unwrap();
        s.execute("solid.fillet", &json!({"edges": [[10, 10, 30]], "radius": 2})).unwrap();
        let mut other = Session::default();
        other.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 20, "height": 40})).unwrap();
        other.execute("solid.fillet", &json!({"edges": [[10, 10, 40]], "radius": 2})).unwrap();
        let as_saved = volumes(&other);
        let mut differs = s.model.saved(&s.doc).unwrap();
        differs.bodies = other.model.saved(&other.doc).unwrap().bodies;
        bump_result_numbers(&mut differs);
        let path = with_stale_model(dir.path(), "differs_ro.sc", &s.doc, &differs);

        // Synchronous open (`keep_saved_model`): kept as saved, clean, closable.
        let mut sync_ro = Session::default();
        let reply = sync_ro.execute("doc.open", &json!({"path": path, "read_only": true, "reuse_import": false})).unwrap();
        assert_eq!(reply["read_only"], json!(true));
        assert!(sync_ro.read_only);
        assert!(sync_ro.doc.find_feature("Block Saved Model").is_some(), "{reply}");
        assert!((volumes(&sync_ro)[0].1 - as_saved[0].1).abs() < 1e-6);
        assert!(!sync_ro.is_dirty(), "read-only open keeping saved model must stay clean");
        sync_ro.execute("document.close", &json!({})).unwrap();

        // Windowed open (`settle_recheck`): kept as saved after rebuild settles, clean, closable.
        let mut win_ro = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        win_ro.execute("doc.open", &json!({"path": path, "read_only": true, "reuse_import": false})).unwrap();
        assert!(win_ro.read_only && win_ro.rechecking() && !win_ro.is_dirty());
        let said = win_ro.settle_recheck(true).join(" ");
        assert!(said.contains("Block Saved Model"), "{said}");
        assert!(!win_ro.is_dirty(), "read-only settle_recheck keeping saved model must stay clean");
        win_ro.execute("document.close", &json!({})).unwrap();

        // Deliberate edits on a read-only session stay dirty and refuse document.close with save_as guidance.
        let mut edited_ro = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        edited_ro.execute("doc.open", &json!({"path": path, "read_only": true, "reuse_import": false})).unwrap();
        edited_ro.execute("solid.box", &json!({"length": 4, "width": 4, "height": 4, "corner": [50, 0, 0]})).unwrap();
        let _ = edited_ro.settle_recheck(true);
        assert!(edited_ro.is_dirty(), "deliberate edit on read-only design must remain dirty");
        let err = edited_ro.execute("document.close", &json!({})).unwrap_err();
        assert!(err.to_string().contains("file.save_as"), "{err}");
    }

    /// A linked component's body that came out differently is shown as rebuilt and the design stays as it
    /// was read. Every open of the file says so, not only the first: the rebuild is not kept for the
    /// next open, which would take it without comparing.
    #[test]
    fn a_linked_body_that_came_out_differently_is_said_on_every_open() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("bracket.scprt");
        let assembly = |name: &str, height: f64| {
            let mut p = Session::default();
            p.execute("solid.box", &json!({"body_name": "Bracket", "length": 10, "width": 20, "height": height})).unwrap();
            p.execute("file.save_as", &json!({"path": part})).unwrap();
            let mut s = Session::default();
            s.execute("file.save_as", &json!({"path": dir.path().join(name)})).unwrap();
            s.execute("component.insert_design", &json!({"path": part})).unwrap();
            s
        };
        let other = assembly("other.scasm", 40.0);
        let mut saved = other.model.saved(&other.doc).unwrap();
        bump_result_numbers(&mut saved);
        let now = assembly("frame.scasm", 30.0);
        let path = with_stale_model(dir.path(), "frame.scasm", &now.doc, &saved);
        for open in ["first", "second", "third"] {
            let mut s = Session::default();
            let reply = s.execute("doc.open", &json!({"path": path})).unwrap();
            assert!(reply["warnings"].to_string().contains("Bracket came out differently"), "the {open} open: {reply}");
            assert!(!s.is_dirty(), "the {open} open");
            crate::wait_for_kept_designs();
        }
    }

    /// A body a link made that differs from another build's saved model is never frozen behind
    /// `Remove` + `Saved Model` on open or in `settle_recheck`, so `component.update_links` keeps
    /// updating it; a body this design made that differs, at the root or inside the linked
    /// component, is still kept as saved.
    #[test]
    fn linked_component_is_not_frozen_behind_saved_model_on_open() {
        let dir = tempfile::tempdir().unwrap();
        let part_path = dir.path().join("bracket.scprt");
        let write_part = |height: f64| {
            let mut p = Session::default();
            p.execute("solid.box", &json!({"body_name": "Bracket", "length": 10, "width": 20, "height": height})).unwrap();
            p.execute("file.save_as", &json!({"path": part_path})).unwrap();
        };
        let vol = |s: &Session, name: &str| -> f64 {
            let state = s.model.state();
            let body = state.body(name).unwrap_or_else(|| panic!("missing body {name}"));
            solidcraft_kernel::measure(&body.body).unwrap().volume
        };

        // 1. Saved model built when the linked part was 40 mm tall and the local box was 20 mm tall.
        write_part(40.0);
        let mut other = Session::default();
        other.execute("file.save_as", &json!({"path": dir.path().join("other.scasm")})).unwrap();
        other.execute("component.insert_design", &json!({"path": part_path})).unwrap();
        other.execute("component.activate", &json!({"component": 0})).unwrap();
        other.execute("solid.box", &json!({"body_name": "Local", "length": 10, "width": 10, "height": 20, "corner": [50, 0, 0]})).unwrap();
        let mut saved_mixed = other.model.saved(&other.doc).unwrap();
        bump_result_numbers(&mut saved_mixed);

        // 2. Current assembly: linked part rebuilt at 30 mm tall, local box rebuilt at 10 mm tall.
        write_part(30.0);
        let mut asm = Session::default();
        asm.execute("file.save_as", &json!({"path": dir.path().join("frame.scasm")})).unwrap();
        asm.execute("component.insert_design", &json!({"path": part_path})).unwrap();
        asm.execute("component.activate", &json!({"component": 0})).unwrap();
        asm.execute("solid.box", &json!({"body_name": "Local", "length": 10, "width": 10, "height": 10, "corner": [50, 0, 0]})).unwrap();
        let mixed_path = with_stale_model(dir.path(), "frame.scasm", &asm.doc, &saved_mixed);

        let mut sync = Session::default();
        let reply = sync.execute("doc.open", &json!({"path": mixed_path, "reuse_import": false})).unwrap();
        assert!(sync.doc.find_feature("Local Saved Model").is_some(), "local body still kept as saved: {reply}");
        assert!(sync.doc.find_feature("Remove Bracket").is_none(), "linked body must not be removed: {reply}");
        assert!(sync.doc.find_feature("Bracket Saved Model").is_none(), "linked body must not be frozen: {reply}");
        assert!((vol(&sync, "Local") - 2000.0).abs() < 1e-6);
        assert!((vol(&sync, "Bracket") - 6000.0).abs() < 1e-6);
        let warning = reply["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ");
        assert!(warning.contains("Bracket") && warning.contains("linked component"), "{warning}");

        write_part(50.0);
        sync.execute("component.update_links", &json!({})).unwrap();
        assert!((vol(&sync, "Bracket") - 10_000.0).abs() < 1e-6, "linked component must still follow its file");

        // 3. Windowed `settle_recheck` when only the linked component differs keeps the document clean.
        write_part(40.0);
        let mut other_link = Session::default();
        other_link.execute("file.save_as", &json!({"path": dir.path().join("other_link.scasm")})).unwrap();
        other_link.execute("component.insert_design", &json!({"path": part_path})).unwrap();
        let mut saved_link = other_link.model.saved(&other_link.doc).unwrap();
        bump_result_numbers(&mut saved_link);

        write_part(30.0);
        let mut asm_link = Session::default();
        asm_link.execute("file.save_as", &json!({"path": dir.path().join("link_only.scasm")})).unwrap();
        asm_link.execute("component.insert_design", &json!({"path": part_path})).unwrap();
        let link_path = with_stale_model(dir.path(), "link_only.scasm", &asm_link.doc, &saved_link);

        let mut win = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        win.execute("doc.open", &json!({"path": link_path, "reuse_import": false})).unwrap();
        assert!((vol(&win, "Bracket") - 8000.0).abs() < 1e-6, "shown as saved before recheck settles");
        let said = win.settle_recheck(true).join(" ");
        assert!(said.contains("Bracket") && said.contains("linked component"), "{said}");
        assert!(win.doc.find_feature("Remove Bracket").is_none());
        assert!(win.doc.find_feature("Bracket Saved Model").is_none());
        assert!(!win.is_dirty(), "skipping a linked body must leave the design clean");
        assert!(win.undo.is_empty(), "no undo step when nothing was frozen");
        assert!((vol(&win, "Bracket") - 6000.0).abs() < 1e-6);

        write_part(50.0);
        win.execute("component.update_links", &json!({})).unwrap();
        assert!((vol(&win, "Bracket") - 10_000.0).abs() < 1e-6, "linked component must update after settle_recheck");

        // 4. A body this design made inside the linked component is not the link's: one that
        // differs is still kept as saved, while the link's own body, which matches, is left alone.
        let inside = |file: &str, height: f64| {
            let mut a = Session::default();
            a.execute("file.save_as", &json!({"path": dir.path().join(file)})).unwrap();
            let comp = a.execute("component.insert_design", &json!({"path": part_path})).unwrap()["component"].as_u64().unwrap();
            a.execute("component.activate", &json!({"component": comp})).unwrap();
            let made = json!({"body_name": "Inside", "length": 10, "width": 10, "height": height, "corner": [50, 0, 0], "operation": "new"});
            a.execute("solid.box", &made).unwrap();
            a
        };
        let other_inside = inside("other_inside.scasm", 20.0);
        let mut saved_inside = other_inside.model.saved(&other_inside.doc).unwrap();
        bump_result_numbers(&mut saved_inside);
        let asm_inside = inside("inside.scasm", 10.0);
        let inside_path = with_stale_model(dir.path(), "inside.scasm", &asm_inside.doc, &saved_inside);
        let mut opened = Session::default();
        let reply = opened.execute("doc.open", &json!({"path": inside_path, "reuse_import": false})).unwrap();
        assert!(opened.doc.find_feature("Inside Saved Model").is_some(), "a local body in a linked component is still kept: {reply}");
        assert!(opened.doc.find_feature("Bracket Saved Model").is_none(), "{reply}");
        assert!((vol(&opened, "Inside") - 2000.0).abs() < 1e-6);
        assert!((vol(&opened, "Bracket") - 10_000.0).abs() < 1e-6);
    }

    #[test]
    fn save_uses_only_warm_meshes_and_open_preview_does_not_replace_evaluation() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":20,"height":30})).unwrap();
        assert!(saved_preview(&s).is_none(), "save must not triangulate a cold body");
        let state = s.world_state().unwrap();
        for body in &state.bodies {
            body.mesh();
        }
        let save_path = std::env::temp_dir().join(format!("solidcraft-preview-save-{}.solidcraft", std::process::id()));
        s.execute("file.save", &json!({"path":save_path})).unwrap();
        let saved = std::fs::read(&save_path).unwrap();
        assert!(solidcraft_io::read_design_geometry(&saved).is_some(), "ordinary saves keep the evaluated model");
        assert!(!saved.windows(b"cache/preview.bin".len()).any(|s| s == b"cache/preview.bin"), "ordinary saves omit redundant display meshes");
        s.execute("file.save", &json!({"path":save_path,"preview":true})).unwrap();
        assert!(solidcraft_io::read_design_preview(&std::fs::read(&save_path).unwrap()).is_some());
        let _ = std::fs::remove_file(&save_path);
        let _ = std::fs::remove_file(format!("{}.bak", save_path.display()));
        let mut preview = saved_preview(&s).unwrap();
        // A checksum-valid but forged cached shape must not become editable geometry.
        for mesh in &mut preview.meshes {
            mesh.positions = mesh.positions.iter().map(|c| c * 10.0).collect();
        }
        let bytes = solidcraft_io::write_design_container_with_preview(&s.doc, solidcraft_io::DesignCompression::Fast, Some(&preview)).unwrap();
        let path = std::env::temp_dir().join(format!("solidcraft-preview-{}.solidcraft", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let seen = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let callback_seen = seen.clone();
        let mut reopened = Session {
            open_preview: Some(Box::new(move |preview| {
                callback_seen.fetch_add(preview.meshes.len(), std::sync::atomic::Ordering::Relaxed);
            })),
            ..Session::default()
        };
        reopened.execute("doc.open", &json!({"path":path})).unwrap();
        assert_eq!(seen.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert!(reopened.open_preview.is_none());
        let measured = reopened.execute("inspect.measure", &json!({})).unwrap();
        assert!((measured["bodies"][0]["volume_mm3"].as_f64().unwrap() - 6000.0).abs() < 1e-6);
        assert_eq!(*reopened.doc, *s.doc);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn preview_saves_do_not_build_cold_placements_or_persist_transient_edits() {
        let mut s = Session::default();
        let created = s.execute("component.create", &json!({"name":"PreviewPart","grounded":false})).unwrap();
        let occurrence = created["occurrence"].as_u64().unwrap();
        s.execute("solid.box", &json!({"length":2,"width":3,"height":4,"body_name":"Block","operation":"new"})).unwrap();
        for body in &s.model.state().bodies {
            body.mesh();
        }
        *s.world_cache.lock().unwrap() = None;
        assert!(saved_preview(&s).is_none());
        assert!(saved_geometry(&s, &s.doc).is_some(), "the timeline's bodies need no placement");
        assert!(s.world_cache.lock().unwrap().is_none(), "saving must not prepare cold placements");
        for body in &s.world_state().unwrap().bodies {
            body.mesh();
        }
        assert!(saved_preview(&s).is_some());
        s.execute("occurrence.move", &json!({"occurrence":occurrence,"translate":[10,0,0],"capture":false})).unwrap();
        for body in &s.world_state().unwrap().bodies {
            body.mesh();
        }
        assert!(!s.pending_moves.is_empty());
        assert!(saved_preview(&s).is_none(), "uncaptured positions are not in the saved document");
        assert!(saved_geometry(&s, &s.doc).is_none());
        s.execute("component.capture_position", &json!({})).unwrap();
        for body in &s.world_state().unwrap().bodies {
            body.mesh();
        }
        let preview = saved_preview(&s).unwrap();
        let min_x = preview.meshes.iter().flat_map(|mesh| mesh.positions.as_chunks::<3>().0.iter().map(|p| p[0])).fold(f64::INFINITY, f64::min);
        assert!((min_x - 10.0).abs() < 1e-9);
        let mut editing = s.scratch();
        editing.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
        for body in &editing.world_state().unwrap().bodies {
            body.mesh();
        }
        assert!(editing.active_sketch.is_some());
        assert!(saved_preview(&editing).is_none());
        assert!(saved_geometry(&editing, &editing.doc).is_none());
    }

    /// The preview a window's save of `s` writes and what a reader gets back from the file, with
    /// every placed body's display mesh warm, as a window that has drawn them has it.
    fn written_and_read_preview(s: &mut Session, file: &str) -> (solidcraft_io::DesignPreview, solidcraft_io::DesignPreview) {
        let world = s.world_state().unwrap();
        for body in &world.bodies {
            body.mesh();
        }
        let written = saved_preview(s).unwrap();
        let path = std::env::temp_dir().join(format!("solidcraft-{file}-{}.sc", std::process::id()));
        s.execute("file.save", &json!({"path": path, "preview": true})).unwrap();
        let read = solidcraft_io::read_design_preview(&std::fs::read(&path).unwrap()).unwrap();
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}.bak", path.display()));
        // Whatever the file keeps, a reader gets each placed body's own mesh, where it is.
        assert_eq!(read.meshes.len(), world.bodies.len());
        for (body, mesh) in world.bodies.iter().zip(&read.meshes) {
            let own = mesh_data(&s.doc, body, &body.cached_mesh().unwrap());
            assert_eq!((&mesh.name, mesh.color, &mesh.triangles), (&own.name, own.color, &own.triangles));
            assert_eq!(mesh.positions.len(), own.positions.len(), "{}", body.name);
            assert!(mesh.positions.iter().zip(own.positions.iter()).all(|(a, b)| (a - b).abs() < 1e-9), "{} is not where it is placed", body.name);
            assert_eq!(mesh.corner_normals.len(), own.corner_normals.len(), "{}", body.name);
            assert!(mesh.corner_normals.iter().zip(own.corner_normals.iter()).all(|(a, b)| (a - b).abs() < 1e-9), "{}: shading", body.name);
        }
        (written, read)
    }

    /// #31607: a part placed twenty times (a screw from the parts library, patterned) kept twenty
    /// whole display meshes in the file. It keeps one, and each further placement as a placement.
    #[test]
    fn preview_keeps_one_mesh_for_a_part_placed_many_times() {
        let mut s = Session::default();
        let root = s.active_component;
        let peg = s.execute("component.create", &json!({"name": "Peg"})).unwrap()["component"].as_u64().unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30, "corner": [3, 4, 5]})).unwrap();
        s.execute("component.activate", &json!({"component": root})).unwrap();
        let rows = json!({"components": ["Peg"], "dir1": [1, 0, 0], "count1": 5, "spacing1": 40, "dir2": [0, 1, 0], "count2": 4, "spacing2": 40});
        s.execute("solid.pattern.rectangular", &rows).unwrap();
        // One more placement, turned as well as moved and far from the others: a copy is more
        // than a shift, wherever it lies.
        let turned = s.execute("occurrence.copy", &json!({"component": peg})).unwrap()["occurrence"].as_u64().unwrap();
        let far = solidcraft_doc::rigid(
            solidcraft_values::Vec3::new(2.0e5, -3.0e5, 70.0),
            solidcraft_values::Vec3::ZERO,
            solidcraft_values::Vec3::new(1.0, 2.0, 3.0),
            0.7,
        );
        s.doc_mut().occurrences.iter_mut().find(|o| o.id == turned).unwrap().transform = far;
        s.refresh();
        let (written, read) = written_and_read_preview(&mut s, "preview-placed");
        assert_eq!(read.meshes.len(), 21);
        let kept_whole = written.meshes.iter().filter(|m| !m.positions.is_empty()).count();
        assert_eq!(kept_whole, 1, "one mesh for the part");
        assert_eq!(written.instances.iter().flatten().count(), 20, "and a placement for each further copy");
        assert!(written.instances.iter().flatten().all(|copy| copy.of == 0));
    }

    /// Two bodies whose vertices and triangles agree but whose shading normals differ are not one
    /// placed again: the second would be shaded as the first. Each is kept in full.
    #[test]
    fn preview_keeps_each_mesh_of_bodies_that_are_shaded_differently() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        let world = s.world_state().unwrap();
        let body = &world.bodies[0];
        let mesh = body.mesh();
        assert!(!mesh.normals.is_empty());
        assert!(placed_copy(0, body, &mesh, body, &mesh).is_some(), "the same mesh is its own copy in place");
        let mut shaded = (*mesh).clone();
        let n = shaded.normals[0];
        shaded.normals[0] = solidcraft_values::Vec3::new(n.y, n.z, n.x);
        assert_ne!(shaded.normals[0], n, "a box's normal lies along one axis");
        assert!(placed_copy(0, body, &mesh, body, &shaded).is_none(), "other normals: kept in full");
    }

    /// Bodies that only come from one feature are not each other placed again: a body pattern's
    /// copies and two different bodies of one component each keep their own mesh.
    #[test]
    fn preview_keeps_each_mesh_of_bodies_that_are_not_one_part_placed_again() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        let block = s.model.state().bodies[0].name.clone();
        s.execute("solid.pattern.rectangular", &json!({"bodies": [block], "dir1": [1, 0, 0], "count1": 3, "spacing1": 40})).unwrap();
        // A second part, of two bodies of different sizes, placed twice: each of its bodies is
        // kept once and placed once.
        let root = s.active_component;
        s.execute("component.create", &json!({"name": "Pair"})).unwrap();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [0, 100, 0]})).unwrap();
        s.execute("solid.box", &json!({"length": 7, "width": 5, "height": 5, "corner": [20, 100, 0], "operation": "new"})).unwrap();
        s.execute("component.activate", &json!({"component": root})).unwrap();
        s.execute("solid.pattern.rectangular", &json!({"components": ["Pair"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 50})).unwrap();
        let (written, read) = written_and_read_preview(&mut s, "preview-apart");
        assert_eq!(read.meshes.len(), 7);
        assert_eq!(written.meshes.iter().filter(|m| !m.positions.is_empty()).count(), 5, "three pattern copies and the pair, in full");
        assert_eq!(written.instances.iter().flatten().count(), 2, "the pair's second placement");
    }

    /// A save with a failing downstream feature keeps the model cache, the failing feature with
    /// its error; reopening rebuilds nothing and shows the exact error. Plain JSON and explicit
    /// `cache: false` are unchanged; an ordinary cache is silent (#18815).
    ///
    /// Test change: a save here stamps the design with scx's route (owner ruling 2026-12-09:
    /// unstamped means built on solidcore, main's rule; this branch builds on scx, so saves stamp
    /// scx), so the design read back is the session's design plus that stamp ([`stamped`]),
    /// where main's, on the all-solidcore route, had none.
    #[test]
    fn saving_a_failed_feature_reports_missing_cache_without_losing_the_design() {
        let path = std::env::temp_dir().join(format!("solidcraft-cache-error-{}.sc", std::process::id()));
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":20,"width":20,"height":20,"name":"Block"})).unwrap();
        s.execute("solid.box", &json!({"length":5,"width":5,"height":5,"corner":[0,0,15],"operation":"cut","name":"Pocket"})).unwrap();
        s.execute("solid.fillet", &json!({"edges":[[2.5,5,15]],"radius":1,"name":"Round"})).unwrap();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"corner":[40,0,0],"operation":"new","name":"Extra"})).unwrap();
        s.execute("timeline.suppress", &json!({"feature":"Pocket","suppressed":true})).unwrap();
        assert!(s.model.results.iter().any(|r| r.error.is_some()), "the suppressed Pocket leaves Round invalid");
        let saved = s.execute("file.save", &json!({"path":path})).unwrap();
        assert!(saved.get("cache_not_saved").is_none(), "the cache is saved with the failing feature: {saved}");
        // Round is kept with its error, so the cache is whole: no "saved partially" note.
        assert!(saved.get("warnings").is_none(), "{saved}");
        let bytes = std::fs::read(&path).unwrap();
        assert!(solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(&bytes)).unwrap().has_model_cache());
        assert_eq!(solidcraft_io::read_design(&bytes).unwrap().to_json(), stamped(&s.doc, &s.model).to_json(), "the authoritative design is saved");

        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path":path})).unwrap();
        assert_eq!(reopened.model.recomputed, 0, "reopening takes Round's failure from the cache, and Block and Extra");
        let block_id = s.doc.find_feature("Block").unwrap().id;
        let round_id = s.doc.find_feature("Round").unwrap().id;
        let extra_id = s.doc.find_feature("Extra").unwrap().id;
        // Taken from the file, which keeps no times here (#33202): an evaluation would have one.
        assert_eq!(reopened.model.result(block_id).unwrap().time_ms(), None);
        assert_eq!(reopened.model.result(extra_id).unwrap().time_ms(), None);
        assert_eq!(reopened.model.result(round_id).unwrap().error, s.model.result(round_id).unwrap().error);

        let disabled = s.execute("file.save", &json!({"cache":false})).unwrap();
        assert!(disabled.get("cache_not_saved").is_none());
        assert!(disabled.get("warnings").is_none(), "deliberately omitting the cache is not a warning");
        let json_path = path.with_extension("json");
        let plain = s.execute("file.save_as", &json!({"path":json_path})).unwrap();
        assert!(plain.get("cache_not_saved").is_none(), "JSON cannot contain a native model cache");
        assert!(plain.get("warnings").is_none(), "JSON cannot contain a partial model cache notice");

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&json_path);
        let _ = std::fs::remove_file(format!("{}.bak", path.display()));
    }

    /// A design with no bodies has nothing to store, also when a feature has an error: a save
    /// says nothing of the model cache, as a save of the same error beside a body does. A 5 mm
    /// sketch fillet rounds the corner whose edge Fillet1 rounds, so Fillet1 loses its edge; the
    /// plate is then removed (#36718).
    #[test]
    fn saving_a_failed_feature_without_bodies_says_nothing_of_the_model_cache() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
        s.execute("sketch.line", &json!({"points":[[0,0],[40,0],[40,30],[0,30]],"closed":true})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"distance":"2 mm"})).unwrap();
        s.execute("solid.fillet", &json!({"edges":[[0,0,1]],"radius":"5 mm","name":"Fillet1"})).unwrap();
        s.execute("sketch.fillet", &json!({"sketch":1,"points":["l4.end"],"radius":"5 mm"})).unwrap();
        let failed = |s: &Session| s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.clone()).collect::<Vec<_>>();
        for (file, bodies) in [("with-body.sc", 1), ("no-body.sc", 0)] {
            if bodies == 0 {
                s.execute("solid.remove", &json!({"bodies":["Body1"]})).unwrap();
            }
            assert_eq!((s.model.state().bodies.len(), failed(&s)), (bodies, vec!["Fillet1".to_string()]), "{file}");
            let saved = s.execute("file.save", &json!({"path":dir.path().join(file)})).unwrap();
            assert!(saved.get("cache_not_saved").is_none(), "{file}: {saved}");
            assert!(!saved.to_string().contains("Model cache not saved"), "{file}: {saved}");
            let bytes = std::fs::read(dir.path().join(file)).unwrap();
            let stored = DesignContainerReader::new(Cursor::new(bytes.as_slice())).unwrap().has_model_cache();
            assert_eq!(stored, bodies == 1, "{file}: the model is stored when there is a body");
        }
    }

    /// When every non-skipped feature has an error there are no bodies to cache: saving leaves the
    /// cache out without a warning (#18815, #36718). One whose evaluation was cut short after the
    /// error still warns, and gives that as the reason, not the error.
    #[test]
    fn saving_when_all_features_fail_has_no_cache_to_miss() {
        let path = std::env::temp_dir().join(format!("solidcraft-cache-all-error-{}.sc", std::process::id()));
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":20,"width":20,"height":20,"name":"Block"})).unwrap();
        s.execute("solid.fillet", &json!({"edges":[[10,0,20]],"radius":1,"name":"Round"})).unwrap();
        s.execute("timeline.suppress", &json!({"feature":"Block","suppressed":true})).unwrap();
        assert!(s.model.state().bodies.is_empty() && s.model.results.iter().any(|r| r.error.is_some()));
        let saved = s.execute("file.save", &json!({"path":path})).unwrap();
        assert!(saved.get("cache_not_saved").is_none(), "{saved}");
        assert!(!saved.to_string().contains("Model cache not saved"), "{saved}");
        let bytes = std::fs::read(&path).unwrap();
        let reader = DesignContainerReader::new(Cursor::new(bytes.as_slice())).unwrap();
        assert!(!reader.has_model_cache());

        // Later is skipped without being suppressed, as a rebuild cancelled after Round leaves it.
        s.execute("solid.box", &json!({"length":20,"width":20,"height":20,"name":"Later"})).unwrap();
        s.execute("timeline.suppress", &json!({"feature":"Later","suppressed":true})).unwrap();
        assert!(missing_save_cache(&s, true, None, Some(&reader)).is_none());
        s.doc_mut().features[2].suppressed = false;
        let notice = missing_save_cache(&s, true, None, Some(&reader)).unwrap();
        assert!(notice.contains("there are no evaluated bodies to cache") && !notice.contains("Round"), "{notice}");

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}.bak", path.display()));
    }

    /// A valid model with no cache in a container gets the budget/encoding warning; a real
    /// cached container does not. No model decode is needed for this diagnosis.
    #[test]
    fn saved_model_cache_presence_is_detected_without_recomputing_bodies() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":20,"height":5})).unwrap();
        let omitted = s.design_container(solidcraft_io::DesignCompression::Fast, false, false).unwrap();
        let omitted = DesignContainerReader::new(Cursor::new(omitted.as_slice())).unwrap();
        let notice = missing_save_cache(&s, true, None, Some(&omitted)).unwrap();
        assert!(notice.contains("design file budget"), "{notice}");
        // Left out while an import's parts were being checked (#20133): that is the reason given.
        let checking = missing_save_cache(
            &s,
            true,
            Some("an imported file's parts were still being checked (a save once the check ends keeps it)"),
            Some(&omitted),
        )
        .unwrap();
        assert!(checking.contains("still being checked") && !checking.contains("budget"), "{checking}");
        assert!(missing_save_cache(&s, false, None, Some(&omitted)).is_none());
        assert!(missing_save_cache(&s, true, None, None).is_none());
        let included = s.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
        let included = DesignContainerReader::new(Cursor::new(included.as_slice())).unwrap();
        assert!(missing_save_cache(&s, true, None, Some(&included)).is_none());
        // Left out because the model is not up to date with the design: reports that instead of budget.
        s.doc_mut().features[0].suppressed = true;
        let not_current = missing_save_cache(&s, true, None, Some(&omitted)).unwrap();
        assert!(not_current.contains("not up to date") && !not_current.contains("budget"), "{not_current}");
    }

    #[test]
    fn save_limit_warning_covers_disk_and_expanded_limits() {
        let limit = solidcraft_io::limits::max_design_bytes();
        assert!(save_limit_warning(limit, false).is_none());
        let expanded = save_limit_warning(1024, true).unwrap();
        assert!(
            expanded.contains("Reopening") && expanded.contains("unpacked") && expanded.contains(solidcraft_io::limits::how_to_raise()),
            "{expanded}"
        );
        let on_disk = save_limit_warning(limit + 1, false).unwrap();
        assert!(on_disk.contains("File size limits") && on_disk.contains(solidcraft_io::limits::how_to_raise()), "{on_disk}");
    }

    #[test]
    fn sketch_only_save_does_not_report_a_missing_model_cache() {
        let path = std::env::temp_dir().join(format!("solidcraft-sketch-only-cache-{}.sc", std::process::id()));
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        assert_eq!(s.doc.features.len(), 1);
        assert_eq!(s.model.state().sketches.len(), 1);
        assert_eq!(s.model.state().bodies.len(), 0);
        assert!(s.model.results.iter().all(|r| r.error.is_none()));

        let saved = s.execute("file.save_as", &json!({"path":path})).unwrap();
        assert!(saved.get("cache_not_saved").is_none(), "{saved}");
        assert!(saved.get("warnings").is_none(), "{saved}");
        let bytes = std::fs::read(&path).unwrap();
        assert!(!DesignContainerReader::new(Cursor::new(bytes.as_slice())).unwrap().has_model_cache());
        assert_eq!(solidcraft_io::read_design(&bytes).unwrap().to_json(), s.doc.to_json());

        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path":path})).unwrap();
        assert_eq!(reopened.doc.features.len(), 1);
        assert_eq!(reopened.model.state().sketches.len(), 1);
        assert_eq!(reopened.model.state().bodies.len(), 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn save_with_an_open_sketch_reports_a_left_out_cache_without_a_warning() {
        let path = std::env::temp_dir().join(format!("solidcraft-open-sketch-cache-{}.sc", std::process::id()));
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].clone();
        s.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[20,10]})).unwrap();
        let saved = s.execute("file.save_as", &json!({"path":path})).unwrap();
        assert!(saved.get("cache_not_saved").is_none() && saved.get("warnings").is_none(), "{saved}");

        // Editing the sketch again rolls the timeline back before the extrude, so no body shows,
        // but the design has one and its cache is left out.
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"profiles":[{"point":[5,5]}],"distance":5})).unwrap();
        s.execute("sketch.edit", &json!({"sketch":sketch})).unwrap();
        assert!(s.model.state().bodies.is_empty());
        let saved = s.execute("file.save", &json!({"path":path})).unwrap();
        let notice = saved["cache_not_saved"].as_str().unwrap_or_default();
        assert!(notice.contains("a sketch is being edited"), "{saved}");
        assert!(saved.get("warnings").is_none(), "an open sketch is no problem to warn about (#37243): {saved}");

        // So does a body that shows beside the open sketch. The file keeps both.
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
        assert_eq!(s.model.state().bodies.len(), 1);
        let saved = s.execute("file.save", &json!({"path":path})).unwrap();
        assert!(saved["cache_not_saved"].as_str().is_some_and(|notice| notice.contains("a sketch is being edited")), "{saved}");
        assert!(saved.get("warnings").is_none(), "{saved}");
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path":path})).unwrap();
        assert_eq!(reopened.doc.features.len(), s.doc.features.len());

        // Once the sketch is finished, the save keeps the cache.
        s.execute("sketch.finish", &json!({})).unwrap();
        let saved = s.execute("file.save", &json!({"path":path})).unwrap();
        assert!(saved.get("cache_not_saved").is_none() && saved.get("warnings").is_none(), "{saved}");
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}.bak", path.display()));
    }

    #[test]
    fn ink_only_design_does_not_need_a_model_cache() -> Result<()> {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"}))?;
        s.execute("sketch.brush_3d", &json!({"points": [[0,0,0],[10,0,0]], "diameter": 1}))?;
        s.execute("sketch.finish", &json!({}))?;
        let bytes = s.design_container(solidcraft_io::DesignCompression::Fast, false, false)?;
        let reader = DesignContainerReader::new(Cursor::new(bytes.as_slice()))?;
        assert!(!reader.has_model_cache());
        assert!(missing_save_cache(&s, true, None, Some(&reader)).is_none());
        Ok(())
    }

    /// When the model cache could not be saved due to an exact body round-trip failure or size refusal,
    /// missing_save_cache surfaces the specific refusal reason instead of falsely claiming file size budget (#21610).
    #[test]
    fn missing_save_cache_reports_specific_refusal_when_available() -> Result<()> {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":20,"height":5}))?;
        let omitted = s.design_container(solidcraft_io::DesignCompression::Fast, false, false)?;
        let omitted_reader = DesignContainerReader::new(Cursor::new(omitted.as_slice()))?;

        // Without an explicit refusal, it falls back to the default design file budget message.
        assert!(solidcraft_io::take_last_cache_refusal().is_none());
        let default_notice =
            missing_save_cache(&s, true, None, Some(&omitted_reader)).ok_or_else(|| EngineError::Other("expected default notice".into()))?;
        assert!(default_notice.contains("the cache could not fit or be encoded within the design file budget"), "{default_notice}");

        // Now test that when an unencodable body refusal is recorded, missing_save_cache reports it:
        let broken = solidcraft_kernel::box_solid(solidcraft_values::Vec3::ZERO, solidcraft_values::Vec3::new(10., 10., 10.))?.with_paint(Some(
            solidcraft_kernel::Paint {
                opacity: 1.0,
                faces: vec![solidcraft_kernel::FacePaint { face: usize::MAX, color: [1.0, 0.0, 0.0], opacity: 1.0, name: None }],
                name: None,
                layer: None,
            },
        ));
        let model = solidcraft_doc::SavedModel {
            records: json!({
                "features": [{"id": 1, "fingerprint": "0000000000000000", "ms": 0.0, "skipped": false, "state": 0}],
                "states": [json!({"bodies": [[0, 1]], "sketches": [], "body_counter": 1, "sheets": [], "construct": [], "threads": [], "sketch_key_set": 0, "blend_edges": {}, "fitted": {}, "tapered": {}, "named_faces": []})],
                "model_bodies": [json!({"name": "GraphicsCore", "feature": 1, "component": 0, "key": "0000000000000001", "names": 0, "body": 0})],
                "names": [{"faces": [], "info": []}], "sketches": [], "sheets": [], "threads": [], "rounds": [], "sketch_key_sets": [{"set": [], "drop": []}], "named_faces": [],
            }),
            bodies: vec![broken],
        };
        let mut doc = (*s.doc).clone();
        doc.features[0].id = 1;
        doc.features[0].name = "PCIe Board Import".into();
        let bytes = solidcraft_io::write_design_container_with_cache(&doc, solidcraft_io::DesignCompression::Fast, None, Some(&model))?;
        let reader = solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(bytes.as_slice()))?;
        assert!(!reader.has_model_cache());

        // Even if a background check was still running at the start of write_bytes and finished
        // before encoding, an actual encoder refusal takes precedence over the stale skip reason.
        let notice = missing_save_cache(&s, true, Some("a feature's geometry check was still running (a save once it ends keeps it)"), Some(&reader))
            .ok_or_else(|| EngineError::Other("expected notice".into()))?;
        assert!(notice.contains("body 'GraphicsCore' in feature 'PCIe Board Import' could not be stored exactly"), "{notice}");
        assert!(!notice.contains("design file budget"), "must not mention budget: {notice}");
        assert!(!notice.contains("still running"), "must not report stale check reason: {notice}");
        Ok(())
    }

    /// One body that fails the cache's round-trip leaves out only the states that hold it: the save
    /// says which body, in which feature and why (not the design file budget), and the rest of the
    /// cache is there on reopening (#21610).
    #[test]
    fn a_body_failing_the_round_trip_is_named_in_a_partial_cache_note() -> Result<()> {
        let mut s = Session::default();
        for _ in 0..3 {
            s.execute("solid.box", &json!({"length":10,"width":20,"height":5}))?;
        }
        let healthy = solidcraft_kernel::box_solid(solidcraft_values::Vec3::ZERO, solidcraft_values::Vec3::new(10., 10., 10.))?;
        let broken = healthy.clone().with_paint(Some(solidcraft_kernel::Paint {
            opacity: 1.0,
            faces: vec![solidcraft_kernel::FacePaint { face: usize::MAX, color: [1.0, 0.0, 0.0], opacity: 1.0, name: None }],
            name: None,
            layer: None,
        }));
        // Feature 1 makes a healthy body, feature 2 one that cannot be stored, feature 3 merges it away.
        let state = |n: usize| json!({"bodies": [[0, n]], "sketches": [], "body_counter": 1, "sheets": [], "construct": [], "threads": [], "sketch_key_set": 0, "blend_edges": {}, "fitted": {}, "tapered": {}, "named_faces": []});
        let feature = |id: u64, state: usize| json!({"id": id, "fingerprint": "0000000000000000", "ms": 0.0, "skipped": false, "state": state});
        let model = solidcraft_doc::SavedModel {
            records: json!({
                "features": [feature(1, 0), feature(2, 1), feature(3, 2)],
                "states": [state(1), state(2), state(1)],
                "model_bodies": [
                    json!({"name": "Base", "feature": 1, "component": 0, "key": "0000000000000001", "names": 0, "body": 0}),
                    json!({"name": "CoolingFin", "feature": 2, "component": 0, "key": "0000000000000002", "names": 0, "body": 1}),
                ],
                "names": [{"faces": [], "info": []}], "sketches": [], "sheets": [], "threads": [], "rounds": [], "sketch_key_sets": [{"set": [], "drop": []}], "named_faces": [],
            }),
            bodies: vec![healthy, broken],
        };
        let mut doc = (*s.doc).clone();
        for ((f, id), name) in doc.features.iter_mut().zip(1..).zip(["Base", "Fin Import", "Merge"]) {
            f.id = id;
            f.name = name.into();
        }
        let bytes = solidcraft_io::write_design_container_with_cache(&doc, solidcraft_io::DesignCompression::Fast, None, Some(&model))?;
        let reader = solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(bytes.as_slice()))?;
        assert!(reader.has_model_cache(), "the healthy states keep the cache");
        assert!(missing_save_cache(&s, true, None, Some(&reader)).is_none());
        let note = partial_save_cache_note(&s, true, Some(&reader)).ok_or_else(|| EngineError::Other("expected a partial cache note".into()))?;
        assert!(note.starts_with("Model cache saved partially: "), "{note}");
        assert!(note.contains("body 'CoolingFin' in feature 'Fin Import' could not be stored exactly"), "{note}");
        assert!(!note.contains("design file budget"), "{note}");
        // Taken once: a later save does not repeat it.
        assert!(partial_save_cache_note(&s, true, Some(&reader)).is_none());
        Ok(())
    }

    #[test]
    fn ordinary_save_refusals_name_the_requested_command_while_a_form_is_active() {
        let mut session = Session::default();
        session.execute("form.prototype.create", &json!({"size":8,"levels":0})).unwrap();
        let path = std::env::temp_dir().join(format!("solidcraft-active-form-save-{}.solidcraft", std::process::id()));
        let form = session.forms_prototype.as_ref().unwrap().definition();
        for command in ["file.save", "file.save_as"] {
            let error = session.execute(command, &json!({"path":path})).unwrap_err();
            assert!(matches!(error, EngineError::BadParams { cmd, msg } if cmd == command && msg.contains("active Form")));
        }
        let chain = solidcraft_io::ProvenanceChain::default();
        let provenance = solidcraft_io::ProvenanceSave { source: None, chain: &chain, author: None, tool: None, note: None, created: None };
        let error = session.design_container_signed(None, solidcraft_io::DesignCompression::Fast, false, false, &provenance).unwrap_err();
        assert!(matches!(error, solidcraft_io::IoError::Invalid(msg) if msg.contains("active Form")));
        assert!(!path.exists());
        assert_eq!(session.forms_prototype.as_ref().unwrap().definition(), form);
    }

    /// A save keeps the model cache and thumbnail unless `cache: false`, and never writes
    /// display meshes unasked.
    ///
    /// Test change: a save here stamps the design with scx's route (owner ruling 2026-12-09:
    /// unstamped means built on solidcore, main's rule; this branch builds on scx, so saves stamp
    /// scx), so the design read back is the session's design plus that stamp ([`stamped`]),
    /// where main's, on the all-solidcore route, had none.
    #[test]
    fn save_and_save_as_keep_the_model_unless_opted_out() {
        // Thumbnails are drawn by the renderer the host installs.
        crate::capture::install_test_renderer();
        let mut session = Session::new(Document::new("Cache opt-in"));
        session.execute("solid.box", &json!({"length":10,"width":20,"height":30})).unwrap();
        let world = session.world_state().unwrap();
        for body in &world.bodies {
            body.mesh();
        }
        let path = std::env::temp_dir().join(format!("solidcraft-cache-opt-in-{}.solidcraft", std::process::id()));
        for command in ["file.save", "file.save_as"] {
            for cache in [None, Some(true), Some(false), None] {
                let mut params = json!({"path":path});
                if let Some(cache) = cache {
                    params["cache"] = json!(cache);
                }
                session.execute(command, &params).unwrap();
                let bytes = std::fs::read(&path).unwrap();
                assert_eq!(solidcraft_io::read_design_geometry(&bytes).is_some(), cache != Some(false), "{command}: {cache:?}");
                assert_eq!(solidcraft_io::read_design_thumbnail(&bytes).is_some(), cache != Some(false), "{command}: {cache:?}");
                assert!(
                    !bytes.windows(b"cache/preview.bin".len()).any(|entry| entry == b"cache/preview.bin"),
                    "display meshes require preview: true"
                );
                assert_eq!(solidcraft_io::read_design(&bytes).unwrap(), stamped(&session.doc, &session.model));
            }
        }
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(format!("{}.bak", path.display())).unwrap();
    }

    /// The model a save keeps writes each distinct sheet-metal body once, and every state names
    /// the records of exactly the sheets it holds (found by the sheet's text, not by building its
    /// record again for every state, which took most of a large sheet-metal design's save).
    #[test]
    fn a_saved_model_writes_each_sheet_once_for_the_states_that_hold_it() {
        let mut s = Session::new(Document::new("Sheets"));
        let sheet_rule = json!({"name": "AL2", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true});
        s.execute("sheet.manage_rules", &sheet_rule).unwrap();
        for (i, x) in [0.0, 200.0, 400.0].into_iter().enumerate() {
            s.execute("sketch.create", &json!({"plane": "XY", "name": format!("Base{i}")})).unwrap();
            s.execute("sketch.rectangle.two_point", &json!({"p0": [x, 0], "p1": [x + 150.0, 100]})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("sheet.flange", &json!({"sketch": format!("Base{i}")})).unwrap();
            s.execute("sheet.flange", &json!({"edges": [[x + 75.0, 0, 2]], "height": 20})).unwrap();
        }
        let saved = saved_geometry(&s, &s.doc).unwrap();
        let records = &saved.records;
        // Every sheet is made from surfaces: the records keep no list of the flat model's sheets.
        assert!(records.get("sheets").is_none(), "no list of the flat model's sheets");
        let sheets = records["surface_sheets"].as_array().unwrap();
        let texts: std::collections::HashSet<String> = sheets.iter().map(Value::to_string).collect();
        assert_eq!(texts.len(), sheets.len(), "each sheet once");
        let mut held = std::collections::HashSet::new();
        for (r, feature) in s.model.results.iter().zip(records["features"].as_array().unwrap()) {
            let state = &records["states"][feature["state"].as_u64().unwrap() as usize];
            let named = state["surface_sheets"].as_array().unwrap();
            assert_eq!(named.len(), r.state.surface_sheets.len());
            for (i, sheet) in named.iter().zip(&r.state.surface_sheets) {
                let written = &sheets[i.as_u64().unwrap() as usize];
                assert_eq!(*written, serde_json::to_value(sheet).unwrap(), "{}: the record of its own sheet", r.name);
                held.insert(written.to_string());
            }
        }
        assert_eq!(held, texts, "every record written is one a state holds");
        assert!(sheets.len() >= 6, "each part's base, then with its flange: {}", sheets.len());
    }

    /// A design whose saved model would give a body back with other topology opens with the
    /// bodies it was saved with. A pattern copy cut by an automatic extrude came back from the
    /// native codec with two loose vertices more (10 faces, 18 edges, 12 vertices instead of 10);
    /// such a body is not kept, the design is saved without its model and evaluated on opening.
    #[test]
    fn a_design_opens_with_the_bodies_it_was_saved_with_when_one_does_not_decode_to_itself() {
        let mut session = Session::new(Document::new("Roundtrip"));
        for (cmd, p) in [
            ("solid.cylinder", json!({"axis": "Z", "base": [-2, -17, -2], "body_name": "B2", "height": 11, "radius": 6})),
            ("sketch.create", json!({"plane": "YZ"})),
            (
                "sketch.line",
                json!({"closed": true, "ids": ["w3a", "w3b", "w3c", "w3d"], "infer": true, "points": [[-3, -22], [1, -22], [1, -17], [-3, -17]]}),
            ),
            ("sketch.dimension", json!({"entities": ["w3a"], "type": "length", "value": 9})),
            ("solid.extrude", json!({"distance": -1, "operation": "cut"})),
            ("solid.box", json!({"corner": [27, -22, 0], "height": 12, "length": "d3", "operation": "new", "width": 3})),
            ("sketch.create", json!({"plane": "YZ"})),
            (
                "sketch.line",
                json!({"closed": true, "ids": ["w6a", "w6b", "w6c", "w6d"], "infer": true, "points": [[-16, -23], [2, -23], [2, -15], [-16, -15]]}),
            ),
            ("sketch.dimension", json!({"entities": ["w6a"], "type": "length", "value": 11})),
            ("solid.extrude", json!({"distance": 18, "operation": "new"})),
            ("solid.extrude", json!({"distance": -5, "operation": "new"})),
            ("sketch.create", json!({"plane": "YZ"})),
            ("sketch.circle.center", json!({"center": [15, -8], "radius": 9})),
            ("solid.extrude", json!({"distance": "d8", "operation": "new"})),
            ("solid.pattern.circular", json!({"axis": "Y", "bodies": ["Body4"], "count": 3})),
            ("solid.extrude", json!({"distance": -16, "operation": "auto"})),
        ] {
            session.execute(cmd, &p).unwrap();
        }
        let counts = |s: &Session| {
            s.model
                .state()
                .bodies
                .iter()
                .map(|b| (b.name.clone(), b.body.face_count(), b.body.edge_count(), b.body.vertex_count()))
                .collect::<Vec<_>>()
        };
        let bytes = session.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
        let path = std::env::temp_dir().join(format!("solidcraft-roundtrip-{}.solidcraft", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path": path})).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(counts(&reopened), counts(&session));
    }

    #[test]
    fn saved_model_needs_no_meshes_and_is_adopted_only_for_its_document() {
        let mut session = Session::new(Document::new("Saved model"));
        session.execute("solid.box", &json!({"length":10,"width":20,"height":30})).unwrap();
        let world = session.world_state().unwrap();
        assert!(world.bodies.iter().all(|b| b.cached_mesh().is_none()));
        assert!(saved_geometry(&session, &session.doc).is_some());
        assert!(world.bodies.iter().all(|b| b.cached_mesh().is_none()), "saving the model must not triangulate");
        // The save as a whole also draws the design's picture, which does mesh.
        let bytes = session.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
        assert!(solidcraft_io::read_design_geometry(&bytes).is_some());
        assert!(
            solidcraft_io::read_design_geometry(&session.design_container(solidcraft_io::DesignCompression::Fast, false, false).unwrap()).is_none()
        );
        let path = std::env::temp_dir().join(format!("solidcraft-saved-model-{}.solidcraft", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path":path})).unwrap();
        assert_eq!(reopened.doc, session.doc);
        assert!(reopened.model.results.iter().all(|r| r.time_ms().is_none()), "taken from the file, not evaluated");
        let measured = reopened.execute("inspect.measure", &json!({})).unwrap();
        assert!((measured["bodies"][0]["volume_mm3"].as_f64().unwrap() - 6000.).abs() < 1e-6);
        // The model of another document (a value edited in the file) is not taken: the design is
        // evaluated.
        let mut changed = (*session.doc).clone();
        if let Some(solidcraft_doc::FeatureKind::Box { length, .. }) = changed.features.last_mut().map(|f| &mut f.kind) {
            *length = "20".into();
        }
        let saved = saved_geometry(&session, &session.doc).unwrap();
        let other = solidcraft_io::write_design_container_with_cache(&changed, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
        std::fs::write(&path, other).unwrap();
        reopened.execute("doc.open", &json!({"path":path})).unwrap();
        let measured = reopened.execute("inspect.measure", &json!({})).unwrap();
        assert!((measured["bodies"][0]["volume_mm3"].as_f64().unwrap() - 12000.).abs() < 1e-6);
        std::fs::remove_file(path).unwrap();
    }

    /// A design file whose model cache holds every state keeps no evaluation times, so that its
    /// bytes do not follow how fast the features ran (#33202). A feature taken from it has no
    /// time, in the model and in the replies, where a zero would claim a measurement nobody made,
    /// until it is evaluated again. A suppressed feature took none, as in the session that saved it.
    #[test]
    fn a_reopened_design_has_no_feature_times_until_its_features_are_evaluated_again() {
        let mut s = Session::new(Document::new("Times"));
        s.execute("solid.box", &json!({"length": 20, "width": 40, "height": 10, "name": "Block"})).unwrap();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [40, 0, 0], "operation": "new", "name": "Extra"})).unwrap();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "operation": "new", "name": "Off"})).unwrap();
        s.execute("timeline.suppress", &json!({"feature": "Off", "suppressed": true})).unwrap();
        let times = |s: &mut Session| {
            let reply = s.execute("document.inspect", &json!({})).unwrap();
            reply["timeline"].as_array().unwrap().iter().map(|row| row["ms"].as_f64()).collect::<Vec<_>>()
        };
        let live = times(&mut s);
        assert!(matches!(live[..], [Some(block), Some(extra), Some(0.0)] if block > 0.0 && extra > 0.0), "evaluated here: {live:?}");
        let bytes = s.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
        let kept = solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(&bytes)).unwrap().geometry().unwrap();
        let mut reopened = Session::opened(solidcraft_io::read_design(&bytes).unwrap(), Some(&kept));
        assert_eq!(reopened.model.recomputed, 0, "taken from the file, not evaluated");
        assert_eq!(times(&mut reopened), [None, None, Some(0.0)], "no time is known for a feature taken from the file");
        assert!(reopened.model.results.iter().all(|r| r.ms == 0.0), "the file keeps no times");
        let again = reopened.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
        assert!(again == bytes, "saved again as opened: the same bytes");
        reopened.execute("timeline.edit", &json!({"feature": "Extra", "set": {"height": "6"}})).unwrap();
        let edited = times(&mut reopened);
        assert!(matches!(edited[..], [None, Some(extra), Some(0.0)] if extra > 0.0), "Extra is evaluated again and timed: {edited:?}");
    }

    #[test]
    fn mesh_import_explicit_crease_normals_are_undoable_and_survive_cached_reopen() {
        let dir = std::env::temp_dir().join(format!("solidcraft-mesh-normals-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fold.obj");
        std::fs::write(&path, "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 -0.8660254037844386 0.5\nf 1 2 3\nf 2 1 4\n").unwrap();
        let mut session = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
        let before = session.doc.to_json();
        for bad_angle in [json!(-1), json!(181), json!("smooth")] {
            let result = session.execute("file.insert_mesh", &json!({"path":path, "crease_angle_degrees":bad_angle}));
            assert!(result.unwrap_err().to_string().contains("crease_angle_degrees"));
            assert_eq!(session.doc.to_json(), before);
        }
        session.execute("file.insert_mesh", &json!({"path":path, "crease_angle_degrees":40})).unwrap();
        let normals = |s: &Session| s.model.state().bodies[0].mesh().normals.clone();
        let expected = normals(&session);
        assert!(expected[0].y > 0.2 && expected[0].z > 0.9);
        session.execute("edit.undo", &json!({})).unwrap();
        assert!(session.model.state().bodies.is_empty());
        session.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(normals(&session), expected);
        let bytes = session.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
        let cached = solidcraft_io::read_design_geometry(&bytes).expect("shaded mesh retains native cache");
        assert!(!cached.bodies[0].body.triangle_corner_normals().unwrap().is_empty());
        let saved_path = dir.join("shaded.sc");
        std::fs::write(&saved_path, &bytes).unwrap();
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path":saved_path})).unwrap();
        assert_eq!(normals(&reopened), expected);
        let doc = solidcraft_io::read_design(&bytes).unwrap();
        let cold = Session::new(doc);
        assert_eq!(normals(&cold), expected);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mesh_import_zero_crease_restores_legacy_flat_shading_and_survives_reopen() {
        let dir = std::env::temp_dir().join(format!("solidcraft-obj-flat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let vertices = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 -0.8660254037844386 0.5\n";
        let faces = "f 1 2 3\nf 2 1 4\n";
        let reference_path = dir.join("reference.obj");
        std::fs::write(&reference_path, format!("{vertices}{faces}")).unwrap();
        let mut reference = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
        reference.execute("file.insert_mesh", &json!({"path":reference_path})).unwrap();
        let display = |s: &Session| {
            let mesh = s.model.state().bodies[0].mesh();
            (mesh.positions.clone(), mesh.triangles.clone(), mesh.normals.clone())
        };
        let expected = display(&reference);
        for (name, source) in
            [("groups", format!("{vertices}s 1\n{faces}")), ("authored", format!("{vertices}vn 0 1 1\nf 1//1 2//1 3//1\nf 2//1 1//1 4//1\n"))]
        {
            let path = dir.join(format!("{name}.obj"));
            std::fs::write(&path, source).unwrap();
            let mut annotated = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
            annotated.execute("file.insert_mesh", &json!({"path":path})).unwrap();
            assert_ne!(display(&annotated).2, expected.2, "{name} must exercise imported shading");
            let mut session = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
            session.execute("file.insert_mesh", &json!({"path":path, "crease_angle_degrees":0})).unwrap();
            assert_eq!(display(&session), expected, "{name} uses the exact former flat display path");
            let meshes = session
                .doc
                .features
                .iter()
                .find_map(|f| match &f.kind {
                    solidcraft_doc::FeatureKind::MeshImport { meshes, .. } => Some(meshes),
                    _ => None,
                })
                .unwrap();
            assert!(meshes.iter().all(|mesh| mesh.corner_normals.is_empty()));
            session.execute("edit.undo", &json!({})).unwrap();
            assert!(session.model.state().bodies.is_empty());
            session.execute("edit.redo", &json!({})).unwrap();
            assert_eq!(display(&session), expected);
            let bytes = session.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
            let cached = solidcraft_io::read_design_geometry(&bytes).unwrap();
            assert!(cached.bodies[0].body.triangle_corner_normals().unwrap().is_empty());
            let saved_path = dir.join(format!("{name}.sc"));
            std::fs::write(&saved_path, &bytes).unwrap();
            let mut reopened = Session::default();
            reopened.execute("doc.open", &json!({"path":saved_path})).unwrap();
            assert_eq!(display(&reopened), expected);
            let cold = Session::new(solidcraft_io::read_design(&bytes).unwrap());
            assert_eq!(display(&cold), expected);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A body's mesh repeats every welded vertex at each of its triangle corners, so the marks
    /// the kernel keeps (welded indices) are not indices into it: `mesh_data` translates each
    /// mark's ends to the corners holding exactly those coordinates. A triangle face ahead of
    /// the quad pushes the quad's fan past the first triangle, so the diagonal's ends sit at
    /// split corners 0 and 5 while the welded mark names 0 and 4: passing the mark's indices
    /// through would pair A (0, 0, 0) with D (2, 0, 0) instead of E (2, 1, 0) (#26924).
    #[test]
    fn mesh_data_pairs_each_fan_diagonal_with_the_vertices_it_names() {
        let dir = std::env::temp_dir().join(format!("solidcraft-obj-fan-diagonals-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let obj = dir.join("fan.obj");
        std::fs::write(&obj, "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 2 0 0\nv 2 1 0\nv 3 0 0\nf 1 2 3\nf 1 4 5 6\n").unwrap();
        let mut session = Session::default();
        session.execute("file.insert_mesh", &json!({"path":obj})).unwrap();
        let state = session.model.state();
        let body = &state.bodies[0];
        let mesh = body.mesh();
        let data = mesh_data(&session.doc, body, &mesh);
        assert_eq!(data.fan_diagonals.len(), 2, "the quad's one fan diagonal, as a pair");
        let (i, j) = (data.fan_diagonals[0] as usize, data.fan_diagonals[1] as usize);
        assert!(i < j, "a pair names its ends in index order");
        let at = |k: usize| (mesh.positions[k].x, mesh.positions[k].y, mesh.positions[k].z);
        let ends = [at(i), at(j)];
        assert!(ends.contains(&(0.0, 0.0, 0.0)), "one end is the quad's first corner A, got {ends:?}");
        assert!(ends.contains(&(2.0, 1.0, 0.0)), "the other end is its third corner E, got {ends:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A model saved with the tolerance heal preference one way is not reused with it the other
    /// way, in both directions: its imports were healed or read as they are, and its Repair healed
    /// first or not. The model is evaluated again instead. The import cache key differs only when
    /// the preference is off, so keys written with it on (the default) stay valid.
    #[test]
    fn a_model_saved_with_the_heal_preference_one_way_is_not_reused_the_other_way() {
        let saved_with = |on: bool| {
            let _pref = solidcraft_kernel::heal_preference_for_tests(on);
            let mut s = Session::new(Document::new("Heal preference"));
            s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
            assert_eq!(s.model.heals(), on, "the model keeps the setting it was evaluated with");
            let (saved, _) = s.model.saved_now(&s.doc).unwrap();
            (s.doc.clone(), saved)
        };
        let adopted = |doc: &std::sync::Arc<Document>, saved: &solidcraft_doc::SavedModel, on: bool| {
            let _pref = solidcraft_kernel::heal_preference_for_tests(on);
            Session::saved_model(doc, Some(saved)).map(|m| m.heals())
        };
        let (off_doc, off) = saved_with(false);
        let (on_doc, on) = saved_with(true);
        assert_eq!(adopted(&off_doc, &off, false), Some(false), "saved off, opened off: reused, still off");
        assert_eq!(adopted(&off_doc, &off, true), None, "saved off, opened on: evaluated again, so the parts heal");
        assert_eq!(adopted(&on_doc, &on, true), Some(true), "saved on, opened on: reused");
        assert_eq!(adopted(&on_doc, &on, false), None, "saved on, opened off: evaluated again, Repair without the heal");

        let options = step_options(&json!({}), "file.open").unwrap();
        let key = |on: bool| {
            let _pref = solidcraft_kernel::heal_preference_for_tests(on);
            import_key_options(&options)
        };
        assert!(key(true).get("tolerance_heal").is_none(), "on: the key as before the preference");
        assert_eq!(key(false)["tolerance_heal"], json!(false));
        assert_ne!(key(false), key(true));
    }

    /// #9170: a design holding a mesh body (an inserted STL) keeps its saved model and opens from
    /// it. One mesh body left the cache out for the whole model, so every feature, the boxes
    /// too, was evaluated again on opening.
    #[test]
    fn a_design_with_a_mesh_body_keeps_its_saved_model() {
        let dir = std::env::temp_dir().join(format!("solidcraft-mesh-cache-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stl = dir.join("tetra.stl");
        let facets = [
            [[0, 0, 0], [0, 10, 0], [10, 0, 0]],
            [[0, 0, 0], [10, 0, 0], [0, 0, 10]],
            [[0, 0, 0], [0, 0, 10], [0, 10, 0]],
            [[10, 0, 0], [0, 10, 0], [0, 0, 10]],
        ];
        let mut text = String::from("solid tetra\n");
        for f in facets {
            text += "facet normal 0 0 0\nouter loop\n";
            for [x, y, z] in f {
                text += &format!("vertex {x} {y} {z}\n");
            }
            text += "endloop\nendfacet\n";
        }
        std::fs::write(&stl, text + "endsolid tetra\n").unwrap();
        let mut session = Session::new(Document::new("Boxes and a mesh"));
        for x in [0, 40, 80] {
            session.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20, "corner": [x, 0, 0], "operation": "new_body"})).unwrap();
        }
        session.execute("file.insert_mesh", &json!({"path": stl})).unwrap();
        let triangles = |s: &Session| s.model.state().bodies.iter().filter_map(|b| b.body.triangle_mesh().map(|(_, t)| t.len())).collect::<Vec<_>>();
        assert_eq!(triangles(&session), [4], "one mesh body");
        let bytes = session.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
        assert!(solidcraft_io::read_design_geometry(&bytes).is_some(), "the model is saved with the mesh body");
        let path = dir.join("boxes-mesh.solidcraft");
        std::fs::write(&path, &bytes).unwrap();
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path": path})).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(reopened.model.results.len(), session.model.results.len());
        assert!(reopened.model.results.iter().all(|r| r.time_ms().is_none()), "taken from the file, not evaluated");
        assert_eq!(triangles(&reopened), [4]);
        let volume = |s: &mut Session| s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
        let (saved, opened) = (volume(&mut session), volume(&mut reopened));
        assert!((opened - saved).abs() < 1e-9 && (saved - (3. * 8000. + 1000. / 6.)).abs() < 1e-6, "{opened} vs {saved}");
    }

    /// A sheet-metal design keeps each sheet body once in its saved model, not again with every
    /// later feature's state: a design of many features after its sheet metal wrote the sheets
    /// over and over, and past the cache's size limit kept only some of its states.
    #[test]
    fn a_saved_model_keeps_each_sheet_body_once() {
        let design = |boxes: usize| {
            let mut s = Session::new(Document::new("Sheet"));
            let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap();
            run(
                &mut s,
                "sheet.manage_rules",
                json!({"name":"AL2","thickness":"2 mm","k_factor":0.5,"bend_radius":"1 mm","gap":"0.5 mm","active":true}),
            );
            run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[200,150]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sheet.flange", json!({"sketch":"Base"}));
            run(&mut s, "sheet.flange", json!({"edges":[[100,0,2],[200,75,2],[100,150,2],[0,75,2]],"height":"20 mm","angle":"90 deg"}));
            // A panel's holes: each one is a cut-out the sheet keeps.
            for i in 0..16 {
                run(&mut s, "solid.hole", json!({"position":[25 + 10 * i,40,2],"diameter":5}));
            }
            for i in 0..boxes {
                run(&mut s, "solid.box", json!({"length":5,"width":5,"height":5,"corner":[300 + 10 * i,0,0],"operation":"new"}));
            }
            s
        };
        let size = |s: &Session| serde_json::to_vec(&saved_geometry(s, &s.doc).unwrap().records).unwrap().len();
        let (few, many) = (design(2), design(12));
        let sheet = serde_json::to_vec(&many.model.state().surface_sheets).unwrap().len();
        let per_feature = (size(&many) - size(&few)) / 10;
        assert!(per_feature * 2 < sheet, "each later feature adds {per_feature} bytes, the sheet is {sheet}");
        // Taken from the file as saved: the sheet is the one evaluated.
        let sheets = many.model.state().surface_sheets.clone();
        let path = std::env::temp_dir().join(format!("solidcraft-sheet-cache-{}.solidcraft", std::process::id()));
        std::fs::write(&path, many.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap()).unwrap();
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path":path})).unwrap();
        assert!(reopened.model.results.iter().all(|r| r.time_ms().is_none()), "taken from the file, not evaluated");
        assert_eq!(serde_json::to_value(&reopened.model.state().surface_sheets).unwrap(), serde_json::to_value(&sheets).unwrap());
        std::fs::remove_file(path).unwrap();
    }

    /// A sheet with a perforation field keeps its saved model. The field's `from_right` is left
    /// out of the file while the grid runs from the left, as it does in every field a mirror did
    /// not make, and the reader then took the field for an incomplete one: the whole saved model
    /// was refused, and the design was evaluated again every time it opened.
    #[test]
    fn a_perforated_sheet_keeps_its_saved_model() {
        let mut s = Session::new(Document::new("Perforated"));
        let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap();
        run(&mut s, "sheet.manage_rules", json!({"name":"AL2","thickness":"2 mm","k_factor":0.5,"bend_radius":"1 mm","gap":"0.5 mm","active":true}));
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[100,60]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch":"Base"}));
        run(&mut s, "sheet.perforate", json!({"diameter":"1","pitch":"1.5","margin":"1"}));
        let sheets = s.model.state().surface_sheets.clone();
        assert_eq!(sheets.iter().map(|sheet| sheet.perforations.len()).sum::<usize>(), 1, "one perforation field");
        let path = std::env::temp_dir().join(format!("solidcraft-perforated-cache-{}.solidcraft", std::process::id()));
        std::fs::write(&path, s.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap()).unwrap();
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path":path})).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(reopened.model.results.len(), s.model.results.len());
        assert!(reopened.model.results.iter().all(|r| r.time_ms().is_none()), "taken from the file, not evaluated");
        assert_eq!(serde_json::to_value(&reopened.model.state().surface_sheets).unwrap(), serde_json::to_value(&sheets).unwrap());
    }

    /// A design's saved model keeps each set of sketch keys once, not again with every state:
    /// every state wrote the key of each sketch before it, so a design of many sketches and many
    /// features after them (5,484 features) passed the cache's size limit and kept only some of
    /// its states. A set is written as the changes from the one before it; the model opens from
    /// the file with every state (the keys read back: `eval_cost_tests`).
    #[test]
    fn a_saved_model_keeps_each_set_of_sketch_keys_once() {
        let mut s = Session::new(Document::new("Sketches"));
        let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap();
        for i in 0..6 {
            run(&mut s, "sketch.create", json!({"plane":"XY","name":format!("Pad{i}")}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0":[20 * i,0],"p1":[20 * i + 10,10]}));
            run(&mut s, "solid.extrude", json!({"distance":5,"operation":"new"}));
        }
        for i in 0..10 {
            run(&mut s, "solid.box", json!({"length":5,"width":5,"height":5,"corner":[20 * i,40,0],"operation":"new"}));
        }
        let saved = saved_geometry(&s, &s.doc).unwrap();
        let features = saved.records["features"].as_array().unwrap();
        assert_eq!(features.len(), s.doc.features.len());
        assert!(features.iter().all(|f| f.get("state").is_some()), "every state kept");
        let states = saved.records["states"].as_array().unwrap();
        let sets = saved.records["sketch_key_sets"].as_array().unwrap();
        // One set per sketch: each later one adds that sketch's key to the one before it.
        assert_eq!(sets.len(), 6, "{sets:?}");
        assert_eq!(sets[0]["set"].as_array().unwrap().len(), 1);
        for (i, set) in sets.iter().enumerate().skip(1) {
            assert_eq!(
                (set["base"].as_u64(), set["set"].as_array().unwrap().len(), set["drop"].as_array().unwrap().len()),
                (Some(i as u64 - 1), 1, 0)
            );
        }
        let last = sets.len() - 1;
        assert_eq!(
            states.iter().filter(|st| st["sketch_key_set"] == json!(last)).count(),
            2 + 10,
            "the last sketch, its extrude and every box share one set"
        );
        let path = std::env::temp_dir().join(format!("solidcraft-sketch-key-cache-{}.solidcraft", std::process::id()));
        let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
        std::fs::write(&path, bytes).unwrap();
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path": path})).unwrap();
        assert_eq!(reopened.model.last_recomputed, 0, "taken from the file, not evaluated");
        assert!(reopened.model.results.iter().all(|r| r.time_ms().is_none()));
        std::fs::remove_file(path).unwrap();
    }

    /// A design's saved model writes each tap marking once, and every state names the markings
    /// it holds by place: every state listed the markings of all the features before it, so a
    /// design of many marked cylinders grew with the square of its features (400 cylinders: 34 of
    /// a 37 MB manifest), passed the cache's size limit and kept only some of its states. Opened
    /// from the file, every state holds the markings it was evaluated with, to the bit.
    ///
    /// Test change: the growth bound counts the markings' bytes in the manifest only (the
    /// written markings and each state's list of them), not the whole manifest. The markings are
    /// what this test protects; the rest of the manifest is each cylinder's kernel geometry, whose
    /// size is the kernel's (scx's bodies save larger than solidcore's records did) and says
    /// nothing about how the markings are written. The bound itself is unchanged: each later
    /// cylinder adds less than half the bytes of all twelve markings.
    #[test]
    fn a_saved_model_writes_each_tap_marking_once() {
        let design = |cylinders: usize| {
            let mut s = Session::new(Document::new("Marked"));
            let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap();
            for i in 0..cylinders {
                let x = 10 * i;
                run(&mut s, "solid.cylinder", json!({"radius":3,"height":6,"base":[x,0,0]}));
                // Picked in the bottom third: a pick a third of the way up, both ends free, is a tie.
                run(&mut s, "solid.thread", json!({"face":[x + 3,0,1],"designation":"M6","length":4}));
            }
            s
        };
        // The markings' bytes in the manifest: those written once, and each state's runs naming them.
        let size = |s: &Session| {
            let records = saved_geometry(s, &s.doc).unwrap().records;
            let states = records["states"].as_array().unwrap();
            serde_json::to_vec(&records["threads"]).unwrap().len()
                + states.iter().map(|state| serde_json::to_vec(&state["threads"]).unwrap().len()).sum::<usize>()
        };
        let (few, s) = (design(4), design(12));
        let markings = &s.model.state().threads;
        assert_eq!(markings.len(), 12, "one marking per cylinder");
        let per_cylinder = (size(&s) - size(&few)) / 8;
        let all = serde_json::to_vec(markings).unwrap().len();
        assert!(per_cylinder * 2 < all, "each later cylinder adds {per_cylinder} bytes of markings, its markings are {all}");
        let saved = saved_geometry(&s, &s.doc).unwrap();
        let records = &saved.records;
        let written = records["threads"].as_array().unwrap();
        let texts: std::collections::HashSet<String> = written.iter().map(Value::to_string).collect();
        assert_eq!((texts.len(), written.len()), (12, 12), "each marking once in the manifest");
        for (r, feature) in s.model.results.iter().zip(records["features"].as_array().unwrap()) {
            let state = &records["states"][feature["state"].as_u64().unwrap() as usize];
            let named: Vec<Value> = state["threads"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|run| {
                    let first = run[0].as_u64().unwrap() as usize;
                    (first..first + run[1].as_u64().unwrap() as usize).map(|i| written[i].clone())
                })
                .collect();
            assert_eq!(Value::Array(named), serde_json::to_value(&r.state.threads).unwrap(), "{}: its own markings", r.name);
        }
        // Opened from the file as saved: nothing evaluated, every state as evaluated.
        let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
        let kept = solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(&bytes)).unwrap().geometry().unwrap();
        let reopened = Session::opened(solidcraft_io::read_design(&bytes).unwrap(), Some(&kept));
        assert_eq!(reopened.model.last_recomputed, 0, "taken from the file, not evaluated");
        assert_eq!(reopened.model.results.len(), s.model.results.len());
        for (a, b) in reopened.model.results.iter().zip(&s.model.results) {
            assert_eq!(a.time_ms(), None, "{}: taken from the file", b.name);
            assert_eq!(serde_json::to_string(&a.state.threads).unwrap(), serde_json::to_string(&b.state.threads).unwrap(), "{}", b.name);
            let names = |r: &solidcraft_doc::FeatureResult| r.state.bodies.iter().map(|b| (b.name.clone(), b.feature)).collect::<Vec<_>>();
            assert_eq!(names(a), names(b), "{}", b.name);
        }
    }

    /// A saved model whose states name one large tap marking over and over is refused: every
    /// state holds its own copy of each marking it lists, so a marking counts by its text.
    #[test]
    fn a_saved_model_repeating_a_large_tap_marking_is_refused() {
        let mut s = Session::new(Document::new("Marked"));
        s.execute("solid.cylinder", &json!({"radius":3,"height":6,"base":[0,0,0]})).unwrap();
        // Picked in the bottom third: a pick a third of the way up, both ends free, is a tie.
        s.execute("solid.thread", &json!({"face":[3,0,1],"designation":"M6","length":4})).unwrap();
        let saved = saved_geometry(&s, &s.doc).unwrap();
        assert!(solidcraft_doc::Model::adopt(&s.doc, &saved).is_ok());
        let mut hostile = solidcraft_doc::SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        hostile.records["threads"][0]["designation"] = json!("M".repeat(1 << 20));
        let repeated: Vec<Value> = (0..4000).map(|_| json!([0, 1])).collect();
        let last = hostile.records["states"].as_array().unwrap().len() - 1;
        hostile.records["states"][last]["threads"] = Value::Array(repeated);
        assert!(solidcraft_doc::Model::adopt(&s.doc, &hostile).is_err());
    }

    /// A saved model whose states name one large sheet made from surfaces over and over is refused,
    /// as a repeated marking is: every state holds its own copy of each sheet it lists.
    #[test]
    fn a_saved_model_repeating_a_large_surface_sheet_is_refused() {
        let mut s = Session::new(Document::new("Sheet"));
        let rule = json!({"name": "AL2", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true});
        s.execute("sheet.manage_rules", &rule).unwrap();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "Base"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [150, 100]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("sheet.flange", &json!({"sketch": "Base"})).unwrap();
        let saved = saved_geometry(&s, &s.doc).unwrap();
        assert!(solidcraft_doc::Model::adopt(&s.doc, &saved).is_ok());
        // A large sheet listed where it is held reads back.
        let mut large = solidcraft_doc::SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        large.records["surface_sheets"][0]["body"] = json!("S".repeat(1 << 20));
        assert!(solidcraft_doc::Model::adopt(&s.doc, &large).is_ok());
        // Listed 4,000 times in one state, it is refused before any copy is made.
        let mut hostile = large;
        let last = hostile.records["states"].as_array().unwrap().len() - 1;
        hostile.records["states"][last]["surface_sheets"] = Value::Array(vec![json!(0); 4000]);
        assert!(solidcraft_doc::Model::adopt(&s.doc, &hostile).is_err());
    }

    /// A saved model whose state holds a sheet of the flat model (one saved before every sheet was
    /// made from surfaces) is stale: it is refused, and the design is evaluated again. Empty flat
    /// lists, as such a model wrote for every state that held none, read back.
    #[test]
    fn a_saved_model_holding_a_flat_sheet_is_refused() {
        let mut s = Session::new(Document::new("Sheet"));
        let rule = json!({"name": "AL2", "thickness": "2 mm", "k_factor": "0.5", "bend_radius": "1 mm", "active": true});
        s.execute("sheet.manage_rules", &rule).unwrap();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "Base"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [150, 100]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("sheet.flange", &json!({"sketch": "Base"})).unwrap();
        let saved = saved_geometry(&s, &s.doc).unwrap();
        let last = saved.records["states"].as_array().unwrap().len() - 1;
        let mut empty = solidcraft_doc::SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
        empty.records["sheets"] = json!([]);
        empty.records["states"][last]["sheets"] = json!([]);
        assert!(solidcraft_doc::Model::adopt(&s.doc, &empty).is_ok());
        let mut flat = empty;
        flat.records["sheets"] = json!([{}]);
        flat.records["states"][last]["sheets"] = json!([0]);
        assert!(solidcraft_doc::Model::adopt(&s.doc, &flat).is_err());
    }

    #[test]
    #[ignore = "manual native cache save benchmark; generate issue303-step.json first"]
    fn benchmark_native_cache_save() {
        let target = std::env::var_os("CARGO_TARGET_DIR").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("target"));
        let input = std::env::var_os("SOLIDCRAFT_BENCH_FILE").map(std::path::PathBuf::from).unwrap_or_else(|| target.join("issue303-step.json"));
        let mut session = Session::new(solidcraft_io::read_design(&std::fs::read(input).unwrap()).unwrap());
        for body in &session.world_state().unwrap().bodies {
            body.mesh();
        }
        let modes = [("json", false, "fast"), ("container", false, "fast"), ("container", true, "fast"), ("container", true, "compact")];
        let mut samples = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for round in 0..9 {
            for i in if round % 2 == 0 { [0, 1, 2, 3] } else { [3, 2, 1, 0] } {
                let (format, cache, compression) = modes[i];
                let path = target.join(format!("issue303-native-{i}.solidcraft"));
                let start = std::time::Instant::now();
                session.execute("file.save", &json!({"path":path,"format":format,"cache":cache,"compression":compression})).unwrap();
                samples[i].push(start.elapsed().as_secs_f64() * 1000.);
            }
        }
        for (i, times) in samples.iter_mut().enumerate() {
            times.sort_by(f64::total_cmp);
            let bytes = std::fs::read(target.join(format!("issue303-native-{i}.solidcraft"))).unwrap();
            assert_eq!(solidcraft_io::read_design(&bytes).unwrap(), *session.doc);
            assert_eq!(solidcraft_io::read_design_geometry(&bytes).is_some(), modes[i].1);
            eprintln!("native_save mode={i} median_ms={:.3} bytes={}", times[4], bytes.len());
        }
    }

    #[test]
    #[ignore = "manual fresh-process opening benchmark; one encoding per process"]
    fn benchmark_native_cache_open() {
        let target = std::env::var_os("CARGO_TARGET_DIR").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("target"));
        let mode = std::env::var("SOLIDCRAFT_BENCH_ENCODING").unwrap_or_else(|_| "2".into());
        let path = target.join(format!("issue303-native-{mode}.solidcraft"));
        let display = std::sync::Arc::new(std::sync::Mutex::new(None));
        let notify = display.clone();
        let start = std::time::Instant::now();
        let mut session = Session {
            open_preview: Some(Box::new(move |_| {
                *notify.lock().unwrap() = Some(start.elapsed().as_secs_f64() * 1000.);
            })),
            ..Session::default()
        };
        let result = session.execute("doc.open", &json!({"path":path})).unwrap();
        assert_eq!(result["errors"], 0);
        let reconstructed = start.elapsed().as_secs_f64() * 1000.;
        let mut triangles = 0;
        let world = session.world_state().unwrap();
        for body in &world.bodies {
            triangles += body.mesh().triangles.len();
        }
        let ready = start.elapsed().as_secs_f64() * 1000.;
        eprintln!(
            "native_open mode={mode} provisional_ms={:?} rebuilt_ms={reconstructed:.3} meshes_ready_ms={ready:.3} bodies={} triangles={triangles}",
            *display.lock().unwrap(),
            world.bodies.len()
        );
    }

    fn name_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("solidcraft-name-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn save_as_names_an_untitled_design_after_its_file() {
        let dir = name_dir("untitled");
        let path = dir.join("bracket.solidcraft");
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":20,"height":30})).unwrap();
        assert_eq!(s.doc.name, "Untitled");
        let r = s.execute("file.save_as", &json!({"path":path})).unwrap();
        assert_eq!(r["name"], "bracket");
        assert_eq!(s.doc.name, "bracket");
        assert!(!s.is_dirty(), "taking the file's name is part of the save");
        assert_eq!(solidcraft_io::read_design(&std::fs::read(&path).unwrap()).unwrap().name, "bracket");
        // Undoing the box does not bring the old name back.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.name, "bracket");
        // Saved under another file, a name taken from the old file follows it (#1710), in the
        // file too, so reopening shows it.
        let copy = dir.join("copy.solidcraft");
        s.execute("file.save_as", &json!({"path":copy})).unwrap();
        assert_eq!(s.doc.name, "copy");
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path":copy})).unwrap();
        assert_eq!(reopened.doc.name, "copy");
        // Saving again to the same file changes nothing.
        s.execute("file.save", &json!({})).unwrap();
        assert_eq!(s.doc.name, "copy");
        // As in the issue: a design opened from its file, then saved as another.
        reopened.execute("file.save_as", &json!({"path":dir.join("third.solidcraft")})).unwrap();
        assert_eq!(reopened.doc.name, "third");
        // A failed save leaves the name alone.
        let mut failed = Session::default();
        assert!(failed.execute("file.save_as", &json!({"path":dir.join("missing-dir").join("plate.solidcraft")})).is_err());
        assert_eq!(failed.doc.name, "Untitled");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A part or assembly file given to Insert STEP is refused as `.sc` is: it is a design, and
    /// no importer plugin is needed to read it.
    #[test]
    fn insert_step_does_not_ask_for_an_importer_plugin_for_a_design_file() {
        let dir = name_dir("insert-design-kinds");
        let mut s = Session::default();
        for name in ["block.sc", "block.scprt", "block.scasm", "BLOCK.SCPRT"] {
            let message = match s.execute("file.insert_step", &json!({"path": dir.join(name)})) {
                Ok(reply) => panic!("{name}: {reply}"),
                Err(e) => e.to_string(),
            };
            assert!(message.contains("only STEP, IGES") && !message.contains("plugin"), "{name}: {message}");
        }
    }

    /// `.scprt` and `.scasm` are the `.sc` design file under another name (a Linked design's
    /// parts and assemblies): each saves as a container, reopens as the same design, saves again
    /// under its own name, and renamed to `.sc` opens as the same design, byte for byte.
    ///
    /// Test change: a save here stamps the design with scx's route (owner ruling 2026-12-09:
    /// unstamped means built on solidcore, main's rule; this branch builds on scx, so saves stamp
    /// scx), so the design read back is the session's design plus that stamp ([`stamped`]),
    /// where main's, on the all-solidcore route, had none.
    #[test]
    fn a_part_or_an_assembly_file_is_a_design_file_under_another_name() {
        let dir = name_dir("linked-kinds");
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":20,"height":30,"body_name":"Block"})).unwrap();
        let volume = |s: &Session| s.model.state().body("Block").and_then(|b| b.volume());
        let built = volume(&s);
        assert!(built.is_some_and(|v| (v - 6000.0).abs() < 1e-6), "{built:?}");
        for ext in ["sc", "scprt", "scasm", "SCPRT"] {
            let path = dir.join(format!("block.{ext}"));
            s.execute("file.save_as", &json!({"path":path})).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            assert!(solidcraft_io::read_design(&bytes).is_ok(), ".{ext} holds a design container");
            let mut opened = Session::default();
            let r = opened.execute("doc.open", &json!({"path":path})).unwrap();
            assert_eq!((r["path"].as_str(), opened.doc.features.len()), (path.to_str(), s.doc.features.len()), ".{ext}");
            assert_eq!(volume(&opened), built, ".{ext}");
            opened.execute("solid.box", &json!({"length":1,"width":1,"height":1,"base":[50,0,0]})).unwrap();
            opened.execute("file.save", &json!({})).unwrap();
            assert_eq!(opened.path.as_deref(), path.to_str(), ".{ext} saves under its own name");
        }
        // Renaming between the extensions loses nothing.
        let part = dir.join("renamed.scprt");
        s.execute("file.save_as", &json!({"path":part})).unwrap();
        let renamed = dir.join("renamed.sc");
        std::fs::rename(&part, &renamed).unwrap();
        let mut from_part = Session::default();
        from_part.execute("doc.open", &json!({"path":renamed})).unwrap();
        assert_eq!(*from_part.doc, stamped(&s.doc, &s.model), "the same design");
        assert_eq!(volume(&from_part), built);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A `.scasm` links a `.scprt` as it links a `.sc`: the link keeps the part file's name and
    /// reopens with the part's body.
    #[test]
    fn an_assembly_file_links_a_part_file() {
        let dir = name_dir("linked-assembly");
        let part = dir.join("bracket.scprt");
        let mut p = Session::default();
        p.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Bracket"})).unwrap();
        p.execute("file.save_as", &json!({"path":part})).unwrap();
        let assembly = dir.join("frame.scasm");
        let mut a = Session::default();
        a.execute("file.save_as", &json!({"path":assembly})).unwrap();
        a.execute("component.insert_design", &json!({"path":part})).unwrap();
        a.execute("file.save", &json!({})).unwrap();
        let mut opened = Session::default();
        opened.execute("doc.open", &json!({"path":assembly})).unwrap();
        let links: Vec<String> = opened.doc.links.values().map(|l| l.path.clone()).collect();
        assert_eq!(links.len(), 1, "{links:?}");
        assert!(links[0].ends_with("bracket.scprt"), "{links:?}");
        let saved = solidcraft_io::read_design(&std::fs::read(&assembly).unwrap()).unwrap();
        assert_eq!(saved.links.values().map(|l| l.path.as_str()).collect::<Vec<_>>(), ["bracket.scprt"], "kept relative to the assembly's folder");
        let world = opened.world_state().unwrap();
        assert_eq!(world.bodies.len(), 1, "the part's body");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_design_is_not_saved_under_a_name_that_opens_as_another_file() {
        // #9745: a design saved as `part.step` or `part.stl` was refused or opened as a broken mesh.
        let dir = name_dir("other-kind");
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
        for name in [
            "part.step",
            "part.STP",
            "part.igs",
            "part.stl",
            "part.obj",
            "part.3mf",
            "part.glb",
            "part.dxf",
            "part.svg",
            "part.ply",
            "part.scdwg",
            "part.scdwgt",
        ] {
            let path = dir.join(name);
            for command in ["file.save_as", "file.save"] {
                let e = s.execute(command, &json!({"path":path})).unwrap_err().to_string();
                assert!(e.contains("not as a design") && e.contains(".sc"), "{command} {name}: {e}");
                assert!(!path.exists(), "{command} {name} wrote the file");
            }
        }
        let e = s.execute("file.save_as", &json!({"path":dir.join("part.stl")})).unwrap_err().to_string();
        assert!(e.contains("file.export"), "STL is an export format: {e}");
        assert!(s.path.is_none() && s.is_dirty(), "a refused save changes nothing");
        // Names that open again as the design still save, and what they write opens as it.
        for name in ["part.sc", "part.json", "part.txt", "part"] {
            let path = dir.join(name);
            s.execute("file.save_as", &json!({"path":path})).unwrap();
            let mut reopened = Session::default();
            reopened.execute("doc.open", &json!({"path":path})).unwrap();
            assert_eq!(reopened.doc.features.len(), 1, "{name} reopens as the design");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_as_keeps_a_name_the_user_chose() {
        let dir = name_dir("named");
        let mut s = Session::default();
        s.execute("file.new", &json!({"name":"Gearbox lid"})).unwrap();
        s.execute("file.save_as", &json!({"path":dir.join("lid-v2.solidcraft")})).unwrap();
        assert_eq!(s.doc.name, "Gearbox lid");
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path":dir.join("lid-v2.solidcraft")})).unwrap();
        assert_eq!(reopened.doc.name, "Gearbox lid");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #4907: after Save As the open design *is* the new file — tab, browser and the name stored
    /// in the file — whenever its name didn't come from its current file: a sample's name, or a
    /// file renamed outside SolidCraft or named by someone else. A plain Save never renames.
    #[test]
    fn save_as_names_a_borrowed_name_after_the_new_file() {
        let dir = name_dir("borrowed");
        // The issue's steps: the sample "Sample Plate" saved as "Bracket v2.solidcraft".
        let mut s = Session::default();
        s.doc_mut().name = "Sample Plate".into();
        s.execute("solid.box", &json!({"length":10,"width":20,"height":30})).unwrap();
        let path = dir.join("Bracket v2.solidcraft");
        let r = s.execute("file.save_as", &json!({"path":path})).unwrap();
        assert_eq!(r["name"], "Bracket v2");
        assert_eq!(s.doc.name, "Bracket v2");
        assert!(!s.is_dirty(), "taking the new file's name is part of the save");
        assert_eq!(solidcraft_io::read_design(&std::fs::read(&path).unwrap()).unwrap().name, "Bracket v2");
        // Undoing the box does not bring the sample's name back.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.name, "Bracket v2");
        // Reopening shows the new name too.
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path":path})).unwrap();
        assert_eq!(reopened.doc.name, "Bracket v2");
        // A file whose stored name is not its own (renamed outside SolidCraft, or saved by a
        // version before #1710): Save As names the design after the new file, while a plain
        // Save to the file it has leaves the name alone.
        let odd = dir.join("renamed.solidcraft");
        // The same file spelled another way is still the file it has (#27594).
        let alias = format!("{}/./renamed.solidcraft", dir.display());
        let kept = ["file.save", "file.save_as"].map(|command| {
            std::fs::write(&odd, solidcraft_io::write_design(&Document::new("Sample Plate")).unwrap()).unwrap();
            let mut s = Session::default();
            s.execute("doc.open", &json!({"path":odd})).unwrap();
            s.execute(command, &json!({"path":alias,"overwrite":true})).unwrap();
            (command, s.doc.name.clone())
        });
        assert_eq!(kept, ["file.save", "file.save_as"].map(|command| (command, "Sample Plate".to_string())), "saved to its own file as {alias}");
        std::fs::write(&odd, solidcraft_io::write_design(&Document::new("Sample Plate")).unwrap()).unwrap();
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path":odd})).unwrap();
        assert_eq!(s.doc.name, "Sample Plate");
        s.execute("file.save", &json!({})).unwrap();
        assert_eq!(s.doc.name, "Sample Plate", "a plain Save does not rename behind the user's back");
        s.execute("file.save_as", &json!({"path":dir.join("Bracket v3.solidcraft")})).unwrap();
        assert_eq!(s.doc.name, "Bracket v3");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn opening_an_untitled_file_shows_its_file_name() {
        let dir = name_dir("open");
        for (stored, file) in [("Untitled", "hinge.solidcraft"), ("", "spacer.json")] {
            let path = dir.join(file);
            let bytes = solidcraft_io::write_design(&Document::new(stored)).unwrap();
            std::fs::write(&path, bytes).unwrap();
            let mut s = Session::default();
            let r = s.execute("doc.open", &json!({"path":path})).unwrap();
            let stem = file.split('.').next().unwrap();
            assert_eq!(s.doc.name, stem);
            assert_eq!(r["name"], stem);
            assert!(!s.is_dirty(), "showing the file's name is not a change to save");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn open_takes_a_tab_place_and_refuses_anything_but_a_whole_number() {
        let dir = name_dir("open-tab");
        let path = dir.join("bracket.solidcraft");
        std::fs::write(&path, solidcraft_io::write_design(&Document::new("Bracket")).unwrap()).unwrap();
        // Headless there are no tabs: the place is checked and the design opens as without it.
        for tab in [json!(0), json!(3), json!(u64::MAX), Value::Null] {
            let mut s = Session::default();
            let r = s.execute("doc.open", &json!({"path": path, "tab": tab})).unwrap();
            assert_eq!(r["name"], "Bracket", "tab {tab}");
        }
        for tab in [json!(-1), json!(1.5), json!("2"), json!(f64::MAX), json!([0]), json!({"at": 0})] {
            let mut s = Session::default();
            let before = s.doc.clone();
            let e = s.execute("doc.open", &json!({"path": path, "tab": tab})).unwrap_err().to_string();
            assert!(e.contains("`tab`"), "tab {tab}: {e}");
            assert_eq!(*s.doc, *before, "a refused open leaves the design");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A design saved packaged, as plain JSON and exported as JSON reopens as the same design;
    /// a save keeps the file it replaces as the backup, and a refused save leaves the file.
    ///
    /// Test change: a save here stamps the design with scx's route (owner ruling 2026-12-09:
    /// unstamped means built on solidcore, main's rule; this branch builds on scx, so saves stamp
    /// scx), so the design read back is the session's design plus that stamp ([`stamped`]),
    /// where main's, on the all-solidcore route, had none. An export is not a save: it writes
    /// the design as it is, so the exported copy reopens unstamped.
    #[test]
    fn design_save_formats_reopen_and_preserve_atomic_backups() {
        let dir = std::env::temp_dir().join(format!("solidcraft-container-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let packaged = dir.join("design.solidcraft");
        let plain = dir.join("design.json");
        let export = dir.join("export.json");
        let mut session = Session::default();
        session.execute("solid.box", &json!({"length":10,"width":20,"height":30})).unwrap();
        session.execute("file.save_as", &json!({"path":packaged})).unwrap();
        let original = std::fs::read(&packaged).unwrap();
        assert!(solidcraft_io::is_design_container(&original));
        session.execute("file.save_as", &json!({"path":plain})).unwrap();
        assert!(std::fs::read_to_string(&plain).unwrap().contains("solidcraft/"));
        let path = session.path.clone();
        session.execute("file.export", &json!({"path":export,"format":"json"})).unwrap();
        assert_eq!(session.path, path);
        // Saved, the design carries this run's stamp; exported, it is written as it is, unstamped.
        let saved = stamped(&session.doc, &session.model);
        for (file, want) in [(&packaged, &saved), (&plain, &saved), (&export, &*session.doc)] {
            let mut reopened = Session::default();
            reopened.execute("doc.open", &json!({"path":file})).unwrap();
            assert_eq!(*reopened.doc, *want, "{}", file.display());
            let measure = reopened.execute("inspect.measure", &json!({})).unwrap();
            assert_eq!(measure["body_count"], 1);
            assert!((measure["bodies"][0]["volume_mm3"].as_f64().unwrap() - 6000.0).abs() < 1e-6);
        }
        session.execute("file.save", &json!({"path":packaged})).unwrap();
        assert_eq!(std::fs::read(solidcraft_io::backup_path(&packaged)).unwrap(), original);
        let before = std::fs::read(&packaged).unwrap();
        assert!(session.execute("file.save", &json!({"path":packaged,"format":"invalid"})).is_err());
        assert_eq!(std::fs::read(&packaged).unwrap(), before);
        session.execute("file.save", &json!({"path":packaged,"format":"json"})).unwrap();
        assert!(std::fs::read_to_string(&packaged).unwrap().contains("solidcraft/"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A watched open reports the timeline's progress; cancelled, it skips the rebuild.
    #[test]
    fn watched_open_reports_progress_and_stops_when_cancelled() {
        use solidcraft_doc::progress::{Progress, watch};
        use std::sync::Arc;
        let dir = std::env::temp_dir().join(format!("solidcraft-watched-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("three.solidcraft").to_string_lossy().to_string();
        let mut s = Session::default();
        for x in [0, 20, 40] {
            s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"corner":[x,0,0]})).unwrap();
        }
        // Without its model: the timeline is evaluated (and watched) as it opens.
        s.execute("file.save", &json!({"path":path, "cache": false})).unwrap();

        let progress = Arc::new(Progress::default());
        let mut opened = Session::default();
        watch(progress.clone(), || opened.execute("doc.open", &json!({"path":path}))).unwrap();
        assert_eq!(progress.features(), (3, 3));
        assert_eq!(opened.world_state().unwrap().bodies.len(), 3);

        let progress = Arc::new(Progress::default());
        progress.cancel();
        let mut stopped = Session::default();
        // Not from the model the first open kept: that one is not rebuilt at all.
        watch(progress, || stopped.execute("doc.open", &json!({"path":path, "reuse_import": false}))).unwrap();
        assert!(stopped.model.results.iter().all(|r| r.skipped), "no feature was rebuilt after Cancel");
        assert!(stopped.world_state().unwrap().bodies.is_empty());

        // After Cancel, Save keeps the design but must say that opening will rebuild it.
        let saved = stopped.execute("file.save", &json!({"path":path})).unwrap();
        let notice = saved["cache_not_saved"].as_str().expect("the unevaluated model needs a cache notice");
        assert!(notice.contains("there are no evaluated bodies to cache") && notice.contains("will rebuild"), "{saved}");
        assert_eq!(saved["warnings"][0], notice);
        let bytes = std::fs::read(&path).unwrap();
        assert!(!DesignContainerReader::new(Cursor::new(bytes.as_slice())).unwrap().has_model_cache());
        assert_eq!(solidcraft_io::read_design(&bytes).unwrap().to_json(), stopped.doc.to_json());
        assert!(stopped.model.results.iter().all(|r| r.skipped), "saving must not rebuild the cancelled model");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #10198: a design opened a feature at a time ([`OpenSteps`]) is the design `doc.open`
    /// opens: the same features, results, bodies and history marker, with its file and name. Its
    /// import is offered before the step that evaluates it, and other files are left to `doc.open`.
    #[test]
    fn a_design_opened_a_feature_at_a_time_is_the_one_doc_open_opens() {
        use super::open_steps::OpenSteps;
        let dir = std::env::temp_dir().join(format!("solidcraft-open-steps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("steps.sc").to_string_lossy().to_string();
        let step = solidcraft_kernel::STEP_CYLINDER_SEAM_PATH;
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
        s.execute("file.insert_step", &json!({"path": step})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("solid.box", &json!({"length":5,"width":5,"height":5,"corner":[40,0,0]})).unwrap();
        s.execute("solid.box", &json!({"length":5,"width":5,"height":5,"corner":[60,0,0]})).unwrap();
        let features = s.doc.features.len();
        s.execute("timeline.rollback", &json!({"position": features - 1})).unwrap();
        s.execute("file.save", &json!({"path": path, "cache": false})).unwrap();

        let mut whole = Session::default();
        // Neither takes the model the other kept (`reuse_import`): both evaluate the design.
        let opened = whole.execute("doc.open", &json!({"path": path, "read_only": true, "reuse_import": false})).unwrap();

        let mut steps = OpenSteps::start(&json!({"path": path, "read_only": true, "reuse_import": false}), Default::default())
            .unwrap()
            .expect("a design is opened in steps");
        assert_eq!(steps.path(), path);
        assert_eq!(steps.progress(), (0, features - 1), "the saved marker is where evaluation stops");
        let mut imports = 0;
        let mut n = 0;
        while !steps.done() {
            if let Some(text) = steps.next_import() {
                assert!(text.contains("ISO-10303-21"));
                imports += 1;
            }
            steps.step();
            n += 1;
            assert_eq!(steps.progress().0, n);
        }
        assert_eq!((imports, n), (1, features - 1));
        assert!(!steps.step(), "nothing is left to evaluate");
        let mut stepped = Session::default();
        let reply = steps.finish(&mut stepped).unwrap();

        assert_eq!(reply, opened);
        assert_eq!(stepped.doc, whole.doc);
        assert_eq!(stepped.doc.marker, Some(features - 1));
        assert_eq!((stepped.path.as_deref(), stepped.read_only), (Some(path.as_str()), true));
        let summary = |s: &Session| -> Vec<(u64, bool, bool)> { s.model.results.iter().map(|r| (r.id, r.skipped, r.error.is_some())).collect() };
        assert_eq!(summary(&stepped), summary(&whole));
        let bodies = |s: &Session| -> Vec<(String, usize)> {
            s.world_state().unwrap().bodies.iter().map(|b| (b.name.clone(), b.mesh().triangles.len())).collect()
        };
        assert_eq!(bodies(&stepped), bodies(&whole));
        assert_eq!(stepped.world_state().unwrap().bodies.len(), 3, "the box, the cylinder and the box before the marker");
        assert!(stepped.model.is_current(&stepped.doc));

        // Other files, and STEP-only options, are opened by `doc.open`.
        for p in [json!({"path": step}), json!({"path": "part.stl"}), json!({"path": path, "up": "y"}), json!({})] {
            assert!(OpenSteps::start(&p, Default::default()).unwrap().is_none(), "{p}");
        }
        assert!(OpenSteps::start(&json!({"path": dir.join("missing.sc").to_string_lossy()}), Default::default()).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A design opened a feature at a time is evaluated under the session's check mode, as
    /// `doc.open` is. Started under another mode than the session's (the mode changed meanwhile),
    /// nothing evaluated under it stands: every feature is evaluated again. The bar's last round
    /// is one the check refuses on solidcore (kernel case
    /// fillets/1207-fillet-bar-top-edge-after-boss-arc-round-r0-5), so there the modes differ in
    /// their errors too.
    #[test]
    fn a_design_opened_a_feature_at_a_time_is_checked_under_the_sessions_mode() {
        use super::open_steps::OpenSteps;
        use solidcraft_kernel::Validation;
        let dir = std::env::temp_dir().join(format!("solidcraft-open-steps-mode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("steps.sc").to_string_lossy().to_string();
        let mut s = Session::default();
        s.set_validation(Validation::Off);
        s.execute("solid.box", &json!({"length": 100, "width": 30, "height": 10, "corner": [0, -15, 0], "body_name": "Arm"})).unwrap();
        s.execute("solid.cylinder", &json!({"diameter": 40, "height": 20, "base": [0, 0, 0], "operation": "join", "targets": ["Arm"]})).unwrap();
        s.execute("solid.fillet", &json!({"edges": [[16, 12, 10]], "radius": 2})).unwrap();
        s.execute("solid.fillet", &json!({"edges": [[60, -15, 10]], "radius": 0.5})).unwrap();
        s.execute("file.save", &json!({"path": path, "cache": false})).unwrap();
        let errors = |s: &Session| s.model.results.iter().filter(|r| r.error.is_some()).count();
        let open = |mode: Validation| {
            let mut whole = Session::default();
            whole.set_validation(mode);
            whole.execute("doc.open", &json!({"path": path})).unwrap();
            errors(&whole)
        };
        // Each evaluation of the design takes seconds (its last round), so each mode's reference
        // is opened once and each starting mode is tried once.
        for mode in Validation::ALL {
            let reference = open(mode);
            let mut starts = vec![mode];
            for other in [Validation::EachFeature, Validation::Off] {
                if !starts.contains(&other) {
                    starts.push(other);
                }
            }
            for started in starts {
                let mut steps = OpenSteps::start(&json!({"path": path}), started).unwrap().expect("a design is opened in steps");
                while steps.step() {}
                let mut stepped = Session::default();
                stepped.set_validation(mode);
                steps.finish(&mut stepped).unwrap();
                assert_eq!(stepped.validation(), mode);
                assert_eq!(errors(&stepped), reference, "started under {started:?}, the session's mode {mode:?}");
                let again = if started == mode { 0 } else { stepped.doc.features.len() };
                assert_eq!(stepped.model.last_recomputed, again, "started under {started:?}, the session's mode {mode:?}");
                assert!(stepped.model.is_current(&stepped.doc));
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Every option the format registry offers is a parameter its owning command documents,
    /// so the registry and the commands can't drift apart.
    #[test]
    fn registry_options_name_documented_command_parameters() {
        use solidcraft_io::formats;
        let params_of = |id: &str| crate::find_command(id).map(|c| c.params).unwrap_or_else(|| panic!("registry names unknown command {id}"));
        for f in formats::FORMATS {
            if let Some(import) = &f.import {
                for o in import.options {
                    let ids: &[&str] = match import.target {
                        formats::ImportTarget::Mesh => &["doc.open", "file.insert_mesh"],
                        formats::ImportTarget::Kicad => &["doc.open"],
                        _ => &["doc.open", "file.insert_step"],
                    };
                    for id in ids {
                        assert!(params_of(id).contains(o.param), "{}: `{}` is not a documented parameter of {id}", f.id, o.param);
                    }
                }
            }
            if let Some(export) = &f.export {
                let params = params_of(export.command);
                if let Some(format) = export.format {
                    assert!(params.contains(format), "{}: `{format}` is not a documented format of {}", f.id, export.command);
                }
                for o in export.options {
                    assert!(params.contains(o.param), "{}: `{}` is not a documented parameter of {}", f.id, o.param, export.command);
                }
            }
        }
        for o in formats::DESIGN_SAVE_OPTIONS {
            assert!(params_of("file.save_as").contains(o.param), "`{}` is not a documented parameter of file.save_as", o.param);
        }
    }

    /// A design holding a STEP file that kept no model cache (a report's copy, one saved while the
    /// import's check still ran) opens from the import this build kept when it opened the file
    /// before, instead of reading, healing and converting it again: the same bodies, number for
    /// number, with the same names and face names. A design holding other STEP bytes reads them.
    #[test]
    fn a_design_holding_a_step_file_opens_from_the_kept_import_with_the_same_bodies() {
        use sha2::Digest as _;
        use std::sync::atomic::{AtomicUsize, Ordering};
        #[derive(Default)]
        struct Kept {
            entries: std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>,
            hits: AtomicUsize,
        }
        impl solidcraft_kernel::ImportStore for Kept {
            fn identity(&self) -> &str {
                "engine tests"
            }
            fn read(&self, key: &str) -> Option<Vec<u8>> {
                let found = self.entries.lock().unwrap().get(key).cloned();
                if found.is_some() {
                    self.hits.fetch_add(1, Ordering::SeqCst);
                }
                found
            }
            fn write(&self, key: &str, bytes: &[u8]) {
                self.entries.lock().unwrap().insert(key.to_owned(), bytes.to_vec());
            }
        }
        let dir = std::env::temp_dir().join(format!("solidcraft-kept-step-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A design whose one feature imports a block `length` long and a post, saved without a model cache.
        let design = |length: f64| {
            let mut part = Session::default();
            part.execute("solid.box", &json!({"length": length, "width": 20, "height": 5})).unwrap();
            part.execute("solid.cylinder", &json!({"radius": 3, "height": 12, "base": [60, 0, 0], "operation": "new"})).unwrap();
            let step = dir.join(format!("part-{length}.step"));
            part.execute("file.export", &json!({"path": step})).unwrap();
            let bytes = std::fs::read(&step).unwrap();
            let mut doc = Document::new("Holder");
            doc.add_feature(solidcraft_io::step_import_feature(&bytes, "part.step").unwrap().kind, None).unwrap();
            let path = dir.join(format!("holder-{length}.solidcraft"));
            std::fs::write(&path, solidcraft_io::write_design_container(&doc).unwrap()).unwrap();
            solidcraft_kernel::forget_recent_step_imports();
            path
        };
        let store = std::sync::Arc::new(Kept::default());
        // Not from the model kept for the whole design, which needs no import.
        let open = |path: &std::path::Path| {
            let mut s = Session::default();
            solidcraft_kernel::with_import_store(store.clone(), || s.execute("doc.open", &json!({"path": path, "reuse_import": false}))).unwrap();
            s
        };
        let bodies = |s: &Session| -> Vec<(String, String, Vec<String>)> {
            let st = s.model.state();
            st.bodies
                .iter()
                .map(|b| {
                    let brep = format!("{:x}", sha2::Sha256::digest(solidcraft_kernel::scx_record_text(&b.body).unwrap().as_bytes()));
                    (b.name.clone(), brep, solidcraft_doc::naming::face_names(b).to_vec())
                })
                .collect()
        };
        let holder = design(40.0);
        let first = open(&holder);
        assert!(first.model.results.iter().all(|r| r.error.is_none()));
        let read = bodies(&first);
        assert_eq!(read.len(), 2);
        // Kept once the import's check has ended, on a thread of its own.
        let start = std::time::Instant::now();
        while store.entries.lock().unwrap().is_empty() {
            assert!(start.elapsed() < std::time::Duration::from_secs(60), "the checked import was not kept");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        drop(first);
        solidcraft_kernel::forget_recent_step_imports();
        let again = open(&holder);
        assert_eq!(store.hits.load(Ordering::SeqCst), 1, "opened from the kept import");
        assert_eq!(bodies(&again), read, "the same bodies, names and face names");
        assert!(!again.model.checking_imports(), "no check is left to run");
        drop(again);
        solidcraft_kernel::forget_recent_step_imports();
        // Other STEP bytes (a longer block) are read, not found.
        let longer = open(&design(41.0));
        assert_eq!(store.hits.load(Ordering::SeqCst), 1, "changed bytes are imported again");
        assert_ne!(bodies(&longer), read);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Issue #22667: a STEP file's decoded bodies, exact bounds, mass properties and warnings are
    /// cached by STEP text SHA-256 on disk and reused across fresh sessions, second designs,
    /// different file paths/names, and linked STEP components; corrupt entries safely fall back
    /// to a fresh import.
    #[test]
    fn step_content_cache_reuses_bodies_bounds_and_mass_across_designs_links_and_sessions() {
        use sha2::Digest as _;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingStore {
            inner: std::sync::Arc<dyn solidcraft_kernel::ImportStore>,
            hits: AtomicUsize,
        }
        impl solidcraft_kernel::ImportStore for CountingStore {
            fn identity(&self) -> &str {
                self.inner.identity()
            }
            fn read(&self, key: &str) -> Option<Vec<u8>> {
                let found = self.inner.read(key);
                if found.is_some() {
                    self.hits.fetch_add(1, Ordering::SeqCst);
                }
                found
            }
            fn write(&self, key: &str, bytes: &[u8]) {
                self.inner.write(key, bytes);
            }
        }

        let dir = std::env::temp_dir().join(format!("solidcraft-step-cache-22667-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache_dir = dir.join("cache");
        std::fs::create_dir_all(&cache_dir).unwrap();

        // Produce a multi-solid STEP file and a byte-identical copy under a different filename.
        let mut src = Session::default();
        src.execute("solid.box", &json!({"length": 36, "width": 18, "height": 8})).unwrap();
        src.execute("solid.cylinder", &json!({"radius": 4, "height": 14, "base": [60, 0, 0], "operation": "new"})).unwrap();
        let step_a = dir.join("bracket.step");
        let step_b = dir.join("other-alias.step");
        src.execute("file.export", &json!({"path": step_a})).unwrap();
        let step_bytes = std::fs::read(&step_a).unwrap();
        std::fs::write(&step_b, &step_bytes).unwrap();

        // Build a second `.solidcraft` design holding the exact same STEP text (no model cache).
        let mut embedded_doc = Document::new("SecondDesign");
        embedded_doc.add_feature(solidcraft_io::step_import_feature(&step_bytes, "embedded.step").unwrap().kind, None).unwrap();
        let embedded_path = dir.join("second-design.solidcraft");
        std::fs::write(&embedded_path, solidcraft_io::write_design_container(&embedded_doc).unwrap()).unwrap();
        solidcraft_kernel::forget_recent_step_imports();

        let cache = solidcraft_io::ImportCache::new(cache_dir.clone());
        let store =
            std::sync::Arc::new(CountingStore { inner: cache.step_store().expect("test build trusts step import store"), hits: AtomicUsize::new(0) });

        let settle_and_wait = |s: &mut Session| {
            let running: Vec<_> = s.model.running_import_checks().map(|(_, c)| c).collect();
            for checks in running {
                checks.wait();
            }
            s.model.settle_import_checks();
            solidcraft_kernel::wait_for_kept_imports();
        };

        let snapshot = |s: &Session| -> (Vec<(String, [u64; 5], [u64; 6])>, Vec<Option<String>>) {
            let st = s.model.state();
            let bodies = st
                .bodies
                .iter()
                .map(|b| {
                    let brep = format!("{:x}", sha2::Sha256::digest(solidcraft_kernel::scx_record_text(&b.body).unwrap().as_bytes()));
                    let m = solidcraft_kernel::measure_mass(&b.body).unwrap();
                    let bb = b.body.exact_bounds().unwrap();
                    (
                        brep,
                        [m.volume.to_bits(), m.area.to_bits(), m.centroid.x.to_bits(), m.centroid.y.to_bits(), m.centroid.z.to_bits()],
                        [bb.min.x.to_bits(), bb.min.y.to_bits(), bb.min.z.to_bits(), bb.max.x.to_bits(), bb.max.y.to_bits(), bb.max.z.to_bits()],
                    )
                })
                .collect();
            let warnings = s.model.results.iter().map(|r| r.warning.clone()).collect();
            (bodies, warnings)
        };

        // 1. Cold miss: `file.insert_step` populates the disk cache.
        let mut s1 = Session::default();
        solidcraft_kernel::with_import_store(store.clone(), || s1.execute("file.insert_step", &json!({"path": step_a}))).unwrap();
        assert_eq!(store.hits.load(Ordering::SeqCst), 0, "cold insert must miss");
        settle_and_wait(&mut s1);
        let cold = snapshot(&s1);
        assert_eq!(cold.0.len(), 2);
        drop(s1);
        solidcraft_kernel::forget_recent_step_imports();

        // 2. Warm hit across a fresh Session + second `.solidcraft` design holding the same STEP text.
        let mut s2 = Session::default();
        solidcraft_kernel::with_import_store(store.clone(), || s2.execute("doc.open", &json!({"path": embedded_path}))).unwrap();
        assert_eq!(store.hits.load(Ordering::SeqCst), 1, "second design must reuse cached STEP import");
        assert!(!s2.model.checking_imports());
        for b in &s2.model.state().bodies {
            assert!(b.body.has_cached_mass(), "warm body in second design must arrive with cached mass properties");
            assert!(b.body.has_cached_exact_bounds(), "warm body in second design must arrive with cached exact bounds");
        }
        assert_eq!(snapshot(&s2), cold, "second design bodies, bounds, mass and warnings must be bit-identical");
        drop(s2);
        solidcraft_kernel::forget_recent_step_imports();

        // 3. Warm hit across a fresh Session + `file.insert_step` from a different path/filename.
        let mut s3 = Session::default();
        solidcraft_kernel::with_import_store(store.clone(), || s3.execute("file.insert_step", &json!({"path": step_b}))).unwrap();
        assert_eq!(store.hits.load(Ordering::SeqCst), 2, "different path with identical STEP bytes must reuse cache");
        for b in &s3.model.state().bodies {
            assert!(b.body.has_cached_mass(), "warm body from alias path must arrive with cached mass properties");
            assert!(b.body.has_cached_exact_bounds(), "warm body from alias path must arrive with cached exact bounds");
        }
        assert_eq!(snapshot(&s3), cold);

        // 4. Warm hit across a fresh Session opening a saved assembly with a linked STEP component (`linked_bodies: false`).
        let asm_path = dir.join("linked-asm.solidcraft");
        s3.execute("file.save", &json!({"path": asm_path, "linked_bodies": false})).unwrap();
        drop(s3);
        solidcraft_kernel::forget_recent_step_imports();

        let mut s4 = Session::default();
        let hits_before_link = store.hits.load(Ordering::SeqCst);
        solidcraft_kernel::with_import_store(store.clone(), || s4.execute("doc.open", &json!({"path": asm_path}))).unwrap();
        assert!(store.hits.load(Ordering::SeqCst) > hits_before_link, "linked STEP component must reuse cached import");
        for b in &s4.model.state().bodies {
            assert!(b.body.has_cached_mass(), "warm linked STEP body must arrive with cached mass properties");
            assert!(b.body.has_cached_exact_bounds(), "warm linked STEP body must arrive with cached exact bounds");
        }
        assert_eq!(snapshot(&s4), cold);
        drop(s4);
        solidcraft_kernel::forget_recent_step_imports();

        // 5. Corrupt disk entry safely falls back to a fresh import.
        let mut corrupted = 0usize;
        for entry in std::fs::read_dir(&cache_dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "step-import") {
                std::fs::write(&path, b"corrupt-step-import-bytes").unwrap();
                corrupted += 1;
            }
        }
        assert_eq!(corrupted, 1, "expected one .step-import entry on disk");
        let mut s5 = Session::default();
        solidcraft_kernel::with_import_store(store.clone(), || s5.execute("doc.open", &json!({"path": embedded_path}))).unwrap();
        settle_and_wait(&mut s5);
        assert_eq!(snapshot(&s5), cold, "corrupt entry must fall back to bit-identical fresh import");
        drop(s5);
        assert_eq!(cache.clear().unwrap(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A+B benchmark for Issue #22667: cold vs warm open + exact_bounds + measure_mass on the
    /// multi-face `plate_100_holes.step` fixture.
    #[test]
    #[ignore = "benchmark: run explicitly with -- --ignored --nocapture"]
    fn bench_step_content_cache_cold_vs_warm() {
        use sha2::Digest as _;
        use std::time::Instant;

        let dir = std::env::temp_dir().join(format!("solidcraft-step-bench-22667-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache_dir = dir.join("cache");
        std::fs::create_dir_all(&cache_dir).unwrap();

        let step_bytes = solidcraft_kernel::STEP_PLATE_100_HOLES.as_bytes();
        let mut doc = Document::new("Plate100Holes");
        doc.add_feature(solidcraft_io::step_import_feature(step_bytes, "plate_100_holes.step").unwrap().kind, None).unwrap();
        let design_path = dir.join("plate_100_holes.solidcraft");
        std::fs::write(&design_path, solidcraft_io::write_design_container(&doc).unwrap()).unwrap();
        solidcraft_kernel::forget_recent_step_imports();

        let cache = solidcraft_io::ImportCache::new(cache_dir);
        let store = cache.step_store().expect("test build trusts step import store");

        let measure_all = |s: &Session| -> (usize, Vec<([u64; 5], [u64; 6])>) {
            let st = s.model.state();
            let mut faces = 0usize;
            let data = st
                .bodies
                .iter()
                .map(|b| {
                    faces += b.body.face_count();
                    let bb = b.body.exact_bounds().unwrap();
                    let m = solidcraft_kernel::measure_mass(&b.body).unwrap();
                    (
                        [m.volume.to_bits(), m.area.to_bits(), m.centroid.x.to_bits(), m.centroid.y.to_bits(), m.centroid.z.to_bits()],
                        [bb.min.x.to_bits(), bb.min.y.to_bits(), bb.min.z.to_bits(), bb.max.x.to_bits(), bb.max.y.to_bits(), bb.max.z.to_bits()],
                    )
                })
                .collect();
            (faces, data)
        };
        let brep_hashes = |s: &Session| -> Vec<String> {
            s.model
                .state()
                .bodies
                .iter()
                .map(|b| format!("{:x}", sha2::Sha256::digest(solidcraft_kernel::encode_native_body(&b.body).unwrap())))
                .collect()
        };

        // Cold (A): empty cache -> full STEP import + exact_bounds + measure_mass.
        let t0 = Instant::now();
        let mut cold_session = Session::default();
        solidcraft_kernel::with_import_store(store.clone(), || cold_session.execute("doc.open", &json!({"path": design_path}))).unwrap();
        let (faces, cold_data) = measure_all(&cold_session);
        let cold_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let cold_breps = brep_hashes(&cold_session);

        let running: Vec<_> = cold_session.model.running_import_checks().map(|(_, c)| c).collect();
        for checks in running {
            checks.wait();
        }
        cold_session.model.settle_import_checks();
        solidcraft_kernel::wait_for_kept_imports();
        drop(cold_session);
        solidcraft_kernel::forget_recent_step_imports();

        // Warm (B): fresh Session + populated disk cache -> decode + instant bounds & mass hit.
        let t1 = Instant::now();
        let mut warm_session = Session::default();
        solidcraft_kernel::with_import_store(store, || warm_session.execute("doc.open", &json!({"path": design_path}))).unwrap();
        let warm_prepopulated = warm_session.model.state().bodies.iter().all(|b| b.body.has_cached_mass() && b.body.has_cached_exact_bounds());
        let (_, warm_data) = measure_all(&warm_session);
        let warm_ms = t1.elapsed().as_secs_f64() * 1000.0;
        let warm_breps = brep_hashes(&warm_session);

        assert!(warm_prepopulated, "warm bodies must arrive with cached mass properties and exact bounds");
        assert_eq!(warm_breps, cold_breps, "warm bodies must be bit-identical to cold");
        assert_eq!(warm_data, cold_data, "warm bounds and mass properties must be bit-identical to cold");
        let speedup = cold_ms / warm_ms.max(0.001);
        println!("STEP cache bench (plate_100_holes, {faces} faces): cold_ms={cold_ms:.2}, warm_ms={warm_ms:.2}, speedup={speedup:.2}x");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Saving after a state with unpinned body names finalizes pinning before serializing bytes
    /// and calling `mark_saved`, leaving the session clean and `document.close` unblocked (#29330).
    #[test]
    fn file_save_pins_before_writing_and_leaves_document_clean() {
        let dir = std::env::temp_dir().join(format!("solidcraft-file-save-pins-clean-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("saved.sc").to_string_lossy().to_string();

        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        {
            let doc = s.doc_mut();
            doc.features[0].body_names.clear();
            doc.reserved_body_names.clear();
        }
        assert!(s.doc.features[0].body_names.is_empty());

        s.execute("file.save_as", &json!({"path": path})).unwrap();
        assert!(!s.is_dirty(), "session must be clean right after file.save_as");
        assert!(!s.doc.features[0].body_names.is_empty(), "body_names must be pinned during save");

        let first_disk = solidcraft_io::read_design(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(first_disk.features[0].body_names, s.doc.features[0].body_names);

        s.execute("file.save", &json!({})).unwrap();
        assert!(!s.is_dirty(), "session must stay clean after second save");
        let second_disk = solidcraft_io::read_design(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(second_disk, first_disk, "second save must write the same document");

        s.execute("document.close", &json!({})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Adopting a background save keeps the live session clean when no concurrent edit occurred
    /// (adopting save-time normalizations), while still keeping concurrent edits dirty (#29330).
    #[test]
    fn adopt_save_keeps_session_clean_after_save_time_pinning_and_preserves_concurrent_edits() {
        let dir = std::env::temp_dir().join(format!("solidcraft-adopt-save-pins-clean-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("adopted.sc").to_string_lossy().to_string();

        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        {
            let doc = s.doc_mut();
            doc.features[0].body_names.clear();
            doc.reserved_body_names.clear();
        }

        let mut copy = s.scratch();
        copy.execute("file.save_as", &json!({"path": path})).unwrap();
        s.adopt_save(&copy);
        assert!(!s.is_dirty(), "adopt_save must leave session clean after save-time normalization");
        assert_eq!(s.doc.features[0].body_names, copy.doc.features[0].body_names);

        let mut copy2 = s.scratch();
        copy2.path.clone_from(&s.path);
        copy2.execute("file.save", &json!({})).unwrap();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0]})).unwrap();
        s.adopt_save(&copy2);
        assert!(s.is_dirty(), "concurrent edit made while saving must stay dirty (#6003)");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #39355: the old comparison accepted this rebuild of the 0.70.0 surface as the saved
    /// one. Its modelling source still matches, but opening must compare the two again.
    #[test]
    fn a_reopen_checks_the_saved_model_again_when_the_comparison_changes() {
        let dir = tempfile::tempdir().unwrap();
        let name = "boundary-crown-narrow-loop-0.70.0.sc";
        let path = super::super::design_link::absolute(&dir.path().join(name));
        let path = path.to_str().unwrap();
        std::fs::copy(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name), path).unwrap();
        let file = solidcraft_io::read_design_file_once(path, None::<fn(solidcraft_io::DesignPreview)>, false).unwrap();
        let rebuilt = Session::opened(file.doc, None);
        // Seed pre-versioned and earlier-comparison entries with this build's model.
        let cache = import_cache().unwrap().within(OPENED_DESIGNS);
        let content = file.content.as_deref().unwrap();
        let earlier = format!("compared:{}:{content}", "0".repeat(64));
        let saved = rebuilt.model.saved(&rebuilt.doc).unwrap();
        for content in [content, &earlier] {
            let key = solidcraft_io::ImportCache::design_key(content, path);
            cache.write(&key, &rebuilt.doc, &saved, &json!({})).unwrap();
            let (_, current) = cache.read_design(&key).unwrap();
            assert!(current, "the kept model is current by modelling source");
        }
        let current = super::read_design(&mut Session::default(), path, false, false).unwrap().0.content.unwrap();
        assert_eq!(current, format!("compared:{}:{content}", env!("SOLIDCRAFT_OPEN_COMPARISON")));
        let key = solidcraft_io::ImportCache::design_key(&current, path);
        assert!(cache.read_design(&key).is_none(), "the earlier comparison must not satisfy this one");

        let params = json!({"path": path});
        let mut opened = Session::default();
        let reply = opened.execute("doc.open", &params).unwrap();
        assert!(reply["warnings"].to_string().contains("B came out differently"), "{reply}");
        let area = |s: &mut Session| s.execute("inspect.measure", &json!({})).unwrap()["bodies"][0]["area_mm2"].as_f64().unwrap();
        assert!((area(&mut opened) - 303.204).abs() < 1e-3, "the area measured by 0.70.0");
        opened.execute("edit.undo", &json!({})).unwrap();
        assert!((area(&mut opened) - 303.204).abs() > 10.0, "Undo shows the rebuild");

        let steps = open_steps::OpenSteps::start(&params, solidcraft_kernel::Validation::default()).unwrap().unwrap();
        let mut window = Session::default();
        steps.finish(&mut window).unwrap();
        assert!(window.rechecking() && (area(&mut window) - 303.204).abs() < 1e-3, "the window shows the saved surface at once");
        assert!(window.settle_recheck(true).join(" ").contains("B came out differently"));
    }

    /// A design another build saved, opened again once this build kept its model (#29815): the
    /// open takes the kept model and leaves the file's stale cache unread, since it would use it
    /// for nothing, in a script, a window and the stepped open alike; the design opens as the
    /// first open left it. An open that does not take the kept model (another check mode) reads
    /// the stale cache and compares its rebuild with it, as before.
    #[test]
    fn a_reopen_taking_the_kept_model_leaves_the_stale_cache_unread() {
        use solidcraft_kernel::Validation;
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 50, "operation": "join"})).unwrap();
        let path = with_stale_model(dir.path(), "another-build.sc", &s.doc, &s.model.saved(&s.doc).unwrap());
        let open = |mut opened: Session, validation| {
            opened.set_validation(validation);
            STALE_READS.with(|n| n.set(0));
            let reply = opened.execute("doc.open", &json!({"path": path})).unwrap();
            (opened, reply, STALE_READS.with(|n| n.get()))
        };
        let (first, first_reply, read) = open(Session::default(), Validation::default());
        assert_eq!((first.model.recomputed > 0, read), (true, 1), "the first open rebuilds and compares with the stale cache");
        let (again, reply, read) = open(Session::default(), Validation::default());
        assert_eq!((again.model.recomputed, read), (0, 0), "the kept model is taken, the stale cache left unread");
        assert_eq!((reply, volumes(&again)), (first_reply.clone(), volumes(&first)));
        let window = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        let (window, reply, read) = open(window, Validation::default());
        assert_eq!((window.model.recomputed, read, window.rechecking()), (0, 0, false));
        assert_eq!((reply, volumes(&window)), (first_reply, volumes(&first)));
        STALE_READS.with(|n| n.set(0));
        let mut steps = super::open_steps::OpenSteps::start(&json!({"path": path}), Validation::default()).unwrap().unwrap();
        assert!(steps.take_provisional().is_none());
        let mut stepped = Session::default();
        steps.finish(&mut stepped).unwrap();
        assert_eq!((stepped.model.recomputed, STALE_READS.with(|n| n.get())), (0, 0));
        assert_eq!(volumes(&stepped), volumes(&first));
        let (other, _, read) = open(Session::default(), Validation::Off);
        assert_eq!((other.model.recomputed > 0, read), (true, 1), "a kept model not taken: the stale cache is read and compared");
        assert_eq!(volumes(&other), volumes(&first));
    }

    /// The full checks run at once on several bodies give what checking them one after another
    /// gives, in body order (and only for the bodies asked).
    #[test]
    fn full_checks_in_parallel_are_the_serial_ones_in_body_order() {
        let mut s = Session::default();
        for (i, name) in ["A", "B", "C", "D", "E", "F"].into_iter().enumerate() {
            let x = 30.0 * i as f64;
            s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": name})).unwrap();
            s.execute("solid.fillet", &json!({"body": name, "edges": [[x + 5.0, 0, 10]], "radius": 2})).unwrap();
        }
        let checks =
            |bodies: &[String]| -> Vec<_> { super::full_checks(&s, bodies).into_iter().map(|(name, r)| (name, r.unwrap().unwrap())).collect() };
        let serial = |bodies: &[String]| -> Vec<_> {
            let state = s.model.state();
            let asked = state.bodies.iter().filter(|b| bodies.is_empty() || bodies.contains(&b.name));
            asked.map(|b| (b.name.clone(), solidcraft_kernel::full_check_report(&b.body).unwrap())).collect()
        };
        assert_eq!(checks(&[]), serial(&[]));
        let some = vec!["E".to_string(), "B".to_string()];
        assert_eq!(checks(&some), serial(&some));
    }

    /// A body the full check fails, one it could not decide on and one it could not check each
    /// say so in words of their own; a body it passes says nothing.
    #[test]
    fn a_full_check_says_what_it_found_apart_from_what_it_could_not_decide() {
        let failed = solidcraft_kernel::full_check_report(&solidcraft_kernel::faulty_block().unwrap());
        let line = super::full_check_line("Pin", Some(&failed)).unwrap();
        assert!(line.starts_with("Pin: the full check finds:\nEdgeOffFace: "), "{line}");
        assert_eq!(super::undecided_line("Pin", Some(&failed)), None);
        let mut open = solidcraft_kernel::FullCheckReport::default();
        assert_eq!((super::full_check_line("Pin", Some(&Ok(open.clone()))), super::undecided_line("Pin", Some(&Ok(open.clone())))), (None, None));
        open.undecided.push("SsiRefused: f5 f8".into());
        let open = Ok(open);
        assert_eq!(super::full_check_line("Pin", Some(&open)), None, "an open question is no finding");
        assert_eq!(super::undecided_line("Pin", Some(&open)).as_deref(), Some("Pin: the full check could not decide:\nSsiRefused: f5 f8"));
        assert!(super::full_check_line("Pin", None).is_some_and(|l| l.contains("could not run")));
    }

    /// `branched-elbow-import-0.69.0.sc`, saved by the 0.69.0 release with its STEP file: a
    /// quarter elbow (ring radius 10, tube radius 6) with a branch of radius 3 entering it at the
    /// outside of the bend and ending 20 from the bend's axis, the elbow's end circles starting
    /// there too. That release left the torus face out and saved four open faces. Opened, they are
    /// shown as saved; the rebuild reads all five, says the pipe came out differently and keeps it,
    /// and Undo shows the closed solid.
    ///
    /// Its volume is the quarter torus, (π/2)·10·π·6² = 180π² = 1776.52879, and the branch outside
    /// it: over the branch's section a² + b² ≤ 9, the integral of
    /// 20 − √((10 + √(36 − b²))² − (10 + a)²), 223.85025 by a midpoint sum with a = 3 sin α.
    #[test]
    fn a_branched_elbow_imported_by_0_69_0_without_its_torus_says_it_came_out_differently() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/branched-elbow-import-0.69.0.sc");
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        let body = |s: &mut Session| s.execute("inspect.measure", &json!({})).unwrap()["bodies"][0].clone();
        let saved = body(&mut opened);
        assert_eq!((saved["faces"].as_u64(), saved["closed"].as_bool()), (Some(4), Some(false)), "{saved}");
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently"), "{said}");
        assert_eq!(body(&mut opened)["faces"], 4, "kept as saved");
        opened.execute("edit.undo", &json!({})).unwrap();
        let rebuilt = body(&mut opened);
        assert_eq!((rebuilt["faces"].as_u64(), rebuilt["closed"].as_bool()), (Some(5), Some(true)), "{rebuilt}");
        let volume = rebuilt["volume_mm3"].as_f64().unwrap();
        assert!((volume - 2000.37904).abs() < 1e-3, "{volume}");
    }

    /// #31265: `hole-to-split-cut-face-0.62.0.sc`, saved by the 0.62.0 release with its model: a
    /// hole To the point `Stop` on a slanted cut face both halves of a split keep, where the first
    /// half's axis meets a tunnel first. 0.62.0 built it 13 mm deep; this version ends it where the
    /// axis meets the cut face. Opening it beside a window says the body came out differently and
    /// keeps the saved one, instead of showing the 0.62.0 hole until an edit rebuilds it with
    /// nothing said. Holes with a To Object rebuild once (a salt in their fingerprint), so a
    /// file from a build whose kernel result numbers are this one's says so too.
    #[test]
    fn a_hole_to_a_split_cut_face_saved_by_0_62_0_says_it_came_out_differently() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/hole-to-split-cut-face-0.62.0.sc");
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    }

    /// #31414: `pattern-named-body-fillet-0.62.0.sc`, saved by the 0.62.0 release with its model:
    /// `Other` and `Block` touch at `x = 20`, `Blend1` fillets that shared edge with
    /// `body: "Block"`, and `Pattern1` copies `Other`, `Block`, and `Blend1`. 0.62.0 rounded the
    /// copied `Other` (`Body1`) and left the copied `Block` (`Body2`) sharp; this version rounds
    /// `Body2` (`Block`'s copy) and leaves `Body1` sharp. Opening it beside a window shows the
    /// saved bodies at once, says they came out differently and keeps the saved ones, and Undo
    /// shows the rebuilt bodies. The `"pattern-named-body-copies-31414"` salt in `chain_fingerprint`
    /// ensures patterns/mirrors of named-body edits also rebuild when kernel result numbers match.
    #[test]
    fn a_pattern_of_named_body_fillet_saved_by_0_62_0_says_it_came_out_differently() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pattern-named-body-fillet-0.62.0.sc");
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        assert_eq!(opened.model.recomputed, 0, "shown as saved at once");
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");

        let round = 40.0 * (4.0 - std::f64::consts::PI);
        let vol = |s: &Session, name: &str| volumes(s).into_iter().find(|(n, _)| n == name).unwrap().1;
        assert!((vol(&opened, "Body1") - (16000.0 - round)).abs() < 1e-3, "kept 0.62.0 Body1");
        assert!((vol(&opened, "Body2") - 8000.0).abs() < 1e-3, "kept 0.62.0 Body2");

        opened.execute("edit.undo", &json!({})).unwrap();
        assert!((vol(&opened, "Body1") - 16000.0).abs() < 1e-3, "rebuilt Body1");
        assert!((vol(&opened, "Body2") - (8000.0 - round)).abs() < 1e-3, "rebuilt Body2");
    }

    /// #33027: `sketch-face-plane-0.69.0.sc`, rebuilt and saved with its model by the unmodified
    /// 0.69.0 CLI (`run --in old.sc --save`): a disc of radius 100 topped at z=10, a plate over
    /// its edge topped at z=10.1, and a peg 5 high sketched on the disc's top, its face stored as
    /// a point alone, as designs from before face names hold it. The point is 0.001 inside the
    /// rim, on the exact disc, but outside the display triangles by up to the rim's sagitta, so
    /// 0.69.0 found the plate, 0.1 above, nearer and built the peg from z=10.1 to 15.1. The exact
    /// disc is at distance 0, so this version builds it from z=10 to 15. The open shows the saved
    /// peg and says it came out differently. The peg's body is kept as saved while the sketch,
    /// which is not a body, is on the disc at once; Undo shows the rebuilt peg.
    #[test]
    fn a_sketch_on_a_curved_edged_face_saved_by_0_69_0_says_its_plane_moved() {
        use solidcraft_geom::PlaneGeom;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sketch-face-plane-0.69.0.sc");
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        let check = |s: &Session, what: &str, sketch_z: f64, plane: f64| {
            let state = s.model.state();
            let sketch = s.doc.features.iter().find(|f| f.name == "Peg Sketch").unwrap().id;
            let frame = state.sketch(sketch).unwrap().plane;
            assert!((frame.origin.z - sketch_z).abs() < 1e-9 && frame.normal().z > 1.0 - 1e-12, "{what}: {frame:?}");
            let bounds = |name: &str| state.bodies.iter().find(|b| b.name == name).unwrap().body.exact_bounds().unwrap();
            let peg = bounds("Body3");
            assert!((peg.min.z - plane).abs() < 1e-9 && (peg.max.z - plane - 5.0).abs() < 1e-9, "{what}: {peg:?}");
            assert!((bounds("Body1").max.z - 10.0).abs() < 1e-9 && (bounds("Body2").max.z - 10.1).abs() < 1e-9, "{what}");
        };
        check(&opened, "shown as saved at first", 10.1, 10.1);
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
        check(&opened, "kept as saved", 10.0, 10.1);
        opened.execute("edit.undo", &json!({})).unwrap();
        check(&opened, "rebuilt", 10.0, 10.0);
        check(&Session::new((*opened.doc).clone()), "evaluated afresh", 10.0, 10.0);
    }

    /// `slot-tangent-to-bore-0.60.2.sc`, saved by the 0.60.2 release with its model: a block with
    /// a straight bore, a bore at 30 degrees, and a slot `2*r` wide whose sides touch the slanted
    /// bore where it leaves the block's side. 0.60.2 cut the edge between that side and the bore
    /// 0.06 µm short of the face it touches and joined the rest on as a second edge (56 edges, 36
    /// vertices); this version ends it on that face (55, 35). The same shape: the open keeps no
    /// saved model, says nothing came out differently, and a parameter change rebuilds the block.
    #[test]
    fn a_slot_tangent_to_a_bore_saved_by_0_60_2_opens_as_rebuilt() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/slot-tangent-to-bore-0.60.2.sc");
        let mut opened = Session::default();
        let reply = opened.execute("doc.open", &json!({"path": path})).unwrap();
        let said = opened.settle_recheck(true).join(" ");
        assert!(!reply.to_string().contains("came out differently") && !said.contains("came out differently"), "{reply} {said:?}");
        let names: Vec<&str> = opened.doc.features.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Block sketch", "Block", "Straight bore", "Angled bore", "Slot sketch", "Slot"], "{reply}");
        assert!(opened.undo.is_empty(), "nothing to undo");
        let block = volumes(&opened);
        assert_eq!(block.len(), 1);
        assert!((block[0].1 - 1499.382327).abs() < 1e-5, "{block:?}");

        opened.execute("parameters.change", &json!({"name": "w", "expression": "14 mm"})).unwrap();
        let wider = volumes(&opened);
        assert!((wider[0].1 - 1730.541662).abs() < 1e-5, "the block follows w: {wider:?}");
    }

    /// `plate-under-doubled-side-0.70.0.sc`, saved by the 0.70.0 release with its model: a
    /// 40 x 20 rectangle, a second line on its top side from (10, 20), and a circle of radius 4
    /// at (10, 16.000003), with every region extruded 1 mm. 0.70.0 lost the disc's region and
    /// built the plate with a hole; this version builds the whole plate. Opening it beside a window
    /// shows the saved plate at once, says it came out differently, and Undo shows the rebuilt one.
    #[test]
    fn a_circle_touching_a_doubled_side_saved_by_0_70_0_says_it_came_out_differently() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/plate-under-doubled-side-0.70.0.sc");
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        opened.execute("doc.open", &json!({"path": path})).unwrap();
        assert_eq!(opened.model.recomputed, 0, "shown as saved at once");
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
        let plate = |s: &Session| volumes(s).into_iter().find(|(n, _)| n == "Plate").unwrap().1;
        assert!((plate(&opened) - (800.0 - 16.0 * std::f64::consts::PI)).abs() < 1e-3, "kept 0.70.0's: {}", plate(&opened));

        opened.execute("edit.undo", &json!({})).unwrap();
        assert!((plate(&opened) - 800.0).abs() < 1e-3, "rebuilt: {}", plate(&opened));
    }

    /// `plate-beside-a-touch-0.70.0.sc`, saved by the 0.70.0 release with its model: a 6.711 x 2.2
    /// rectangle, a line down from (5.900222482760112, 2.2), a second line on the top side from
    /// (5.89954953470425, 2.2), and a circle of radius 0.3422 touching the side where the first
    /// line starts, with every region extruded 1 mm. By hand: the rectangle less one half of the
    /// disc, which 0.70.0 does not find, 14.7642 - pi x 0.3422^2 / 2 = 14.580258. The rebuild on
    /// open finds the same regions, so nothing is said to come out differently, and 2 mm thick
    /// the plate has twice the volume: no part of it is lost.
    #[test]
    fn a_plate_beside_a_touch_saved_by_0_70_0_keeps_all_its_regions() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/plate-beside-a-touch-0.70.0.sc");
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        let reply = opened.execute("doc.open", &json!({"path": path})).unwrap();
        let said = opened.settle_recheck(true).join(" ");
        assert!(!reply.to_string().contains("came out differently") && !said.contains("came out differently"), "{reply} {said:?}");
        let expected = 6.711 * 2.2 - std::f64::consts::PI * 0.3422 * 0.3422 / 2.0;
        let plate = |s: &Session| volumes(s).iter().map(|(_, volume)| volume).sum::<f64>();
        assert!((plate(&opened) - expected).abs() < 1e-3, "as saved: {}", plate(&opened));

        opened.execute("parameters.change", &json!({"name": "d1", "expression": "2 mm"})).unwrap();
        assert!((plate(&opened) - 2.0 * expected).abs() < 1e-3, "2 mm thick: {}", plate(&opened));
    }

    /// A cone frustum with its axis along Z through `x`, `y = 0`: radius `foot` at `z0`, `top` at
    /// `z0 + h`. The numbers are the design's own, read from its features.
    #[derive(Clone, Copy)]
    struct Frustum {
        x: f64,
        z0: f64,
        h: f64,
        foot: f64,
        top: f64,
    }

    impl Frustum {
        fn of(feature: &Value) -> Frustum {
            let of = |v: &Value| v.as_f64().or_else(|| v.as_str()?.parse().ok()).unwrap();
            Frustum {
                x: of(&feature["base"][0]),
                z0: of(&feature["base"][2]),
                h: of(&feature["height"]),
                foot: of(&feature["radius"]),
                top: of(&feature["top_radius"]),
            }
        }
        fn radius(self, z: f64) -> f64 {
            self.foot + (self.top - self.foot) * (z - self.z0) / self.h
        }
        /// The cosine between the wall's normal and the XY plane.
        fn lean(self) -> f64 {
            let slope = (self.foot - self.top) / self.h;
            1.0 / (1.0 + slope * slope).sqrt()
        }
        /// How far `p` is outside the wall, square to it (negative inside).
        fn off(self, p: solidcraft_values::Vec3) -> f64 {
            (((p.x - self.x) * (p.x - self.x) + p.y * p.y).sqrt() - self.radius(p.z)) * self.lean()
        }
    }

    /// `shown` is `a` less `b`, the same frustum moved along +X, within `tol`: a closed body the
    /// kernel's check passes; every point sampled on its faces and edges within `tol` of the
    /// surface it belongs to, and no further than that outside `a` or inside `b`; nothing of the
    /// true crescent missing where it is thicker than twice `tol`; its volume the integral of the
    /// crescent within `tol` times its area.
    ///
    /// Where the tips end along the walls is not asked. At the angle φ from the tip, seen from the
    /// axis, the walls stand d sin φ × lean apart. That is 2 tol = 2e-6 for d = 0.001 at φ = 0.0022,
    /// which is 0.007 to 0.016 mm along walls of radius 3 to 7.4: a tip that ends anywhere in
    /// that stretch leaves every surface within `tol`.
    fn is_the_crescent(shown: &solidcraft_doc::ModelBody, a: Frustum, b: Frustum, tol: f64, what: &str) {
        use solidcraft_kernel::{Checked, failing_check, measure};
        use solidcraft_values::Vec3;
        let body = &shown.body;
        assert!(shown.is_closed(), "{what}: closed");
        assert_eq!(failing_check(body).unwrap(), Checked::Passed, "{what}");

        // The four surfaces it can have: the two walls and the two end planes.
        let surfaces: [&dyn Fn(Vec3) -> f64; 4] = [&|p| a.off(p), &|p| b.off(p), &|p| p.z - a.z0, &|p| p.z - a.z0 - a.h];
        let allowed = |p: Vec3| a.off(p) <= tol && b.off(p) >= -tol && p.z >= a.z0 - tol && p.z <= a.z0 + a.h + tol;
        let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3)).unwrap();
        let mut met = [false; 4];
        for f in 0..body.face_count() {
            let mut points: Vec<Vec3> = body.face_edge_polylines(f).concat();
            assert!(!points.is_empty(), "{what}: face {f} has edges");
            let edges = points.len();
            // Points all over each drawn triangle, each taken to the face itself.
            for (t, _) in mesh.triangles.iter().zip(&mesh.tri_face).filter(|(_, face)| **face as usize == f) {
                let [p, q, r] = t.map(|i| mesh.positions[i as usize]);
                for i in 0..=6 {
                    for j in 0..=6 - i {
                        let at = p + (q - p) * (f64::from(i) / 6.0) + (r - p) * (f64::from(j) / 6.0);
                        // The foot, and only where it lies in the face to the design's tolerance.
                        let foot = body.point_lies_on_face(f, at, 2e-3).unwrap();
                        points.extend(foot.filter(|p| body.point_lies_on_face(f, *p, tol).unwrap().is_some()));
                    }
                }
            }
            let on: Vec<usize> = (0..4).filter(|s| points.iter().all(|p| surfaces[*s](*p).abs() <= tol)).collect();
            assert_eq!(on.len(), 1, "{what}: face {f} lies on one of the true surfaces: {on:?}");
            assert!(on[0] > 1 || points.len() - edges > 400, "{what}: wall {f} is sampled inside: {}", points.len() - edges);
            met[on[0]] = true;
            for p in points {
                assert!(allowed(p), "{what}: {p} of face {f}: {} outside A, {} outside B", a.off(p), b.off(p));
            }
        }
        assert_eq!(met, [true; 4], "{what}: both walls and both ends");
        for p in body.edge_polylines(1e-3).unwrap().concat() {
            assert!(allowed(p) && surfaces.iter().filter(|s| s(p).abs() <= tol).count() >= 2, "{what}: the edge point {p}");
        }

        // Points midway between the walls, all round and up, those near the tips closest together.
        let d = b.x - a.x;
        let mut asked = 0;
        for k in 1..20 {
            let z = a.z0 + a.h * f64::from(k) / 20.0;
            let r = a.radius(z);
            for n in 0..=60 {
                // From straight across the crescent (0) to within 1e-4 of a tip.
                let back = std::f64::consts::FRAC_PI_2 * 1e-4_f64.det_powf(f64::from(n) / 60.0);
                for side in [1.0, -1.0] {
                    let (sin, cos) = (std::f64::consts::FRAC_PI_2 - back).det_sin_cos();
                    // The other wall along the ray from A's axis.
                    let inner = (r * r - (d * sin) * (d * sin)).sqrt() - d * cos;
                    if (r - inner) * a.lean() <= 2.0 * tol {
                        continue;
                    }
                    let mid = (r + inner) / 2.0;
                    let p = Vec3::new(a.x - mid * cos, side * mid * sin, z);
                    assert!(body.contains(p), "{what}: {p}, inside the crescent, is missing");
                    asked += 1;
                }
            }
        }
        assert!(asked > 1000, "{what}: {asked} points");

        // Two circles of radius r, d apart: the crescent is 2 r² (asin x + x √(1 - x²)), x = d / 2r.
        let crescent = |z: f64| {
            let r = a.radius(z);
            let x = d / (2.0 * r);
            2.0 * r * r * (x.det_asin() + x * (1.0 - x * x).sqrt())
        };
        // Simpson's rule.
        let steps = 200;
        let weight = |i: i32| {
            if i == 0 || i == steps {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            }
        };
        let sum: f64 = (0..=steps).map(|i| weight(i) * crescent(a.z0 + a.h * f64::from(i) / f64::from(steps))).sum();
        let truth = sum * a.h / f64::from(steps) / 3.0;
        let m = measure(body).unwrap();
        assert!((m.volume - truth).abs() <= tol * m.area, "{what}: {} mm³ for {truth}, area {}", m.volume, m.area);
    }

    /// `combine-cut-cones-0.69.0.sc`, saved by the 0.69.0 release with its model: a cone frustum
    /// `A`, less the same frustum `B` moved 0.001 along X. The design opens with `A` alone, the
    /// Combine not said to fail and `B` not said to be left out, and the shape is the true one
    /// within the design's tolerance, as the body shown and, where the open kept the saved one, as
    /// this version's rebuild behind it.
    ///
    /// Test change: main checks the crescent's volume alone, and expects the open to say that `A` came
    /// out differently, for a corner within the body's own tolerance. Here the whole shape is held to
    /// the truth worked out from the two cones, whichever of the two bodies the open keeps. That a
    /// tool used up by a Combine which no longer builds is left out, and comes back with Undo, is
    /// held by `open_saved_model`'s `a_failing_combine_leaves_its_tool_out_where_nothing_else_differs`.
    #[test]
    fn a_hairline_combine_saved_by_0_69_0_builds_again_and_reports_its_moved_corner() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/combine-cut-cones-0.69.0.sc");
        let mut opened = Session::default();
        let reply = opened.execute("doc.open", &json!({"path": path})).unwrap();
        let said = format!("{reply} {}", opened.settle_recheck(true).join(" "));
        assert!(!said.contains("no longer builds") && !said.contains("is left out"), "{said}");
        let design: Value = serde_json::from_str(&opened.doc.to_json()).unwrap();
        let cone = |name: &str| Frustum::of(design["features"].as_array().unwrap().iter().find(|f| f["name"] == name).unwrap());
        let (a, b) = (cone("Cone1"), cone("Cone2"));
        let tol = solidcraft_geom::LINEAR_TOL;
        let only_a = |s: &Session, what: &str| {
            let state = s.model.state();
            assert_eq!(state.bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["A"], "{what}: {said}");
            is_the_crescent(&state.bodies[0], a, b, tol, what);
        };
        only_a(&opened, "as opened");
        if !opened.undo.is_empty() {
            opened.execute("edit.undo", &json!({})).unwrap();
            only_a(&opened, "as rebuilt");
        }
    }

    /// #33627 / PR #33858 review: `step-1e-7-gap-2e-6-join-0.69.0.sc`, saved by the 0.69.0
    /// release with its model: a 60 x 40 x 10 plate with 24 holes exported to STEP at stated
    /// tolerance 1e-7 mm and joined to a 20 x 40 x 10 box sitting 2e-6 mm from its side.
    /// Opening and rebuilding it must find the same single solid (one shell, 30 faces, same
    /// volume) with nothing reported as coming out differently.
    #[test]
    fn a_fine_step_plate_joined_across_2e_6_gap_saved_by_0_69_0_opens_as_the_same_solid() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/step-1e-7-gap-2e-6-join-0.69.0.sc");
        let mut opened = Session::default();
        let reply = opened.execute("doc.open", &json!({"path": path})).unwrap();
        let said = opened.settle_recheck(true).join(" ");
        assert!(!reply.to_string().contains("came out differently") && !said.contains("came out differently"), "{reply} {said:?}");
        assert!(opened.undo.is_empty(), "nothing to undo");
        let measured = opened.execute("inspect.measure", &json!({})).unwrap();
        assert_eq!(measured["body_count"], 1, "{measured}");
        let body = &measured["bodies"][0];
        assert_eq!(body["closed"], true, "{measured}");
        assert_eq!(body["faces"], 30, "{measured}");
        assert_eq!(body["kernel"]["shells"], 1, "{measured}");
        let vol = body["volume_mm3"].as_f64().unwrap();
        assert!((vol - 28984.071852553825).abs() < 1e-3, "volume {vol}: {measured}");
    }

    /// #36777: what a plate with a relieved flange has in common with a slanted tool drawn from the
    /// bend's end is the tool's part in the plate, 340 mm^2 by 2 mm. The bend goes whole. Beside a tear
    /// the sheet kept a sliver of it (689.7655 mm^3), and beside a slot it filled the slot again: such an
    /// intersect is refused, or it comes out right. A slot 2 wide ends 2 mm above the plate's edge and
    /// takes the tool's part there: on the slanted side y = -39 + 0.2 (x - 200), 4 - 0.4 mm^2.
    #[test]
    fn an_intersect_from_a_reliefs_corner_keeps_nothing_beside_the_tool() {
        for (shape, want) in [("tear", 680.0), ("rectangular", 680.0 - 2.0 * 3.6)] {
            let mut s = Session::default();
            s.execute("sheet.manage_rules", &json!({"name":"Sheet","thickness":2,"bend_radius":1,"k_factor":0.44,"active":true})).unwrap();
            s.execute("sketch.create", &json!({"plane":"XY","name":"Plate"})).unwrap();
            s.execute("sketch.line", &json!({"points":[[-250,-39],[250,-39],[250,39],[-250,39],[-250,-39]]})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("sheet.flange", &json!({"type":"base","sketch":"Plate","flip":true,"name":"Base"})).unwrap();
            s.execute("sheet.flange", &json!({"type":"edge","edges":[[0,-39,-2]],"height":12,"position":"material_outside","start_setback":50,"end_setback":50,"bend_relief_shape":shape,"name":"Flange"})).unwrap();
            s.execute("sketch.create", &json!({"plane":"XY","name":"C"})).unwrap();
            s.execute("sketch.line", &json!({"points":[[200,-39],[200,-20.5],[230,-20.5],[210,-37],[200,-39]]})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("solid.extrude", &json!({"sketch":"C","operation":"new","distance":1,"two_sided":true,"distance2":9,"name":"Tool"})).unwrap();
            match s.execute("solid.combine", &json!({"target":"Body1","tools":["Body2"],"operation":"intersect"})) {
                Ok(_) => {
                    let v = s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
                    assert!((v - want).abs() < 1e-3, "{shape}: {v}, not {want}");
                }
                Err(e) => assert!(e.to_string().contains("can't be kept in the sheet yet"), "{shape}: {e}"),
            }
        }
    }

    /// `sheet-slanted-cut-from-tear-0.70.0.sc`, saved by 0.70.0: a 500 x 78 x 2 plate with a flange of
    /// radius 3 beside a tear relief, and a four-sided cut of 555.9424 mm^2 drawn from the slit's corner.
    /// It came out 83.2302 mm^3 too small (#36777). It opens as saved and says that it came out
    /// differently, and Undo shows it rebuilt: the plate and its flange less the cut.
    #[test]
    fn a_slanted_cut_from_a_tear_relief_saved_by_0_70_0_opens_as_saved() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-slanted-cut-from-tear-0.70.0.sc");
        let volume = |s: &mut Session| s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        s.execute("doc.open", &json!({"path": path})).unwrap();
        let saved = volume(&mut s);
        assert!((saved - 85345.27603581661).abs() < 1e-3, "as 0.70.0 saved it: {saved}");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
        s.execute("edit.undo", &json!({})).unwrap();
        let rebuilt = volume(&mut s);
        // The plate to the bend's tangent line and beside the flange, a quarter ring and the wall.
        let (r, t, length) = (3.0, 2.0, 500.0 - 2.0 * 42.37);
        let ring = std::f64::consts::FRAC_PI_4 * ((r + t) * (r + t) - r * r) * length;
        let plate = t * (500.0 * 78.0 - r * length);
        let wall = t * (12.0 - r - t) * length;
        let corners = [[-207.63, -39.0], [-207.63, -21.47], [-237.41, -18.06], [-239.51, -36.39f64]];
        let cut = (0..4).map(|k| corners[k][0] * corners[(k + 1) % 4][1] - corners[(k + 1) % 4][0] * corners[k][1]).sum::<f64>().abs() / 2.0;
        let want = plate + ring + wall - t * cut;
        assert!((rebuilt - want).abs() < 1e-3, "{rebuilt}, not {want}");
    }

    /// #33496 / PR #33586 review: `tear-relief-overhanging-cut-0.69.0.sc`, saved by the 0.69.0
    /// release with its model: a 500 x 78 x 2 sheet-metal plate with a tear-relieved edge flange
    /// and an overhanging 20 mm cut ending on the slit at x = -200 (y in [-45, -29]). Opening and
    /// rebuilding it must keep the same single solid (85913.27412 mm^3) with nothing reported as
    /// coming out differently, and overhanging/partial cuts on the slit must all build.
    #[test]
    fn a_tear_relief_overhanging_cut_saved_by_0_69_0_rebuilds_to_the_same_volume() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tear-relief-overhanging-cut-0.69.0.sc");
        let mut opened = Session::default();
        let reply = opened.execute("doc.open", &json!({"path": path})).unwrap();
        let said = opened.settle_recheck(true).join(" ");
        assert!(!reply.to_string().contains("came out differently") && !said.contains("came out differently"), "{reply} {said:?}");
        assert!(opened.undo.is_empty(), "nothing to undo");
        let measured = opened.execute("inspect.measure", &json!({})).unwrap();
        assert_eq!(measured["body_count"], 1, "{measured}");
        let body = &measured["bodies"][0];
        assert_eq!(body["closed"], true, "{measured}");
        assert_eq!(body["kernel"]["shells"], 1, "{measured}");
        let vol = body["volume_mm3"].as_f64().unwrap();
        assert!((vol - 85913.27412257234).abs() < 1e-4, "volume {vol}: {measured}");

        // Also verify Case B (y in [-40, -20], d = 10 -> 85013.27412) and 1 mm deep cut
        // (y in [-39, -29], d = 1 -> 86413.27412) on the same sheet-metal tear relief.
        for &(label, y0, y1, depth, want_vol) in &[
            ("case_a_y45_d20", -45.0, -29.0, 20.0, 85913.27412257234),
            ("case_b_y40_y20_d10", -40.0, -20.0, 10.0, 85013.27412257234),
            ("partial_d1", -39.0, -29.0, 1.0, 86413.27412257234),
        ] {
            let mut s = Session::default();
            s.execute("sheet.manage_rules", &json!({"name":"Sheet","thickness":2,"bend_radius":1,"k_factor":0.44,"active":true})).unwrap();
            s.execute("sketch.create", &json!({"plane":"XY","name":"Plate"})).unwrap();
            s.execute("sketch.line", &json!({"points":[[-250,-39],[250,-39],[250,39],[-250,39],[-250,-39]]})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("sheet.flange", &json!({"type":"base","sketch":"Plate","flip":true,"name":"Base"})).unwrap();
            s.execute("sheet.flange", &json!({"type":"edge","edges":[[0,-39,-2]],"height":12,"position":"material_outside","start_setback":50,"end_setback":50,"bend_relief_shape":"tear","name":"Flange"})).unwrap();
            s.execute("sketch.create", &json!({"plane":{"face":[0,0,0]},"name":"Notch"})).unwrap();
            s.execute("sketch.line", &json!({"points":[[-250,y1],[-200,y1],[-200,y0],[-250,y0],[-250,y1]]})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("solid.extrude", &json!({"sketch":"Notch","operation":"cut","distance":depth,"direction":"negative","name":"Cut"}))
                .unwrap_or_else(|e| panic!("{label}: extrude failed: {e:?}"));
            let m = s.execute("inspect.measure", &json!({})).unwrap();
            assert_eq!(m["body_count"], 1, "{label}: {m}");
            let v = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
            assert!((v - want_vol).abs() < 1e-4, "{label}: vol {v} vs {want_vol}: {m}");
        }

        // Slanted cuts starting at the slit corner (200, -39) must keep the bend (1 shell,
        // 2 bend cylinders, bend volume ~2513.27 mm^3 intact rather than dropped into 2 shells).
        let slanted_cases: &[(&str, &[[f64; 2]], bool, f64)] = &[
            ("slanted_1_extrude", &[[200.0, -39.0], [200.0, -20.5], [230.0, -20.5], [210.0, -37.0], [200.0, -39.0]], false, 86233.27412257234),
            ("slanted_2_extrude", &[[200.0, -39.0], [200.0, -25.0], [229.9, -25.0], [214.8, -37.0], [200.0, -39.0]], false, 86347.27412257234),
            ("slanted_2_combine", &[[200.0, -39.0], [200.0, -25.0], [229.9, -25.0], [214.8, -37.0], [200.0, -39.0]], true, 86347.27412257234),
            ("slanted_3_combine", &[[200.0, -39.0], [200.0, -25.0], [209.5, -27.0], [200.0, -39.0]], true, 86780.27412257234),
            // A triangle of 59.85 mm^2.
            ("triangle_combine", &[[200.0, -39.0], [200.0, -32.0], [217.1, -32.0], [200.0, -39.0]], true, 86793.57412257234),
        ];
        for &(label, pts, use_combine, exact_vol) in slanted_cases {
            let mut s = Session::default();
            s.execute("sheet.manage_rules", &json!({"name":"Sheet","thickness":2,"bend_radius":1,"k_factor":0.44,"active":true})).unwrap();
            s.execute("sketch.create", &json!({"plane":"XY","name":"Plate"})).unwrap();
            s.execute("sketch.line", &json!({"points":[[-250,-39],[250,-39],[250,39],[-250,39],[-250,-39]]})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("sheet.flange", &json!({"type":"base","sketch":"Plate","flip":true,"name":"Base"})).unwrap();
            s.execute("sheet.flange", &json!({"type":"edge","edges":[[0,-39,-2]],"height":12,"position":"material_outside","start_setback":50,"end_setback":50,"bend_relief_shape":"tear","name":"Flange"})).unwrap();
            s.execute("sketch.create", &json!({"plane":"XY","name":"C"})).unwrap();
            s.execute("sketch.line", &json!({"points": pts})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            if use_combine {
                s.execute("solid.extrude", &json!({"sketch":"C","operation":"new","distance":1,"two_sided":true,"distance2":3,"name":"Tool"}))
                    .unwrap();
                s.execute("solid.combine", &json!({"target":"Body1","tools":["Body2"],"operation":"cut"}))
                    .unwrap_or_else(|e| panic!("{label}: combine failed: {e:?}"));
            } else {
                s.execute("solid.extrude", &json!({"sketch":"C","operation":"cut","distance":5,"direction":"negative","name":"Cut"}))
                    .unwrap_or_else(|e| panic!("{label}: extrude failed: {e:?}"));
            }
            let m = s.execute("inspect.measure", &json!({})).unwrap();
            assert_eq!(m["body_count"], 1, "{label}: {m}");
            let body = &m["bodies"][0];
            assert_eq!(body["closed"], true, "{label}: {m}");
            assert_eq!(body["kernel"]["shells"], 1, "{label}: {m}");
            assert_eq!(body["face_types"]["cylinder"].as_u64(), Some(2), "{label}: bend cylinders lost: {m}");
            let v = body["volume_mm3"].as_f64().unwrap();
            assert!((v - exact_vol).abs() < 1e-3, "{label}: vol {v} vs {exact_vol}: {m}");
        }

        // PR #33586 review (`piece.json`): triangular cut [[200,-39],[200,-30],[258.195,-30]]
        // of thickness 2 (z in [-2, 0]) cuts off the bottom-right corner of the plate (386.63 mm^3),
        // leaving 2 pieces with total volume 86399.91 mm^3 (must not silently drop the corner piece).
        {
            let mut s = Session::default();
            s.execute("sheet.manage_rules", &json!({"name":"Sheet","thickness":2,"bend_radius":1,"k_factor":0.44,"active":true})).unwrap();
            s.execute("sketch.create", &json!({"plane":"XY","name":"Plate"})).unwrap();
            s.execute("sketch.line", &json!({"points":[[-250,-39],[250,-39],[250,39],[-250,39],[-250,-39]]})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("sheet.flange", &json!({"type":"base","sketch":"Plate","flip":true,"name":"Base"})).unwrap();
            s.execute("sheet.flange", &json!({"type":"edge","edges":[[0,-39,-2]],"height":12,"position":"material_outside","start_setback":50,"end_setback":50,"bend_relief_shape":"tear","name":"Flange"})).unwrap();
            s.execute("sketch.create", &json!({"plane":"XY","name":"C"})).unwrap();
            s.execute("sketch.line", &json!({"points":[[200,-39],[200,-30],[258.195,-30],[200,-39]]})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("solid.extrude", &json!({"sketch":"C","distance":2,"start_offset":-2,"operation":"new_body"})).unwrap();
            s.execute("solid.combine", &json!({"target":"Body1","tools":["Body2"],"operation":"cut"}))
                .unwrap_or_else(|e| panic!("piece_corner_cut: combine failed: {e:?}"));
            let m = s.execute("inspect.measure", &json!({})).unwrap();
            let bodies = m["bodies"].as_array().unwrap();
            let total_shells: u64 = bodies.iter().map(|b| b["kernel"]["shells"].as_u64().unwrap_or(0)).sum();
            let total_vol: f64 = bodies.iter().map(|b| b["volume_mm3"].as_f64().unwrap_or(0.0)).sum();
            assert_eq!(total_shells, 2, "piece_corner_cut: expected 2 pieces, got {m}");
            assert!((total_vol - 86399.905276).abs() < 1e-3, "piece_corner_cut: vol {total_vol} != 86399.905276: {m}");
        }
    }
}

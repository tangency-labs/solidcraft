//! Browser commands: renaming bodies, moving a sketch to another plane, and the browser's
//! groups and item order (kept in the design, so they are saved and undone like features).
//!
//! Browser items are keyed per component folder (`bodies`, `sketches`, `construction`): a body
//! by name, a sketch or construction plane by feature id. Expand All / Collapse All return the
//! tree keys the UI opens or closes; they do not change the design.

use std::collections::{BTreeSet, HashSet};

use std::collections::BTreeMap;

use serde_json::{Value, json};

use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::{BodyName, BrowserEntry, FeatureKind, MAX_GROUP_NESTING, PlaneRef};

use super::CommandSpec;
use super::features::{add_feature, check_expr};
use crate::browser_find::{Kind, MAX_PATTERN_CHARS, Pattern};
use crate::params::{bad, bool_, expr, str_};
use crate::schema::browser::{
    BodyRenameParams, BodyRenamed, BrowserFoldParams, BrowserFoldResult, BrowserGroupMade, BrowserGroupParams, BrowserGroupRenamed,
    BrowserMoveParams, BrowserMoved, BrowserOpacityParams, BrowserOpacityResult, BrowserOrderParams, BrowserOrdered, BrowserRenameGroupParams,
    BrowserUngroupParams, BrowserUngrouped, BrowserVisibilityParams, BrowserVisibilityResult, DocumentCertifyGeometryParams,
    DocumentCertifyGeometryResult, DocumentUnitsParams, DocumentUnitsResult, FindParams, FindResult, FlipAxis, FrameFaceParam, HiddenByFolder,
    Isolated, MAX_FOLD_KEY_BYTES, MAX_FOLD_KEYS, OccurrenceEnableParams, OccurrenceEnableResult, OpacityState, PlaneFrame, PlaneSizeParams,
    PlaneSized, RedefineAttachment, RedefineSketchParams, RedefineSketchResult, RenamedBody, RepairDone, RepairFace, RepairHole, RepairLoose,
    RepairParams, RepairResult, RepairSewn, ShowHiddenAtParams, ShownHiddenBody, ViewApplyParams, ViewDeleteParams, ViewDeleted, ViewFrameParams,
    ViewFrameResult, ViewHome, ViewListParams, ViewListResult, ViewRenameParams, ViewRenamed, ViewResetHomeParams, ViewSaveParams, ViewSaved,
    ViewSetHomeParams, VisibilityState,
};
use crate::schema::view_navigation::CameraReply;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const REPAIR_CONTRACT: TypedContract<RepairParams> = TypedContract::new();
const UNITS_CONTRACT: TypedContract<DocumentUnitsParams> = TypedContract::new();
const CERTIFY_CONTRACT: TypedContract<DocumentCertifyGeometryParams> = TypedContract::new();
const FIND_CONTRACT: TypedContract<FindParams> = TypedContract::new();
const RENAME_BODY_CONTRACT: TypedContract<BodyRenameParams> = TypedContract::new();
const GROUP_CONTRACT: TypedContract<BrowserGroupParams> = TypedContract::new();
const UNGROUP_CONTRACT: TypedContract<BrowserUngroupParams> = TypedContract::new();
const RENAME_GROUP_CONTRACT: TypedContract<BrowserRenameGroupParams> = TypedContract::new();
const MOVE_CONTRACT: TypedContract<BrowserMoveParams> = TypedContract::new();
const ORDER_CONTRACT: TypedContract<BrowserOrderParams> = TypedContract::new();
const NAME_ORDER_CONTRACT: TypedContract<crate::schema::browser::BrowserNameOrderParams> = TypedContract::new();
const VISIBILITY_CONTRACT: TypedContract<BrowserVisibilityParams> = TypedContract::new();
const SHOW_HIDDEN_AT_CONTRACT: TypedContract<ShowHiddenAtParams> = TypedContract::new();
const OPACITY_CONTRACT: TypedContract<BrowserOpacityParams> = TypedContract::new();
const SEE_THROUGH_CONTRACT: TypedContract<crate::schema::browser::BrowserSeeThroughParams> = TypedContract::new();
const TOGGLE_CONTRACT: TypedContract<crate::schema::browser::BrowserToggleParams> = TypedContract::new();
const ISOLATE_CONTRACT: TypedContract<crate::schema::browser::BrowserIsolateParams> = TypedContract::new();
const SWAP_CONTRACT: TypedContract<crate::schema::browser::BrowserSwapParams> = TypedContract::new();
const ENABLE_CONTRACT: TypedContract<OccurrenceEnableParams> = TypedContract::new();
const FOLD_CONTRACT: TypedContract<BrowserFoldParams> = TypedContract::new();
const REDEFINE_SKETCH_CONTRACT: TypedContract<RedefineSketchParams> = TypedContract::new();
const VIEW_SAVE_CONTRACT: TypedContract<ViewSaveParams> = TypedContract::new();
const VIEW_RENAME_CONTRACT: TypedContract<ViewRenameParams> = TypedContract::new();
const VIEW_DELETE_CONTRACT: TypedContract<ViewDeleteParams> = TypedContract::new();
const VIEW_LIST_CONTRACT: TypedContract<ViewListParams> = TypedContract::new();
const VIEW_APPLY_CONTRACT: TypedContract<ViewApplyParams> = TypedContract::new();
const VIEW_SET_HOME_CONTRACT: TypedContract<ViewSetHomeParams> = TypedContract::new();
const VIEW_RESET_HOME_CONTRACT: TypedContract<ViewResetHomeParams> = TypedContract::new();
const PLANE_SIZE_CONTRACT: TypedContract<PlaneSizeParams> = TypedContract::new();
const VIEW_FRAME_CONTRACT: TypedContract<ViewFrameParams> = TypedContract::new();

/// A reply as JSON: the commands here build their replies from the types their output schemas
/// describe, so the two can't drift apart.
fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("body.rename", "Rename Body", crate::checked!("body.rename", rename_body))
        .icon("rename")
        .contract(&RENAME_BODY_CONTRACT)
        .output(output_schema_for::<BodyRenamed>)
        .params("body: its name, or bodies: several body names (each in turn gets the first of name, name (2), name (3)… that no other body has), name: the new name (features that use the bodies follow)"),
    // The import and failed operations offer it for a part the modelling kernel refuses.
    CommandSpec::new("body.repair", "Repair Part", crate::checked!("body.repair", repair_body))
        .begins_edit()
        .icon("body")
        .contract(&REPAIR_CONTRACT)
        .output(output_schema_for::<RepairResult>)
        .params(
            "body: its name (a part the modelling kernel refuses, or an open part that should be a solid); gap?: expr (default 0.2 mm, at most 1 mm: free edges that pair up within it are sewn, each sewn edge carrying its own gap as its tolerance); patch_holes?: bool (default false: loops of free edges left are patched, in the plane of the faces around them where those are that plane, else tangent to them, and sewn in; a loose sheet of faces that encloses no volume with its patches is left out and named; otherwise the reply offers the patches); name? → the feature, and repair: what changed face by face (rebuilt and refused faces, sewn gaps, holes with their surface.patch, loose_faces left out with a point and the nearest gap, maybe_voids: the faces of closed shells inside the part kept as solids because it could not be told whether they are voids, solids_made_voids: the faces of solids inside the part that were made voids), faces and largest edge tolerance before and after, closed, modelling, volume. Refused with why when nothing applies",
        ),
    CommandSpec::new("sketch.redefine", "Redefine Sketch Plane", crate::checked!("sketch.redefine", redefine_sketch))
        .icon("plane")
        .contract(&REDEFINE_SKETCH_CONTRACT)
        .output(output_schema_for::<RedefineSketchResult>)
        .params("sketch: id or name; plane?: as sketch.create (omit only to edit the attachment on the current support); attachment?: as sketch.create (omitted keeps it, null clears it); flip?: bool | \"x\" | \"y\" as sketch.create (not on a face; default: when the new plane faces the other way, it is turned so the sketch keeps facing the way it did and stays upright, and the reply's `flip` says about which axis; false keeps the new plane's own side); frame?: as sketch.create; author_path?: exact owner occurrence ids; explicitly rebinds or freezes the plane while preserving geometry and dimension names; a construction plane later in the timeline that the sketch can't use where it is moves the sketch to just after that plane in the same step (note says so), refused with why when the plane uses the sketch or the move breaks a feature; the reply's `failing?`: [{feature, error}] lists features that worked before and fail with the sketch on its new plane"),
    CommandSpec::new("browser.group", "New Group", crate::checked!("browser.group", group))
        .icon("folder")
        .contract(&GROUP_CONTRACT)
        .output(output_schema_for::<BrowserGroupMade>)
        .params("folder?: bodies|sketches|construction|welds|weld_symbols|components (welds and weld_symbols: items are weld ids, component 0); component?: id (default 0); parent?: group id (the new group nests in it, taking its component and folder; at most 8 levels); name?; items?: [keys] (they leave other groups; for `components`, the ids of the components placed in it)"),
    CommandSpec::new("browser.ungroup", "Ungroup", crate::checked!("browser.ungroup", ungroup))
        .icon("folder")
        .contract(&UNGROUP_CONTRACT)
        .output(output_schema_for::<BrowserUngrouped>)
        .params("group: id (its items and child groups go up to the group that holds it, or the folder)"),
    CommandSpec::new("browser.rename_group", "Rename Group", crate::checked!("browser.rename_group", rename_group))
        .icon("rename")
        .contract(&RENAME_GROUP_CONTRACT)
        .output(output_schema_for::<BrowserGroupRenamed>)
        .params("group: id, name"),
    CommandSpec::new("browser.move", "Move Browser Items", crate::checked!("browser.move", move_items))
        .icon("reorder")
        .contract(&MOVE_CONTRACT)
        .output(output_schema_for::<BrowserMoved>)
        .params("folder, component?, items: [keys (strings) and group ids (numbers)]; group?: id (into it; omit for the folder's top level); before?: key or group id (position in it; default the end). A group cannot go into itself or past 8 levels"),
    CommandSpec::new("document.units", "Change Design Units", crate::checked!("document.units", document_units))
        .icon("settings")
        .contract(&UNITS_CONTRACT)
        .output(crate::schema::output_schema_for::<DocumentUnitsResult>)
        .params("units: mm|cm|m|in|ft (display and unit-less parameters; values keep their meaning) → {units, kept, needs_attention?}. needs_attention: the frames of model annotations that the standard going with the new units refuses, in components that have chosen none (annotation.standard); they are kept"),
    CommandSpec::new("document.certify_geometry", "Certify Geometry", crate::checked!("document.certify_geometry", document_certify_geometry))
        .icon("settings")
        .contract(&CERTIFY_CONTRACT)
        .output(crate::schema::output_schema_for::<DocumentCertifyGeometryResult>)
        .params("on: bool (the design's blends, corner patches and offset sheets built with their bounds proved; off, the default, samples them, several times faster)"),
    CommandSpec::new("view.save", "New Named View", crate::checked!("view.save", view_save))
        .icon("camera")
        .contract(&VIEW_SAVE_CONTRACT)
        .output(output_schema_for::<ViewSaved>)
        .params("name?; camera: {target: [x,y,z], yaw, pitch, distance, fov?, roll?, up?: z|y} (replaces a view of the same name). A name view.apply reads as a standard view (front, back, top, bottom, left, right, iso, home or isometric, in any letter case) is warned about: the standard view comes first, so give the saved view a name of its own"),
    CommandSpec::new("view.plane_size", "Resize Plane", crate::checked!("view.plane_size", plane_size))
        .icon("scale")
        .contract(&PLANE_SIZE_CONTRACT)
        .output(output_schema_for::<PlaneSized>)
        .params(
            "plane: construction plane name; extent: [x0, y0, x1, y1] (mm, in the plane's own x and y about its origin) | null (back to a size that follows the zoom). Display only",
        ),
    CommandSpec::new("view.rename", "Rename Named View", crate::checked!("view.rename", view_rename))
        .icon("rename")
        .contract(&VIEW_RENAME_CONTRACT)
        .output(output_schema_for::<ViewRenamed>)
        .params("view: name, name (a new name view.apply reads as a standard view is warned about, as view.save)"),
    CommandSpec::new("view.delete", "Delete Named View", crate::checked!("view.delete", view_delete))
        .icon("delete")
        .contract(&VIEW_DELETE_CONTRACT)
        .output(output_schema_for::<ViewDeleted>)
        .params("view: name"),
    CommandSpec::new("view.set_home", "Set Current View as Home", crate::checked!("view.set_home", view_set_home))
        .icon("home")
        .contract(&VIEW_SET_HOME_CONTRACT)
        .output(output_schema_for::<ViewHome>)
        .params("camera: {target: [x,y,z], yaw, pitch, distance, fov?, roll?, up?: z|y} (Home goes to it, saved with the design; replaces the Home view set before)"),
    CommandSpec::new("view.reset_home", "Reset Home View", crate::checked!("view.reset_home", view_reset_home))
        .icon("home")
        .contract(&VIEW_RESET_HOME_CONTRACT)
        .output(output_schema_for::<ViewHome>)
        .enabled(has_home_view)
        .params("(none) Home frames the model from the iso view again"),
    CommandSpec::new("view.list", "List Named Views", crate::checked!("view.list", view_list))
        .icon("list")
        .noundo()
        .contract(&VIEW_LIST_CONTRACT)
        .output(output_schema_for::<ViewListResult>)
        .doc_only()
        .params(
            "no parameters → views: [{name, target, yaw, pitch, distance, fov, roll, up, frame?}] (mm and radians, as view.save takes a camera), \
             the design's named views in the order of their last save: view.save over a name moves that view to the end",
        ),
    CommandSpec::new("view.apply", "Restore Named View", crate::checked!("view.apply", view_apply))
        .icon("camera")
        .noundo()
        .contract(&VIEW_APPLY_CONTRACT)
        .output(output_schema_for::<CameraReply>)
        .params(
        "view?: front|back|top|bottom|left|right|iso|home (frames the model; these names come first, in any letter case, so a saved view of the same name is not reached) | a named view's name; or camera?: {target: [x,y,z], yaw, pitch, distance, fov?, roll?} (radians, mm, about the frame the camera is in: the design's own FRONT and TOP when it has them, else its up axis; yaw: heading of the line of sight, 0 along +Y (Front), π/2 along +X (Left), π (Back), −π/2 (Right); pitch: the eye's elevation, within ±π/2, π/2 = Top; roll defaults to 0, turns the picture clockwise, must be finite and is clamped to ±π; frame? is the design frame the angles are in, {front, top} or null for none (ui.camera and the view commands always give it, so a camera given back shows the view it was captured at; missing: the design's current frame; anything else is refused); the View angles readout shows these in degrees; up is refused here: the up axis comes from the design settings) | camera?: {eye: [x,y,z], target: [x,y,z], up?: [x,y,z], fov?, roll?} (world mm: looks from eye at target, the screen's up leaning to the world direction up, default +Z; not with yaw, pitch, distance or frame; the reply gives the angles) → camera. The viewport (and the MCP screenshot) moves there. View state: not saved, not an undo step",
    ),
    CommandSpec::new("view.frame", "Set View Orientation", crate::checked!("view.frame", view_frame))
        .icon("camera")
        .contract(&VIEW_FRAME_CONTRACT)
        .output(output_schema_for::<ViewFrameResult>)
        .params(
        "set?: front|top (the principal axis nearest `camera`'s view becomes that face; the other keeps its place when it can), \
         camera: {target, yaw, pitch, distance, fov?, roll?, up?, frame?} (the view, as ui.camera and the view commands give it); or reset?: true (back to the up axis preference). \
         The design's standard views, Home and the orbit follow its FRONT and TOP; geometry doesn't move. Saved with the design, an undo step; \
         the viewport turns to the face that was set → front, top (world axes) or null",
    ),
    CommandSpec::new("browser.name_order", "Sort Placements by Name", crate::checked!("browser.name_order", name_order))
        .icon("reorder")
        .noundo()
        .contract(&NAME_ORDER_CONTRACT)
        .output(output_schema_for::<BrowserOrdered>)
        .params("path: [occurrence ids] ([] for the root), direction: ascending|descending|manual. Sorts each folder separately. Saves the Browser order for this placement only, without an Undo step."),
    CommandSpec::new("browser.order", "Order Browser Items", crate::checked!("browser.order", order))
        .icon("reorder")
        .contract(&ORDER_CONTRACT)
        .output(output_schema_for::<BrowserOrdered>)
        .params("folder: bodies|sketches|construction|components, component?, order: [keys (strings) and top-level group ids (numbers)] (display order; for `components`, the ids of the components placed in it)"),
    CommandSpec::new("browser.show_hidden_at", "Show Hidden Body Under Cursor", crate::checked!("browser.show_hidden_at", show_hidden_at))
        .for_viewing()
        .icon("eye")
        .contract(&SHOW_HIDDEN_AT_CONTRACT)
        .output(output_schema_for::<ShownHiddenBody>)
        .params("origin: [x, y, z] mm, direction: [x, y, z] (a ray in world space; the app casts it under the cursor when the command is started by its key, unbound by default) → {body, point}: shows the nearest hidden body the ray meets, found on its exact faces; pressed again, the next one behind it. Refused when no hidden body is on the ray"),
    CommandSpec::new("browser.visibility", "Show/Hide", crate::checked!("browser.visibility", visibility))
        .for_viewing()
        .icon("eye")
        .contract(&VISIBILITY_CONTRACT)
        .output(output_schema_for::<BrowserVisibilityResult>)
        .params(
        "visible: bool; items?: [sketch id (a number) or name | body name | construction name | joint name | joint origin name | O|X|Y|Z|XY|XZ|YZ] (text is a name first, so a body named 1 is that body; text that names nothing is read as an id); \
         or joints?: [joint id or name | joint origin name | {origin: name}] (glyphs only. A joint takes precedence over a joint origin of the same name); \
         or routes?: [cable route id or name] (their centrelines; their Cable bodies stay as they are); \
         or features?: [feature id or name] (the bodies they made; path?: [occurrence ids] for only that placement's); \
         or folder?: bodies|sketches|construction|origin|joints|routes|all (all of it; showing also shows its browser folders and groups, and `all` takes in the occurrence hides too); \
         or tree_folders?: [browser folder or group key: c0/bodies, o:4/sketches, o:4/origin, c0/g7, c0/joints, o:4/joints (the joints a subassembly owns), c0/routes, c0/canvases, c0/point_clouds, c0/annotations, or one kind in it: c0/annotations/dimensions|frames|datums|notes|welds, or every weld's beads: c0/welds, or one weld's: c0/welds/<weld id> (its symbol: weld.symbol.visibility)] (the folder or group itself: its items keep their own state; component origin items use o:4/origin/XY etc. in items), \
         contents?: bool (with tree_folders of groups, Bodies folders, Sketches folders or the Canvases folder only, such as c0/g7, c0/bodies, o:4/sketches or c0/canvases: also the groups inside them and every item in them, in one step); \
         or paths?: [[occurrence ids]] (exact placements and descendants: hiding and then showing one leaves the bodies hidden one by one below it hidden; showing one that is not hidden itself, or whose bodies are all hidden one by one, shows them), isolate?: bool (with visible:true. With paths or items of bodies: everything else is hidden, other placements as placements. With items that are all sketches, or all construction items: the others in that Browser folder of the component are hidden and nothing else changes. With tree_folders of welds' beads: the other welds' beads are hidden and every part stays); \
         or unisolate?: bool (with visible:true and no target: put back what the isolates since the last unisolate hid, or with none in effect show every body and placement, as folder:bodies does, and every weld's beads; sketches, construction items and joints stay as they are). \
         A sketch a feature uses is not drawn: the sketch of solid.extrude, solid.revolve, solid.cell_grid, solid.living_hinge, sheet.tab or sheet.bead, \
         of solid.hole at sketch points (not single:true), of sheet.flange as a base or contour flange or as its profile, or of sheet.perforate's outline. \
         A hidden component, Sketches folder or group hides every sketch in it, used or not. \
         Otherwise the sketch just before the history marker is drawn anyway, unless it was hidden with items. \
         Showing a used sketch with items keeps it drawn until it is hidden. \
         Saved with the design and undone like any other change (the camera is not). \
         → changed: how many hide or show settings really changed (a body, placement, sketch, construction or origin item, joint, joint origin, cable route, canvas, folder or group already as asked is not counted; not given by an isolate); hidden_by_folder?: [{body, folder}] (bodies asked to show that a hidden browser folder or group still hides; show it with tree_folders)",
    ),
    CommandSpec::new("browser.opacity", "Opacity", crate::checked!("browser.opacity", opacity))
        .icon("style_translucent")
        .contract(&OPACITY_CONTRACT)
        .output(output_schema_for::<BrowserOpacityResult>)
        .params(
        "percent: 0..100 (a whole number; 0 is not drawn, 100 is as the appearance says); bodies?: [body names] and/or paths?: [[occurrence ids]] (exact placements, \
         each with everything in it). How opaque they are drawn in the modelling view: their appearances stay as they are, and renders and exports don't use it. \
         A body's percentage, those of the placements above it and its appearance's opacity multiply. Saved with the design and undone like browser.visibility",
    ),
    CommandSpec::new("browser.see_through", "Toggle See-Through", crate::checked!("browser.see_through", see_through))
        .icon("style_translucent")
        .contract(&SEE_THROUGH_CONTRACT)
        .output(output_schema_for::<BrowserOpacityResult>)
        .params(
        "bodies?: [body names] and/or paths?: [[occurrence ids]]; without either, the selection: the selected components' placements and the selected \
         bodies, also those of the selected faces, edges and vertices (nothing selected is an error). Draws what is opaque of them at 40%, as \
         browser.opacity does; when all of them are see-through already, puts them back to 100%, with the placements above that made them so. \
         → percent: what was set, 40 or 100; changed: how many bodies and placements it was set for",
    ),
    CommandSpec::new("occurrence.enable", "Enable/Disable", crate::checked!("occurrence.enable", enable_occurrences))
        .icon("eye")
        .contract(&ENABLE_CONTRACT)
        .output(output_schema_for::<OccurrenceEnableResult>)
        .params(
            "paths: [[occurrence ids]] (exact placements, each with everything inside it), enabled: bool. A disabled placement is drawn \
         see-through and a click on its faces goes through to an enabled part behind it (on its own it still picks); its edges and \
         vertices stay pickable for sketches and references. It still counts in mass, the bill of materials and joints. Saved with \
         the design and undone like any other change",
        ),
    CommandSpec::new("browser.isolate", "Isolate", crate::checked!("browser.isolate", isolate_selection))
        .for_viewing()
        .icon("body")
        .key("Ctrl+I")
        .contract(&ISOLATE_CONTRACT)
        .output(output_schema_for::<BrowserVisibilityResult>)
        .params(
        "clear?: bool. Without it, hides everything except the selection: the selected components' placements, or else the selected \
         bodies and the bodies of the selected faces, edges and vertices, as browser.visibility with isolate:true; nothing selected is \
         an error. clear:true ends the Isolate in effect instead, as browser.unisolate (the viewport status pill's close)",
    ),
    CommandSpec::new("browser.unisolate", "Exit Isolation", crate::checked!("browser.unisolate", unisolate_all))
        .for_viewing()
        .icon("unisolate")
        .key("Ctrl+Shift+I")
        .contract(&TOGGLE_CONTRACT)
        .output(output_schema_for::<BrowserVisibilityResult>)
        .params("(no parameters) as browser.visibility with visible:true and unisolate:true: puts back what the isolates hid; with nothing isolated it is an error and shows nothing"),
    CommandSpec::new("browser.show_all", "Show All", crate::checked!("browser.show_all", show_all))
        .for_viewing()
        .icon("eye")
        .key("Ctrl+Shift+U")
        .contract(&TOGGLE_CONTRACT)
        .output(output_schema_for::<BrowserVisibilityResult>)
        .params("(no parameters) as browser.visibility with folder:\"all\" and visible:true: as the menus' Show All: every body, placement, sketch, construction item, joint, cable route, folder and group shows, and no Isolate is in effect; origin items hidden one by one show, while the Origin folder keeps its own eye; one undo step"),
    CommandSpec::new("browser.swap_visibility", "Swap Shown and Hidden", crate::checked!("browser.swap_visibility", swap_visibility))
        .for_viewing()
        .icon("eye")
        .key("Ctrl+Shift+B")
        .contract(&SWAP_CONTRACT)
        .output(output_schema_for::<BrowserVisibilityResult>)
        .params(
        "origin_shown?: bool (whether the design's Origin folder shows while the design keeps no choice of its own: the app's Origin \
         preference; default true). Everything Show All would show (bodies, placements, sketches and their copies on other placements, \
         construction geometry, origin items, joints, cable routes) is hidden if it shows now and shown if it is hidden, in one undo step; what \
         shows is judged with its folders and placements. Ends any Isolate. Run again with nothing changed in between, it puts \
         back the view exactly as it was",
    ),
    CommandSpec::new("browser.toggle_bodies", "Show/Hide All Bodies", crate::checked!("browser.toggle_bodies", toggle_bodies))
        .icon("eye")
        .contract(&TOGGLE_CONTRACT)
        .output(output_schema_for::<BrowserVisibilityResult>)
        .params(
        "(no parameters) hides every body that shows, whatever is selected; run again, it shows exactly those bodies and leaves alone the ones that were hidden before or were made since. Showing one of them another way ends that: the next run hides all bodies again. Refused when no body shows and this command hid none. Folders, placements, sketches and an Isolate keep their state. What it hid is remembered while the design is open; the view is saved with the design and undone like browser.visibility",
    ),
    CommandSpec::new("browser.toggle_planes", "Show/Hide Planes", crate::checked!("browser.toggle_planes", toggle_planes))
        .for_viewing()
        .icon("eye")
        .contract(&TOGGLE_CONTRACT)
        .output(output_schema_for::<BrowserVisibilityResult>)
        .params(
        "(no parameters) the origin planes (XY, XZ, YZ) and every construction plane: hidden when any of them shows, shown otherwise; axes, points and sketches keep their state. Saved with the design and undone like browser.visibility",
    ),
    CommandSpec::new("browser.toggle_reference", "Show/Hide Reference Geometry", crate::checked!("browser.toggle_reference", toggle_reference))
        .for_viewing()
        .icon("eye")
        .contract(&TOGGLE_CONTRACT)
        .output(output_schema_for::<BrowserVisibilityResult>)
        .params(
        "(no parameters) all reference geometry: the origin (point, axes, planes), every construction plane, axis and point, and every sketch; hidden when any of it shows, shown otherwise (showing does not show a sketch a feature uses unless it was shown on its own). Bodies and joints keep their state. Saved with the design and undone like browser.visibility",
    ),
    CommandSpec::new("browser.expand_all", "Expand All", crate::checked!("browser.expand_all", expand_all))
        .for_viewing()
        .icon("folder")
        .key("Alt+Shift+E")
        .noundo()
        .contract(&FOLD_CONTRACT)
        .output(output_schema_for::<BrowserFoldResult>)
        .params(
        "path?: [occurrence ids] (that placement and its descendants); component?: id (that component's own folders); \
         folder?: bodies|sketches|construction (that folder and its groups, scoped by path or component); \
         group?: id (that group and its nested subgroups, optionally scoped by path or component); \
         omit all for the whole tree, including folders that start closed (Origin, Named Views, Features). \
         Display only: open/closed rows are not saved in the design and are not an undo step → open, open_by_default, closed_by_default",
    ),
    CommandSpec::new("browser.expand_visible", "Expand All Visible", crate::checked!("browser.expand_visible", expand_visible))
        .for_viewing()
        .icon("folder")
        .noundo()
        .contract(&FOLD_CONTRACT)
        .output(output_schema_for::<BrowserFoldResult>)
        .params(
        "path?: [occurrence ids] (that placement and its descendants); component?: id (that component's own folders); \
         folder?: bodies|sketches|construction (that folder and its groups, scoped by path or component); \
         group?: id (that group and its nested subgroups, optionally scoped by path or component); \
         omit all for the whole tree; expands only visible branches by eye state and collapses hidden rows and non-visibility folders (Document Settings, Named Views, Features). \
         Display only: open/closed rows are not saved in the design and are not an undo step → open, open_by_default, closed_by_default, close",
    ),
    CommandSpec::new("browser.collapse_all", "Collapse All", crate::checked!("browser.collapse_all", collapse_all))
        .for_viewing()
        .icon("folder")
        .key("Alt+Shift+C")
        .noundo()
        .contract(&FOLD_CONTRACT)
        .output(output_schema_for::<BrowserFoldResult>)
        .params(
        "path?: [occurrence ids] (that placement's branch); component?: id; folder?: bodies|sketches|construction; group?: id; \
         omit all for the whole tree: every placement, folder and group at every level. The row it starts from (the design row for the whole tree) stays open, so its first level remains visible. \
         Display only; not an undo step → open, open_by_default, closed_by_default",
    ),
    CommandSpec::new("browser.find", "Search the Browser", crate::checked!("browser.find", find))
        .icon("filter")
        .noundo()
        .contract(&FIND_CONTRACT)
        .output(output_schema_for::<FindResult>)
        .params(
        "text?: what the names hold, ignoring case (with * for any text or ? for any one character it must match the whole name: *:1 ends in :1; at most 256 characters); \
         kinds?: [component|body|sketch|construction|joint|canvas|feature|group] (default every kind; give text, kinds or both) \
         → {found: [{kind, name, key, path, item?}], total, incomplete}: every placement of a component is its own match, path is the placement it is in, \
         item is what select.set takes (a joint, canvas or group has none; its key is its id; a named joint origin is of kind joint, with the key joint-origin:<name> and an item); at most 10000 listed, total counts them all",
    ),
];

const FOLDERS: [&str; 5] = ["bodies", "sketches", "construction", "welds", "weld_symbols"];
const GROUP_FOLDERS: [&str; 6] = ["bodies", "sketches", "construction", "welds", "weld_symbols", "components"];

fn folder_of(p: &Value, cmd: &str) -> Result<String> {
    match str_(p, "folder") {
        Some(f) if GROUP_FOLDERS.contains(&f) => Ok(f.to_string()),
        _ => Err(bad(cmd, "`folder` must be bodies, sketches, construction, welds, weld_symbols or components")),
    }
}

fn check_component_items(s: &Session, component: u64, items: &[BrowserEntry], cmd: &str) -> Result<()> {
    for e in items {
        if let BrowserEntry::Item(k) = e {
            let placed =
                k.parse::<u64>().ok().is_some_and(|o| o.to_string() == *k && s.doc.occurrences.iter().any(|x| x.id == o && x.parent == component));
            if !placed {
                return Err(bad(cmd, "the `components` folder takes the ids of the components placed in it"));
            }
        }
    }
    Ok(())
}

/// `, not 1.5` for a number given, nothing for any other kind of value (a text may be long).
fn given(v: &Value) -> String {
    if v.is_number() { format!(", not {v}") } else { String::new() }
}

fn component_of(s: &Session, p: &Value, cmd: &str) -> Result<u64> {
    // Left out (or null) is the design, 0. A value that is no whole number of 0 or more (-1, 1.5,
    // "3") is refused: it used to be read as 0, so the call changed the design's folders instead.
    let c = match p.get("component") {
        None | Some(Value::Null) => 0,
        Some(v) => v
            .as_u64()
            .ok_or_else(|| bad(cmd, format!("`component` must be a whole number, 0 or more (a component's id; 0 is the design){}", given(v))))?,
    };
    if c != 0 && !s.doc.components.iter().any(|x| x.id == c) {
        return Err(bad(cmd, format!("no component {c}")));
    }
    Ok(c)
}

fn keys(p: &Value, k: &str, cmd: &str) -> Result<Vec<String>> {
    // `items` may name a body by its world name, which grows with its placement path (#32032).
    let cap = if k == "items" { 10_000 } else { 256 };
    let v = match p.get(k) {
        Some(Value::Array(a)) => {
            a.iter().map(|x| x.as_str().map(str::to_string).or_else(|| x.as_u64().map(|n| n.to_string()))).collect::<Option<Vec<_>>>()
        }
        None => Some(Vec::new()),
        _ => None,
    };
    let v = v.ok_or_else(|| bad(cmd, format!("`{k}` must be a list of item keys")))?;
    // Past the 256-character cap only the datum keys go through, each bounded by its own parser:
    // an item's `o:<ids>/origin/<item>`, a folder's `o:<ids>/origin` - deep placements need them.
    let past_cap = |x: &String| x.chars().count() > cap && crate::origins::item(x).is_none() && crate::origins::folder_path(x).is_none();
    if v.len() > 10_000 || v.iter().any(|x| x.is_empty() || past_cap(x)) {
        return Err(bad(cmd, format!("`{k}` has bad keys")));
    }
    Ok(v)
}

fn group_id(s: &Session, p: &Value, cmd: &str) -> Result<ObjectId> {
    let id = p.get("group").and_then(Value::as_u64).map(ObjectId::numbered).ok_or_else(|| bad(cmd, "`group` must be a group id"))?;
    if s.doc.browser_groups.iter().any(|g| g.id == id) { Ok(id) } else { Err(bad(cmd, format!("no group {id}"))) }
}

/// A list of groups (numbers) and items (strings): a number is always a group.
fn entries(p: &Value, k: &str, cmd: &str) -> Result<Vec<BrowserEntry>> {
    let list = match p.get(k) {
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => Some(BrowserEntry::Item(s.clone())),
                _ => x.as_u64().map(|id| BrowserEntry::Group(ObjectId::numbered(id))),
            })
            .collect::<Option<Vec<_>>>(),
        None => Some(Vec::new()),
        _ => None,
    };
    let list = list.ok_or_else(|| bad(cmd, format!("`{k}` must be a list of item keys (strings) and group ids (numbers)")))?;
    if list.len() > 10_000 || list.iter().any(|e| e.as_item().is_some_and(|k| k.is_empty() || k.chars().count() > 256)) {
        return Err(bad(cmd, format!("`{k}` has bad keys")));
    }
    Ok(list)
}

/// A number in a list of items or an order names a group; say so when there is none, as a sketch
/// or plane id passed as a number is the likely mistake (item keys are strings).
fn no_group(cmd: &str, id: ObjectId) -> crate::EngineError {
    bad(cmd, format!("no group {id} (a number is a group id; pass item keys as strings)"))
}

/// The group a command names under `key`, if it names one (`null` or absent: none).
fn optional_group(s: &Session, p: &Value, key: &str, cmd: &str) -> Result<Option<ObjectId>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let id = v.as_u64().map(ObjectId::numbered).ok_or_else(|| bad(cmd, format!("`{key}` must be a group id")))?;
            if s.doc.browser_group(id).is_some() { Ok(Some(id)) } else { Err(no_group(cmd, id)) }
        }
    }
}

/// The list a group's contents (or the folder's top level, `None`) are ordered by.
fn holder_list<'a>(d: &'a mut solidcraft_doc::Document, component: u64, folder: &str, holder: Option<ObjectId>) -> Option<&'a mut Vec<BrowserEntry>> {
    match holder {
        Some(g) => d.browser_groups.iter_mut().find(|x| x.id == g).map(|g| &mut g.items),
        None => Some(d.browser_order.entry(format!("{component}/{folder}")).or_default()),
    }
}

/// Name every group under `holder` in its list, where they are drawn, so a position among them
/// can be found.
fn settle(d: &mut solidcraft_doc::Document, component: u64, folder: &str, holder: Option<ObjectId>) {
    let all = d.ordered_entries(component, folder, holder);
    if let Some(list) = holder_list(d, component, folder, holder) {
        *list = all;
    }
}

/// Take entries out of every list of a component's folder: its groups' and the top level's.
pub(super) fn take_out(d: &mut solidcraft_doc::Document, component: u64, folder: &str, gone: &[BrowserEntry]) {
    for g in d.browser_groups.iter_mut().filter(|g| g.component == component && g.folder == folder) {
        g.items.retain(|e| !gone.contains(e));
    }
    if let Some(list) = d.browser_order.get_mut(&format!("{component}/{folder}")) {
        list.retain(|e| !gone.contains(e));
        if list.is_empty() {
            d.browser_order.remove(&format!("{component}/{folder}"));
        }
    }
}

/// Put the item `key` of a component's folder in the group at `path`, names from the folder's top
/// level down; a group that is not there is made.
pub(super) fn file_in(d: &mut solidcraft_doc::Document, component: u64, folder: &str, path: &[&str], key: &str) -> Result<()> {
    let item = BrowserEntry::item(key);
    take_out(d, component, folder, std::slice::from_ref(&item));
    let mut parent = None;
    for name in path {
        let there = d.browser_groups.iter().find(|g| g.component == component && g.folder == folder && g.parent == parent && g.name == *name);
        let id = match there.map(|g| g.id) {
            Some(id) => id,
            None => {
                let id = d.new_object_id()?;
                let (name, folder) = ((*name).to_string(), folder.to_string());
                d.browser_groups.push(solidcraft_doc::BrowserGroup { id, name, component, folder, parent, items: Vec::new() });
                id
            }
        };
        parent = Some(id);
    }
    if let Some(g) = d.browser_groups.iter_mut().find(|g| Some(g.id) == parent) {
        g.items.push(item);
    }
    Ok(())
}

/// Refuse a key that names nothing in a component's folder: stored, it would show nowhere while
/// the command reports success (#28547). A key the folder's lists already hold stays movable.
fn known_items(s: &Session, component: u64, folder: &str, items: &[BrowserEntry], cmd: &str) -> Result<()> {
    if folder == "components" {
        return check_component_items(s, component, items, cmd);
    }
    let mut known: std::collections::HashSet<String> = match folder {
        "bodies" => s.model.state().bodies.iter().filter(|b| s.doc.model_body_component(b) == component).map(|b| b.name.clone()).collect(),
        // the design's welds, by id: they belong to no component
        "welds" | "weld_symbols" => s.doc.welds.iter().filter(|_| component == 0).map(|w| w.id.to_string()).collect(),
        _ => s
            .doc
            .features
            .iter()
            .filter(|f| f.component == component)
            .filter(|f| if folder == "sketches" { matches!(f.kind, FeatureKind::Sketch { .. }) } else { f.kind.is_construction() })
            .map(|f| f.id.to_string())
            .collect(),
    };
    let grouped = s.doc.browser_groups.iter().filter(|g| g.component == component && g.folder == folder).flat_map(|g| g.item_keys());
    known.extend(grouped.map(str::to_string));
    let ordered = s.doc.browser_order.get(&format!("{component}/{folder}")).into_iter().flatten().filter_map(BrowserEntry::as_item);
    known.extend(ordered.map(str::to_string));
    match items.iter().filter_map(BrowserEntry::as_item).find(|k| !known.contains(*k)) {
        None => Ok(()),
        Some(k) => Err(bad(cmd, format!("component {component} has no `{k}` in its {folder} (pass `component` for an item of another component)"))),
    }
}

fn group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "browser.group";
    let parent = optional_group(s, p, "parent", cmd)?;
    let (mut component, mut folder) = (None, None);
    if let Some(g) = parent.and_then(|g| s.doc.browser_group(g)) {
        // Omitted, they come from the parent; given, they must agree with it.
        if p.get("component").is_some() && component_of(s, p, cmd)? != g.component {
            return Err(bad(cmd, "`parent` belongs to another component"));
        }
        if p.get("folder").is_some() && folder_of(p, cmd)? != g.folder {
            return Err(bad(cmd, "`parent` belongs to another folder"));
        }
        if s.doc.group_level(g.id) >= MAX_GROUP_NESTING {
            return Err(bad(cmd, format!("groups nest at most {MAX_GROUP_NESTING} levels")));
        }
        (component, folder) = (Some(g.component), Some(g.folder.clone()));
    }
    let folder = match folder {
        Some(f) => f,
        None => folder_of(p, cmd)?,
    };
    let component = match component {
        Some(c) => c,
        None => component_of(s, p, cmd)?,
    };
    let items = match entries(p, "items", cmd)?.into_iter().map(|e| e.as_item().map(str::to_string)).collect::<Option<Vec<_>>>() {
        Some(items) => items,
        None => return Err(bad(cmd, "`items` are item keys: move groups with browser.move")),
    };
    let gone: Vec<BrowserEntry> = items.iter().map(|k| BrowserEntry::item(k)).collect();
    known_items(s, component, &folder, &gone, cmd)?;
    let d = s.doc_mut();
    let id = d.new_object_id()?;
    let name = match str_(p, "name").map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) if n.chars().count() <= 128 => n.to_string(),
        Some(_) => return Err(bad(cmd, "`name` is too long")),
        // The number one past the folder's groups, or the first after it no group there has.
        None => {
            let there = || d.browser_groups.iter().filter(|g| g.folder == folder);
            (there().count().saturating_add(1)..)
                .map(|n| format!("Group{n}"))
                .find(|n| there().all(|g| g.name != *n))
                .unwrap_or_else(|| "Group".into())
        }
    };
    take_out(d, component, &folder, &gone);
    let items = gone;
    d.browser_groups.push(solidcraft_doc::BrowserGroup { id, name: name.clone(), component, folder, parent, items });
    reply(cmd, BrowserGroupMade { group: id, name, parent, param_warnings: Vec::new() })
}

/// A group's contents go up to the group that holds it (the folder's top level for a top-level
/// group), in the place the group had; so do its child groups. Its own entry goes.
fn ungroup(s: &mut Session, p: &Value) -> Result<Value> {
    let id = group_id(s, p, "browser.ungroup")?;
    let d = s.doc_mut();
    let Some(g) = d.browser_group(id).cloned() else { return reply("browser.ungroup", BrowserUngrouped { group: id, param_warnings: Vec::new() }) };
    settle(d, g.component, &g.folder, Some(id));
    settle(d, g.component, &g.folder, g.parent);
    let inside = d.browser_group(id).map(|g| g.items.clone()).unwrap_or_default();
    for child in d.browser_groups.iter_mut().filter(|c| c.parent == Some(id)) {
        child.parent = g.parent;
    }
    // The holder's list may name an item of the group already (a folder order set while it was
    // grouped): it comes out once, where the group was.
    if let Some(list) = holder_list(d, g.component, &g.folder, g.parent) {
        list.retain(|e| !inside.contains(e));
    }
    if let Some(list) = holder_list(d, g.component, &g.folder, g.parent)
        && let Some(at) = list.iter().position(|e| *e == BrowserEntry::Group(id))
    {
        list.splice(at..=at, inside);
    }
    take_out(d, g.component, &g.folder, &[BrowserEntry::Group(id)]);
    d.browser_groups.retain(|x| x.id != id);
    reply("browser.ungroup", BrowserUngrouped { group: id, param_warnings: Vec::new() })
}

fn rename_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "browser.rename_group";
    let id = group_id(s, p, cmd)?;
    let name = str_(p, "name")
        .map(str::trim)
        .filter(|n| !n.is_empty() && n.chars().count() <= 128)
        .ok_or_else(|| bad(cmd, "`name` must be 1…128 characters"))?;
    if let Some(g) = s.doc_mut().browser_groups.iter_mut().find(|g| g.id == id) {
        g.name = name.to_string();
    }
    reply(cmd, BrowserGroupRenamed { group: id, name: name.to_string(), param_warnings: Vec::new() })
}

fn move_items(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "browser.move";
    let folder = folder_of(p, cmd)?;
    let component = component_of(s, p, cmd)?;
    let items = entries(p, "items", cmd)?;
    if items.is_empty() {
        return Err(bad(cmd, "`items` must list item keys or group ids"));
    }
    if folder == "components" {
        check_component_items(s, component, &items, cmd)?;
    }
    let to = optional_group(s, p, "group", cmd)?;
    if let Some(g) = to
        && !s.doc.browser_groups.iter().any(|x| x.id == g && x.component == component && x.folder == folder)
    {
        return Err(bad(cmd, "that group is in another folder"));
    }
    let to_level = to.map_or(0, |g| s.doc.group_level(g));
    for e in &items {
        let BrowserEntry::Group(id) = e else { continue };
        let Some(g) = s.doc.browser_group(*id) else { return Err(no_group(cmd, *id)) };
        if g.component != component || g.folder != folder {
            return Err(bad(cmd, format!("group {id} is in another folder")));
        }
        if to.is_some_and(|t| s.doc.group_within(t, *id)) {
            return Err(bad(cmd, format!("group {id} cannot go inside itself")));
        }
        if to_level + s.doc.group_height(*id) > MAX_GROUP_NESTING {
            return Err(bad(cmd, format!("groups nest at most {MAX_GROUP_NESTING} levels")));
        }
    }
    let before = match p.get("before") {
        None | Some(Value::Null) => None,
        Some(Value::String(k)) => Some(BrowserEntry::Item(k.clone())),
        Some(v) => {
            let id = v.as_u64().map(ObjectId::numbered).ok_or_else(|| bad(cmd, "`before` must be an item key or a group id"))?;
            if s.doc.browser_group(id).is_none() {
                return Err(no_group(cmd, id));
            }
            Some(BrowserEntry::Group(id))
        }
    };
    known_items(s, component, &folder, &items, cmd)?;
    let d = s.doc_mut();
    // Where a group list is silent about its child groups, the ones it names come first: name
    // them all, so `before` can be one of them.
    settle(d, component, &folder, to);
    take_out(d, component, &folder, &items);
    for e in &items {
        if let BrowserEntry::Group(id) = e
            && let Some(g) = d.browser_groups.iter_mut().find(|g| g.id == *id)
        {
            g.parent = to;
        }
    }
    if let Some(list) = holder_list(d, component, &folder, to) {
        let at = before.as_ref().and_then(|b| list.iter().position(|e| e == b)).unwrap_or(list.len());
        list.splice(at..at, items.iter().cloned());
    }
    reply(cmd, BrowserMoved { items, group: to, param_warnings: Vec::new() })
}

fn name_order(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "browser.name_order";
    let params: crate::schema::browser::BrowserNameOrderParams = crate::schema::read(cmd, p)?;
    let path = params.path.0;
    if !path.is_empty() {
        s.occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?;
    }
    if !s.visibility.placement_orders.set(path, params.direction) {
        return Err(bad(cmd, "too many Browser order choices"));
    }
    reply(cmd, BrowserOrdered { param_warnings: Vec::new() })
}

fn order(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "browser.order";
    let component = component_of(s, p, cmd)?;
    let components = str_(p, "folder") == Some("components");
    let folder = if components { "components".to_string() } else { folder_of(p, cmd)? };
    let order = entries(p, "order", cmd)?;
    for e in &order {
        match e {
            // Sub-components, by placement id, all of them placed in this component.
            BrowserEntry::Item(k) if components => {
                let placed = k
                    .parse::<u64>()
                    .ok()
                    .is_some_and(|o| o.to_string() == *k && s.doc.occurrences.iter().any(|x| x.id == o && x.parent == component));
                if !placed {
                    return Err(bad(cmd, "the `components` folder is ordered by the ids of the components placed in it"));
                }
            }
            BrowserEntry::Item(_) => {}
            BrowserEntry::Group(id) => match s.doc.browser_group(*id) {
                None => return Err(no_group(cmd, *id)),
                Some(g) if g.component != component || g.folder != folder || g.parent.is_some() => {
                    return Err(bad(cmd, format!("group {id} is not a top-level group of this folder")));
                }
                Some(_) => {}
            },
        }
    }
    let key = format!("{component}/{folder}");
    let d = s.doc_mut();
    if order.is_empty() {
        d.browser_order.remove(&key);
    } else {
        // An item that sits in a group belongs to the group's list only.
        d.browser_order.insert(key, order);
    }
    reply(cmd, BrowserOrdered { param_warnings: Vec::new() })
}

/// A browser item whose visibility can change.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Shown {
    Sketch(u64),
    Body(String),
    /// Origin items and construction geometry, by name.
    Origin(String),
    /// An assembly joint's glyph, by joint id.
    Joint(u64),
    /// A component placement, by occurrence path.
    Occurrence(Vec<u64>),
    /// The triad of a named joint origin.
    JointOrigin(String),
    /// A saved cable route's centreline, by route id.
    Route(u64),
    /// A canvas, by id: its eye is kept in the design, not in `Visibility`.
    Canvas(ObjectId),
}

/// One key of `items`: a number is a feature id, as the Browser sends a sketch's eye; text is a
/// name, as it sends a body's (#26501).
enum ItemKey {
    Id(u64),
    Name(String),
}

impl std::fmt::Display for ItemKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ItemKey::Id(id) => write!(f, "{id}"),
            ItemKey::Name(name) => f.write_str(name),
        }
    }
}

/// `items`, checked as `keys` checks them, each key kept a number or text as it was given.
fn item_keys(p: &Value, cmd: &str) -> Result<Vec<ItemKey>> {
    let texts = keys(p, "items", cmd)?;
    let given = p.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    Ok(texts.into_iter().zip(given).map(|(text, v)| v.as_u64().map_or(ItemKey::Name(text), ItemKey::Id)).collect())
}

/// The item a key names, or `None` when it names none; bodies are looked for in the placed model
/// `world`.
///
/// A number is a feature's id. With no sketch or construction item of that id it is read as text.
///
/// Text is a name, the same rule for showing and for hiding: an exact name wins over a name that
/// only matches it by case, so the body called "Back Lid" is not the sketch called "Back lid"
/// (#6967). Among the exact matches a feature comes first, then a body, then a joint; but a sketch
/// or construction item whose name is also a body's is that body (`shown_feature`). Only then
/// is text that is a number read as a feature's id, so a body named "1" is the body, not the
/// feature whose id is 1 (#26501). With no match yet the key may name a component origin item
/// by its key; else the name is compared without regard to case, as it always was: a feature
/// first, then an origin item. A named joint origin comes last, by its exact name, so a name
/// that meant something else before joint origins could be hidden still means it (#32824);
/// `joints: [{origin: name}]` names the origin whatever else shares its name.
fn shown_item(s: &Session, world: &solidcraft_doc::ModelState, key: &ItemKey) -> Option<Shown> {
    match key {
        ItemKey::Id(id) => s.doc.feature(*id).and_then(feature_item).or_else(|| shown_named(s, world, &id.to_string())),
        ItemKey::Name(name) => shown_named(s, world, name).or_else(|| shown_joint_origin(s, name)),
    }
}

fn shown_joint_origin(s: &Session, name: &str) -> Option<Shown> {
    s.doc.assembly.origins.iter().find(|o| o.name == name).map(|o| Shown::JointOrigin(o.name.clone()))
}

/// Plain text still names a joint first. Use an explicit origin when names coincide.
fn shown_joint(s: &Session, target: &Value, cmd: &str) -> Result<Shown> {
    if let Some(name) = crate::schema::browser::ShownJoints::origin(target) {
        return shown_joint_origin(s, name).ok_or_else(|| bad(cmd, format!("no joint origin `{name}`")));
    }
    if let Some(key) = target.as_str() {
        return super::joints::joint_id_by_text(s, key, cmd)?
            .map(Shown::Joint)
            .or_else(|| shown_joint_origin(s, key))
            .ok_or_else(|| bad(cmd, format!("no joint or joint origin `{key}`")));
    }
    if !target.is_number() {
        return Err(bad(cmd, "give a joint id or name, or a named joint origin as {origin: name}"));
    }
    super::joints::joint_id(s, Some(target), cmd).map(Shown::Joint)
}

fn joint_items(s: &Session) -> impl Iterator<Item = Shown> + '_ {
    let a = &s.doc.assembly;
    a.joints.iter().map(|j| Shown::Joint(j.id)).chain(a.origins.iter().map(|o| Shown::JointOrigin(o.name.clone())))
}

/// The item a name names, by the rule `shown_item` gives for text.
fn shown_named(s: &Session, world: &solidcraft_doc::ModelState, key: &str) -> Option<Shown> {
    shown_item_exact(s, world, key)
        .or_else(|| key.parse::<u64>().ok().and_then(|id| s.doc.feature(id)).and_then(|f| shown_feature(world, f, key)))
        .or_else(|| s.origin_geometry(key).map(|_| Shown::Origin(key.to_string())))
        .or_else(|| shown_item_ignore_case(s, world, key))
}

/// The item a key names exactly: a feature, a body or a joint whose name is the key itself.
fn shown_item_exact(s: &Session, world: &solidcraft_doc::ModelState, key: &str) -> Option<Shown> {
    if let Some(shown) = s.doc.features.iter().find(|f| f.name == key).and_then(|f| shown_feature(world, f, key)) {
        return Some(shown);
    }
    if world.bodies.iter().any(|b| b.name == key) {
        return Some(Shown::Body(key.to_string()));
    }
    s.doc.assembly.joints.iter().find(|j| j.name == key).map(|j| Shown::Joint(j.id))
}

/// The item a key names when nothing matches it exactly: the name is compared without regard to
/// case, as it always was.
fn shown_item_ignore_case(s: &Session, world: &solidcraft_doc::ModelState, key: &str) -> Option<Shown> {
    if let Some(shown) = s.doc.find_feature(key).and_then(|f| shown_feature(world, f, key)) {
        return Some(shown);
    }
    crate::origins::ITEMS.iter().find(|o| o.eq_ignore_ascii_case(key)).map(|o| Shown::Origin(o.to_string()))
}

/// The item a feature is: a sketch, or construction geometry by name. A feature that is neither
/// (an extrude, a fillet) is not an item of its own, and the key goes on to the next kind. A
/// sketch or construction item that shares its name with a body, named by text, is the body's
/// (#7206, #28152); its feature id names the item itself.
fn shown_feature(world: &solidcraft_doc::ModelState, f: &solidcraft_doc::Feature, key: &str) -> Option<Shown> {
    // A sketch or construction item with exactly a body's name, a sketch named after the body it
    // makes (#7206): the name is the body's. The browser names these by id and a body only by
    // its name, so the body could not be reached otherwise.
    let shares = matches!(f.kind, FeatureKind::Sketch { .. }) || f.kind.is_construction();
    if shares && f.name == key && world.bodies.iter().any(|b| b.name == key) {
        return Some(Shown::Body(key.to_string()));
    }
    feature_item(f)
}

/// The item a feature is in itself: a sketch, or construction geometry by name; none for other
/// features.
fn feature_item(f: &solidcraft_doc::Feature) -> Option<Shown> {
    if matches!(f.kind, FeatureKind::Sketch { .. }) {
        return Some(Shown::Sketch(f.id));
    }
    f.kind.is_construction().then(|| Shown::Origin(f.name.clone()))
}

fn find(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "browser.find";
    let pattern = find_text(p.get("text")).map_err(|e| bad(cmd, e))?;
    let kinds = find_kinds(p.get("kinds")).map_err(|e| bad(cmd, e))?;
    if pattern.is_none() && kinds.is_empty() {
        return Err(bad(cmd, "give `text` (not blank), `kinds` or both"));
    }
    reply(cmd, FindResult { search: crate::browser_find::find(s, pattern.as_ref(), &kinds), param_warnings: Vec::new() })
}

/// `browser.find`'s `text`: none when absent, `null` or blank; the handler's message otherwise.
pub(crate) fn find_text(v: Option<&Value>) -> std::result::Result<Option<Pattern>, String> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if text.chars().count() > MAX_PATTERN_CHARS => Err(format!("`text` is longer than {MAX_PATTERN_CHARS} characters")),
        Some(Value::String(text)) => Ok(Pattern::new(text)),
        Some(_) => Err("`text` must be a string".into()),
    }
}

/// `browser.find`'s `kinds`: none when absent or `null`; the handler's message otherwise.
pub(crate) fn find_kinds(v: Option<&Value>) -> std::result::Result<Vec<Kind>, String> {
    match v {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) if a.len() <= Kind::ALL.len() => a
            .iter()
            .map(|k| k.as_str().and_then(Kind::from_id))
            .collect::<Option<Vec<Kind>>>()
            .ok_or_else(|| "`kinds` takes component, body, sketch, construction, joint, canvas, feature, group, weld and weld_symbol".into()),
        Some(_) => Err(format!(
            "`kinds` must list at most {} of component, body, sketch, construction, joint, canvas, feature, group, weld and weld_symbol",
            Kind::ALL.len()
        )),
    }
}

/// The kinds of annotation the Annotations folder's type filter hides one at a time.
pub(crate) const ANNOTATION_KINDS: [&str; 5] = ["dimensions", "frames", "datums", "notes", "welds"];

/// A browser folder or group key (`Visibility::hidden_folders`): `c0` or `o:<ids>`, then
/// `/bodies`, `/sketches`, `/construction`, `/joints`, `/canvases`, `/origin` or `/g<group id>`; or `c<id>/annotations`,
/// and one kind in it: `c<id>/annotations/dimensions`, `/frames`, `/datums` or `/notes`; or
/// `c0/welds`, every weld's beads, and `c0/welds/<weld id>`, one weld's.
pub(crate) fn tree_folder_key(k: &str) -> bool {
    if crate::origins::folder_path(k).is_some() || k == Session::WELDS_FOLDER {
        return true;
    }
    // A component's Annotations folder (RFC 0025) belongs to the component, wherever it is placed;
    // its type filter hides one kind of annotation at a time.
    let mut parts = k.split('/');
    let component = parts.next().and_then(|c| c.strip_prefix('c')).is_some_and(|id| id.parse::<u64>().is_ok());
    if component && parts.next() == Some("annotations") {
        let kind = parts.next();
        return k.len() <= 2048 && parts.next().is_none() && kind.is_none_or(|kind| ANNOTATION_KINDS.contains(&kind));
    }
    if let Some(weld) = k.strip_prefix("c0/welds/") {
        return weld.parse::<u64>().is_ok();
    }
    let Some((scope, last)) = k.rsplit_once('/') else { return false };
    let scope_ok =
        scope == "c0" || scope.strip_prefix("o:").is_some_and(|ids| ids.split('/').count() <= 64 && ids.split('/').all(|i| i.parse::<u64>().is_ok()));
    let last_ok = FOLDERS.contains(&last)
        || ["joints", "routes", "canvases", "point_clouds"].contains(&last)
        || last.strip_prefix('g').is_some_and(|g| g.parse::<u64>().is_ok());
    k.len() <= 2048 && scope_ok && last_ok
}

/// Isolate bodies (#7896): the picked bodies stay, and so do the placements that hold them, down
/// to their own; those placements' other bodies and the root's other bodies are hidden one by
/// one, and every other placement is hidden as a placement, so its Browser row shows it is off and
/// its eye brings it back.
fn isolate_bodies(s: &mut Session, p: &Value, visible: bool) -> Result<Value> {
    let cmd = "browser.visibility";
    if !visible {
        return Err(bad(cmd, "isolate requires visible:true"));
    }
    if ["folder", "features", "joints", "routes"].iter().any(|k| p.get(*k).is_some()) {
        return Err(bad(cmd, "isolate takes `paths` or `items` (bodies, sketches or construction items)"));
    }
    let keys = item_keys(p, cmd)?;
    if keys.is_empty() {
        return Err(bad(cmd, "isolate needs `paths` or `items` (bodies, sketches or construction items)"));
    }
    let world = s.world_state()?;
    if let Some((folder, features)) = isolated_features(s, &world, &keys) {
        return isolate_features(s, folder, &features);
    }
    let keep: Vec<String> = keys
        .iter()
        .map(|k| match shown_item(s, &world, k) {
            Some(Shown::Body(name)) => Ok(name),
            _ => Err(bad(cmd, format!("no body `{k}`"))),
        })
        .collect::<Result<_>>()?;
    let mut hidden_bodies: Vec<String> =
        s.model.state().bodies.iter().filter(|b| s.doc.model_body_component(b) == 0 && !keep.contains(&b.name)).map(|b| b.name.clone()).collect();
    let mut hidden = Vec::new();
    let mut stack = vec![Vec::<u64>::new()];
    let mut count = 0;
    while let Some(parent) = stack.pop() {
        for child in s.occurrence_children(&parent)? {
            count += 1;
            if count > 100_000 {
                return Err(bad(cmd, "isolate exceeds 100000 placements"));
            }
            if s.occurrence_bodies_shared(&child.path, true)?.iter().any(|b| keep.contains(b)) {
                hidden_bodies.extend(child.bodies.into_iter().map(|b| b.world).filter(|b| !keep.contains(b)));
                stack.push(child.path);
            } else {
                hidden.push(child.path);
            }
        }
    }
    // A hidden Bodies folder or group a picked body is in would keep it hidden: those show
    // again. Their other bodies are hidden one by one above, as the root's are.
    let shown_folders = folders_holding(s, &keep);
    // Kept only now, once nothing above can fail, for Unisolate.
    remember_before_isolate(s);
    s.visibility.hidden_folders.retain(|k| !shown_folders.contains(k));
    s.visibility.hidden_occurrences = hidden;
    s.visibility.hidden_bodies = hidden_bodies;
    s.refresh_display();
    let visibility = VisibilityState::from(&s.visibility);
    reply(
        cmd,
        BrowserVisibilityResult {
            visible: true,
            changed: None,
            isolated: Some(Isolated::Named(keep)),
            hidden_by_folder: Vec::new(),
            visibility,
            param_warnings: Vec::new(),
        },
    )
}

/// The Browser folder and the feature ids of the sketches, or of the construction items, that an
/// Isolate names; `None` when they are not all of one of these two kinds.
fn isolated_features(s: &Session, world: &solidcraft_doc::ModelState, keys: &[ItemKey]) -> Option<(&'static str, Vec<u64>)> {
    let found: Vec<(&'static str, u64)> = keys
        .iter()
        .map(|key| match (shown_item(s, world, key)?, key) {
            (Shown::Sketch(id), _) => Some(("sketches", id)),
            (Shown::Origin(name), ItemKey::Id(id)) if s.doc.feature(*id).is_some_and(|f| f.name == name) => Some(("construction", *id)),
            (Shown::Origin(name), _) => s.doc.features.iter().find(|f| f.kind.is_construction() && f.name == name).map(|f| ("construction", f.id)),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let folder = found.first()?.0;
    found.iter().all(|(of, _)| *of == folder).then(|| (folder, found.into_iter().map(|(_, id)| id).collect()))
}

/// Isolate sketches or construction items (#17864): the picked ones are shown, and the others of
/// the same Browser folder, those of the same component, are hidden with their own eyes. Bodies,
/// placements and the other folders stay as they are, so this is no Isolate for Unisolate to end.
fn isolate_features(s: &mut Session, folder: &'static str, keep: &[u64]) -> Result<Value> {
    let sketches = folder == "sketches";
    let components: BTreeSet<u64> = keep.iter().filter_map(|id| s.doc.feature(*id)).map(|f| f.component).collect();
    let kept: Vec<&solidcraft_doc::Feature> = keep.iter().filter_map(|id| s.doc.feature(*id)).collect();
    let mut shown_folders = BTreeSet::new();
    for f in &kept {
        folders_holding_item(s, &Session::folder_scope(&s.feature_path(f.component)), f.component, folder, &f.id.to_string(), &mut shown_folders);
    }
    let names: Vec<String> = kept.iter().map(|f| f.name.clone()).collect();
    let others = s.doc.features.iter().filter(|f| components.contains(&f.component) && !keep.contains(&f.id));
    // A sketch a feature uses is not drawn anyway: hiding it too would keep it hidden once that
    // feature is gone. Construction items are hidden by name, so one of a kept name stays.
    let others: Vec<Shown> = others
        .filter_map(feature_item)
        .filter(|item| match item {
            Shown::Sketch(id) => sketches && crate::view::sketch_drawn_unless_hidden(s, *id),
            Shown::Origin(name) => !sketches && !names.contains(name),
            _ => false,
        })
        .collect();
    let items: Vec<Shown> =
        if sketches { keep.iter().map(|id| Shown::Sketch(*id)).collect() } else { names.iter().cloned().map(Shown::Origin).collect() };
    s.visibility.hidden_folders.retain(|k| !shown_folders.contains(k));
    set_items_visible(s, &others, false);
    set_items_visible(s, &items, true);
    s.refresh_display();
    let visibility = VisibilityState::from(&s.visibility);
    reply(
        "browser.visibility",
        BrowserVisibilityResult {
            visible: true,
            changed: None,
            isolated: Some(if sketches { Isolated::Sketches(keep.to_vec()) } else { Isolated::Named(names) }),
            hidden_by_folder: Vec::new(),
            visibility,
            param_warnings: Vec::new(),
        },
    )
}

/// Adds the tree keys of the Browser folder `folder` under `scope` and of the groups in it, inner
/// and outer, that hold `item` of `component`.
fn folders_holding_item(s: &Session, scope: &str, component: u64, folder: &str, item: &str, keys: &mut BTreeSet<String>) {
    keys.insert(format!("{scope}/{folder}"));
    for g in s.doc.browser_groups.iter().filter(|g| g.component == component && g.folder == folder && g.has_item(item)) {
        for id in std::iter::successors(Some(g.id), |id| s.doc.browser_group(*id).and_then(|g| g.parent)).take(solidcraft_doc::MAX_GROUP_NESTING + 1)
        {
            keys.insert(format!("{scope}/g{id}"));
        }
    }
}

/// Tree keys of every `"components"` browser group (and its ancestor groups) holding any
/// occurrence along `path`.
fn component_groups_holding_path(s: &Session, path: &[u64], keys: &mut BTreeSet<String>) {
    if s.visibility.hidden_folders.is_empty() || !s.doc.browser_groups.iter().any(|g| g.folder == "components") {
        return;
    }
    for (depth, &occ_id) in path.iter().enumerate() {
        let Some(parent_comp) = s.doc.occurrences.iter().find(|o| o.id == occ_id).map(|o| o.parent) else { continue };
        let Some(parent_path) = path.get(..depth) else { continue };
        let scope = Session::folder_scope(parent_path);
        let item = occ_id.to_string();
        for g in s.doc.browser_groups.iter().filter(|g| g.component == parent_comp && g.folder == "components" && g.has_item(&item)) {
            for id in
                std::iter::successors(Some(g.id), |id| s.doc.browser_group(*id).and_then(|g| g.parent)).take(solidcraft_doc::MAX_GROUP_NESTING + 1)
            {
                keys.insert(format!("{scope}/g{id}"));
            }
        }
    }
}

/// The tree keys of the Bodies folders and groups (and any component groups along the placement's
/// path, with the groups they are in) that hold the bodies named `world` in some placement.
fn folders_holding(s: &Session, world: &[String]) -> std::collections::BTreeSet<String> {
    let mut keys = std::collections::BTreeSet::new();
    if s.visibility.hidden_folders.is_empty() {
        return keys;
    }
    let st = s.model.state();
    let names = solidcraft_doc::WorldNames::new(&s.doc, &st);
    // Each body's component, found once rather than once per placement.
    let owned: Vec<(u64, &str)> = s.doc.model_body_components(&st).into_iter().zip(st.bodies.iter().map(|b| b.name.as_str())).collect();
    for (component, path, _) in s.doc.placements() {
        let scope = Session::folder_scope(&path);
        for b in owned.iter().filter(|(c, _)| *c == component).map(|(_, name)| *name) {
            if !world.contains(&names.name(b, component, &path)) {
                continue;
            }
            folders_holding_item(s, &scope, component, "bodies", b, &mut keys);
            component_groups_holding_path(s, &path, &mut keys);
        }
    }
    keys
}

/// Unisolate: puts back what the Isolates since the last Unisolate hid, and leaves alone what was
/// changed since (locks, sketches, dimensions). With no Isolate in effect, shows every body and
/// placement (`folder: bodies`), and nothing else (#22707).
/// Keeps what an Isolate is about to change, with the bodies on screen now, unless an earlier
/// Isolate is still in effect (#8120).
fn remember_before_isolate(s: &mut Session) {
    // (welds alone isolated so far: the parts are kept as they are only now)
    let welds = s.visibility.before_isolate.take_if(|before| before.only_welds);
    if s.visibility.before_isolate.is_some() {
        return;
    }
    let shown =
        s.world_state().map(|world| world.bodies.iter().filter(|b| s.body_visible(&b.name)).map(|b| b.name.clone()).collect()).unwrap_or_default();
    s.visibility.remember_before_isolate();
    if let Some(before) = s.visibility.before_isolate.as_mut() {
        before.shown_bodies = shown;
        if let Some(welds) = welds {
            (before.hidden_folders, before.hidden_welds) = (welds.hidden_folders, welds.hidden_welds);
            before.welds_folder_hidden = welds.welds_folder_hidden;
        }
    }
}

/// Isolate welds (#24180 W64): the beads named by `keep` (`c0/welds/<weld id>`) stay, shown where they were
/// hidden, and every other weld's are hidden. Parts and weld symbols stay as they are, and so do the bodies made
/// from a weld, which show and hide by their own rows.
fn isolate_welds(s: &mut Session, keep: Vec<String>) -> Result<Value> {
    let cmd = "browser.visibility";
    let converted = s.converted_welds();
    let beads: Vec<String> = s.doc.welds.iter().filter(|w| !converted.contains(&w.id)).map(|w| Session::weld_bead_key(w.id)).collect();
    if let Some(key) = keep.iter().find(|key| !beads.contains(key)) {
        return Err(bad(cmd, format!("no weld's beads are `{key}`: isolate takes `tree_folders` of welds only, `c0/welds/<weld id>`")));
    }
    let folder_hidden = s.welds_folder_hidden();
    let v = &mut s.visibility;
    if v.before_isolate.is_none() {
        v.remember_before_isolate();
        if let Some(before) = v.before_isolate.as_mut() {
            before.only_welds = true;
        }
    }
    v.hidden_folders.retain(|key| !keep.contains(key));
    let hide: Vec<String> = beads.into_iter().filter(|key| !keep.contains(key) && !v.hidden_folders.contains(key)).collect();
    v.hidden_folders.extend(hide.iter().cloned());
    if let Some(before) = v.before_isolate.as_mut() {
        before.hidden_welds.extend(hide);
        before.welds_folder_hidden |= folder_hidden;
    }
    // (the whole folder's eye closed would keep them hidden)
    s.set_welds_folder_hidden(false);
    s.refresh_display();
    let visibility = VisibilityState::from(&s.visibility);
    reply(
        cmd,
        BrowserVisibilityResult {
            visible: true,
            changed: None,
            isolated: Some(Isolated::Welds(keep)),
            hidden_by_folder: Vec::new(),
            visibility,
            param_warnings: Vec::new(),
        },
    )
}

/// `occurrence.enable`: turn exact placements on or off. Every path is checked before anything
/// changes.
fn enable_occurrences(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "occurrence.enable";
    let enabled = bool_(p, "enabled").ok_or_else(|| bad(cmd, "`enabled` must be true or false"))?;
    let paths = p
        .get("paths")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty() && a.len() <= 10_000)
        .ok_or_else(|| bad(cmd, "paths must list 1..10000 occurrence paths"))?;
    let paths: Vec<Vec<u64>> = paths
        .iter()
        .map(|value| {
            let path = value
                .as_array()
                .filter(|a| !a.is_empty() && a.len() <= 64)
                .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
                .ok_or_else(|| bad(cmd, "each path must list 1..64 occurrence ids"))?;
            s.occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?;
            Ok(path)
        })
        .collect::<Result<_>>()?;
    let mut changed = 0;
    for path in &paths {
        // A placement already as asked keeps its place in the list: no reorder, so no undo step.
        if s.occurrence_disabled(path) != enabled {
            continue;
        }
        changed += 1;
        if enabled {
            s.visibility.disabled_occurrences.retain(|p| p != path);
        } else {
            s.visibility.disabled_occurrences.push(path.clone());
        }
    }
    s.refresh_display();
    reply(
        cmd,
        OccurrenceEnableResult { enabled, changed, disabled_occurrences: s.visibility.disabled_occurrences.clone(), param_warnings: Vec::new() },
    )
}

/// `browser.isolate`: Isolate on the selection, for its key (#3504): placements when components
/// are selected, else the bodies the selection names.
fn isolate_selection(s: &mut Session, p: &Value) -> Result<Value> {
    if flag(p, "clear", "browser.isolate")? {
        return unisolate_all(s, &json!({}));
    }
    // Select All's whole-body scope counts as its bodies.
    let selection = s.selected_items()?;
    let paths: Vec<Vec<u64>> =
        selection.iter().filter_map(|item| if let crate::Sel::Occurrence { path } = item { Some(path.clone()) } else { None }).collect();
    if !paths.is_empty() {
        return visibility(s, &json!({"visible": true, "paths": paths, "isolate": true}));
    }
    let mut bodies: Vec<String> = Vec::new();
    for name in selection.iter().filter_map(crate::Sel::body_name) {
        if !bodies.iter().any(|b| b == name) {
            bodies.push(name.to_owned());
        }
    }
    if bodies.is_empty() {
        return Err(bad("browser.isolate", "select a body or component to isolate"));
    }
    visibility(s, &json!({"visible": true, "items": bodies, "isolate": true}))
}

/// `browser.unisolate`: Unisolate, for its key (#3504). With no Isolate in effect it refuses and
/// changes nothing; it never falls back to showing everything, as `unisolate: true` does.
fn unisolate_all(s: &mut Session, _p: &Value) -> Result<Value> {
    if s.visibility.before_isolate.is_none() {
        return Err(bad("browser.unisolate", "nothing is isolated"));
    }
    visibility(s, &json!({"visible": true, "unisolate": true}))
}

/// `browser.show_all`: Show All, for its key.
fn show_all(s: &mut Session, _p: &Value) -> Result<Value> {
    visibility(s, &json!({"folder": "all", "visible": true}))
}

/// The view before a `browser.swap_visibility` and the one it left, with the design it was
/// worked out on, so that a second swap with nothing changed in between puts back the first
/// exactly: its hidden folders, placements and Isolate, which a swap works out again item by item.
#[derive(Debug)]
pub(crate) struct SwapMemory {
    doc: std::sync::Arc<solidcraft_doc::Document>,
    before: solidcraft_doc::Visibility,
    after: solidcraft_doc::Visibility,
    /// The sketches open for editing then: a swap leaves an open sketch as it is, so opening or
    /// closing one in between makes the next swap work the view out again.
    open: [Option<u64>; 2],
}

/// Something a swap shows or hides, at the placement it is drawn at (empty for the design).
enum Swapped {
    Body(String),
    Sketch(u64),
    Construction(String),
}

/// `browser.swap_visibility`: Swap Shown and Hidden. Everything Show All covers ends in the
/// other state from the one it is seen in now: a body in a hidden placement or folder counts as
/// hidden, so it is shown. The new view hides a placement whole where everything drawn in it is
/// to be hidden, and items one by one elsewhere; the only folders it hides are a placement's
/// Sketches folder, for sketch copies there to hide while another copy of the sketch shows.
fn swap_visibility(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "browser.swap_visibility";
    let origin_preference = match p.get("origin_shown") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(shown)) => *shown,
        Some(_) => return Err(bad(cmd, "`origin_shown` must be true or false")),
    };
    if let Some(memory) = s.swap_memory.take()
        && memory.after == s.visibility
        && memory.open == [s.active_sketch, s.feature_edit_sketch]
        && (std::sync::Arc::ptr_eq(&memory.doc, &s.doc) || *memory.doc == *s.doc)
    {
        let SwapMemory { before, .. } = *memory;
        s.visibility = before;
        s.refresh_display();
        let visibility = VisibilityState::from(&s.visibility);
        return reply(
            cmd,
            BrowserVisibilityResult {
                visible: true,
                changed: None,
                isolated: None,
                hidden_by_folder: Vec::new(),
                visibility,
                param_warnings: Vec::new(),
            },
        );
    }
    let before = s.visibility.clone();

    // What shows now, each at the placement it is drawn at, worked out in full before anything
    // changes. A part placed more than once shows its sketches on every copy, each by its own
    // placement's eye.
    let st = s.model.state();
    let mut drawn: Vec<(Swapped, Vec<u64>, bool)> = s
        .doc
        .body_frames_with_source(&st)
        .into_iter()
        .map(|(name, _, _, path, _)| {
            let shown = s.body_visible(&name);
            (Swapped::Body(name), path, shown)
        })
        .collect();
    let world = s.world_state()?;
    // The sketch being edited is drawn whatever its eye says, so it keeps its state.
    let open = [s.active_sketch, s.feature_edit_sketch];
    for id in st.sketches.iter().map(|x| x.feature).filter(|id| !open.contains(&Some(*id))) {
        let component = s.doc.feature(id).map_or(0, |f| f.component);
        let path = if component == 0 { Vec::new() } else { s.feature_path(component) };
        drawn.push((Swapped::Sketch(id), path, crate::view::sketch_shown(s, id)));
        for copy in world.sketch_copies.get(&id).into_iter().flat_map(|copies| copies.iter()) {
            drawn.push((Swapped::Sketch(id), copy.path.clone(), crate::view::sketch_shown_at(s, id, &copy.path)));
        }
    }
    for f in s.doc.features.iter().filter(|f| f.kind.is_construction()) {
        let path = if f.component == 0 { Vec::new() } else { s.feature_path(f.component) };
        drawn.push((Swapped::Construction(f.name.clone()), path, s.construction_visible(&f.name)));
    }
    // The design's Origin folder: its own eye once the design keeps one, else the app's Origin
    // preference, as the caller gives it.
    let origin_folder = s.visibility.origin_hidden.map_or(origin_preference, |hidden| !hidden) && !s.folder_hidden("c0/origin");
    // A construction feature named like an Origin item shares its hidden entry and wins it, as
    // `construction_visible` reads it, so that item is left to the feature.
    let construction_named = |n: &str| s.doc.features.iter().any(|f| f.kind.is_construction() && f.name == n);
    let origin: Vec<(String, bool)> = crate::origins::ITEMS
        .iter()
        .filter(|n| !construction_named(n))
        .map(|n| (n.to_string(), origin_folder && !s.visibility.hidden_origin.iter().any(|h| h == n)))
        .collect();
    let joints: Vec<(u64, bool)> = s.doc.assembly.joints.iter().map(|j| (j.id, s.joint_drawn(j.id))).collect();
    let routes_folder = !s.folder_hidden("c0/routes");
    let routes: Vec<(u64, bool)> = s.doc.cable_routes.iter().map(|r| (r.id, routes_folder && !s.visibility.hidden_routes.contains(&r.id))).collect();

    // Each placement: does it draw anything, and does everything drawn in it show now? One pass
    // over the items and their paths' prefixes, not one over the items for each placement.
    let mut inside: std::collections::HashMap<&[u64], bool> = std::collections::HashMap::new();
    for (_, path, shown) in &drawn {
        for depth in 1..=path.len() {
            let all_shown = inside.entry(&path[..depth]).or_insert(true);
            *all_shown &= *shown;
        }
    }
    // The outermost placements to hide whole: each draws something and all of it shows now.
    let mut placements: Vec<Vec<u64>> = s.doc.placements().into_iter().map(|(_, path, _)| path).filter(|path| !path.is_empty()).collect();
    placements.sort_by_key(Vec::len);
    placements.dedup();
    let mut hidden: HashSet<Vec<u64>> = HashSet::new();
    let mut hidden_occurrences: Vec<Vec<u64>> = Vec::new();
    let covered = |hidden: &HashSet<Vec<u64>>, path: &[u64]| (1..=path.len()).any(|depth| hidden.contains(&path[..depth]));
    for path in placements {
        if inside.get(path.as_slice()).copied() == Some(true) && !covered(&hidden, &path) {
            hidden.insert(path.clone());
            hidden_occurrences.push(path);
        }
    }

    // Keep a sketch's shared eye on if any of its copies is to show.
    let mut hidden_bodies: Vec<String> = Vec::new();
    let mut sketch_shows: BTreeMap<u64, bool> = BTreeMap::new();
    let (mut to_hide, mut to_show): (Vec<Shown>, Vec<Shown>) = (Vec::new(), Vec::new());
    for (item, path, shown) in &drawn {
        match item {
            Swapped::Body(name) if *shown && !covered(&hidden, path) => hidden_bodies.push(name.clone()),
            Swapped::Body(_) => {}
            Swapped::Sketch(id) => *sketch_shows.entry(*id).or_insert(false) |= !shown,
            Swapped::Construction(name) => (if *shown { &mut to_hide } else { &mut to_show }).push(Shown::Origin(name.clone())),
        }
    }
    for (id, show) in &sketch_shows {
        (if *show { &mut to_show } else { &mut to_hide }).push(Shown::Sketch(*id));
    }
    // Hide a placement's Sketches folder where all its sketches are to hide. Where a sibling
    // needs to show, hide only the copies whose shared eye stays on for another placement.
    let mut sketches_at: BTreeMap<&[u64], (bool, Vec<u64>)> = BTreeMap::new();
    for (item, path, shown) in &drawn {
        if let Swapped::Sketch(id) = item
            && !path.is_empty()
            && !covered(&hidden, path)
        {
            let (all_shown, hide) = sketches_at.entry(path.as_slice()).or_insert_with(|| (true, Vec::new()));
            *all_shown &= *shown;
            if *shown && sketch_shows.get(id) == Some(&true) {
                hide.push(*id);
            }
        }
    }
    let mut sketch_folders = Vec::new();
    let mut hidden_sketch_copies: BTreeMap<u64, BTreeSet<Vec<u64>>> = BTreeMap::new();
    for (path, (all_shown, hide)) in sketches_at {
        if all_shown && !hide.is_empty() {
            sketch_folders.push(format!("{}/sketches", Session::folder_scope(path)));
        } else {
            for id in hide {
                hidden_sketch_copies.entry(id).or_default().insert(path.to_vec());
            }
        }
    }
    for (name, shown) in &origin {
        (if *shown { &mut to_hide } else { &mut to_show }).push(Shown::Origin(name.clone()));
    }
    for (id, shown) in &joints {
        (if *shown { &mut to_hide } else { &mut to_show }).push(Shown::Joint(*id));
    }
    for (id, shown) in &routes {
        (if *shown { &mut to_hide } else { &mut to_show }).push(Shown::Route(*id));
    }
    let show_origin = origin.iter().any(|(_, shown)| !shown);

    let v = &mut s.visibility;
    v.swapped = !v.swapped;
    v.hidden_folders = sketch_folders;
    v.before_isolate = None;
    v.hidden_occurrences = hidden_occurrences;
    v.hidden_bodies = hidden_bodies;
    // The Origin folder opens when its items are to show, closed by its own eye or the
    // preference; hiding them leaves the folder as it is.
    if show_origin && !origin_folder {
        v.origin_hidden = Some(false);
    }
    set_items_visible(s, &to_hide, false);
    set_items_visible(s, &to_show, true);
    s.visibility.hidden_sketch_copies.extend(hidden_sketch_copies);
    s.refresh_display();
    let changed = OwnStates::of(&before).changed(&s.visibility);
    s.swap_memory = Some(Box::new(SwapMemory { doc: s.doc.clone(), before, after: s.visibility.clone(), open }));
    let visibility = VisibilityState::from(&s.visibility);
    reply(
        cmd,
        BrowserVisibilityResult {
            visible: true,
            changed: Some(changed),
            isolated: None,
            hidden_by_folder: Vec::new(),
            visibility,
            param_warnings: Vec::new(),
        },
    )
}

fn unisolate(s: &mut Session, p: &Value, visible: bool) -> Result<Value> {
    let cmd = "browser.visibility";
    if !visible {
        return Err(bad(cmd, "unisolate requires visible:true"));
    }
    if ["items", "folder", "features", "joints", "routes", "paths", "tree_folders", "isolate", "path"]
        .iter()
        .any(|k| p.get(*k).is_some_and(|v| !v.is_null()))
    {
        return Err(bad(cmd, "unisolate takes no targets"));
    }
    // Isolate hides bodies and placements only, so with none on record that is what comes back:
    // not every sketch, construction item and joint the user hid (#22707).
    let Some(before) = s.visibility.before_isolate.take() else {
        // a design saved while a weld was isolated opens with the other beads hidden: they come back too (W64)
        let folders = s.visibility.hidden_folders.len();
        s.visibility.hidden_folders.retain(|key| !key.starts_with("c0/welds/"));
        let beads = folders - s.visibility.hidden_folders.len();
        let mut shown = visibility(s, &json!({ "folder": "bodies", "visible": true }))?;
        if let Some(changed) = shown.get_mut("changed") {
            *changed = json!(changed.as_u64().unwrap_or(0) + beads as u64);
        }
        return Ok(shown);
    };
    if before.welds_folder_hidden {
        s.set_welds_folder_hidden(true);
    }
    s.visibility.hidden_folders.retain(|key| !before.hidden_welds.contains(key));
    if !before.only_welds {
        s.visibility.hidden_bodies = before.hidden_bodies;
        s.visibility.hidden_occurrences = before.hidden_occurrences;
    }
    // Isolate only ever shows folders: hide those again, and keep a folder hidden while isolating.
    for key in before.hidden_folders {
        if !s.visibility.hidden_folders.contains(&key) {
            s.visibility.hidden_folders.push(key);
        }
    }
    s.refresh_display();
    let visibility = VisibilityState::from(&s.visibility);
    reply(
        cmd,
        BrowserVisibilityResult {
            visible: true,
            changed: None,
            isolated: None,
            hidden_by_folder: Vec::new(),
            visibility,
            param_warnings: Vec::new(),
        },
    )
}

/// Show the nearest hidden body along a ray (#24208), picked on its exact faces, never its mesh.
/// A mesh body has no exact faces and is passed over. Only a body hidden itself is a candidate:
/// one hidden through its occurrence or folder would stay hidden.
fn show_hidden_at(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "browser.show_hidden_at";
    let point = |k: &str| p.get(k).and_then(crate::params::vec3).ok_or_else(|| bad(cmd, format!("`{k}` must be a point [x, y, z]")));
    let (origin, direction) = (point("origin")?, point("direction")?);
    if direction.x == 0.0 && direction.y == 0.0 && direction.z == 0.0 {
        return Err(bad(cmd, "`direction` must not be zero"));
    }
    if s.visibility.hidden_bodies.is_empty() {
        return Err(bad(cmd, "no body is hidden"));
    }
    // The exact pick `view.pick` uses on shown bodies, here on the hidden ones.
    let world = s.world_state()?;
    let mut nearest: Option<(f64, String, [f64; 3])> = None;
    for b in world.bodies.iter().filter(|b| s.visibility.hidden_bodies.contains(&b.name)) {
        if !b.body.ray_meets_exact_bounds(origin, direction) {
            continue;
        }
        let Ok(Some(hit)) = b.body.fire_ray(origin, direction) else { continue };
        if nearest.as_ref().is_none_or(|(depth, ..)| hit.depth < *depth) {
            nearest = Some((hit.depth, b.name.clone(), [hit.point.x, hit.point.y, hit.point.z]));
        }
    }
    let (_, body, point) = nearest.ok_or_else(|| bad(cmd, "no hidden body under this point"))?;
    s.visibility.hidden_bodies.retain(|n| *n != body);
    s.refresh_display();
    serde_json::to_value(ShownHiddenBody { body, point }).map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// The yes or no parameter `key`, off when it is left out. Anything else is refused, so a flag
/// written as `"true"` or `1` is not read as off and left out of what the call does.
fn flag(p: &Value, key: &str, cmd: &str) -> Result<bool> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(on)) => Ok(*on),
        Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
    }
}

/// The browser groups that hold bodies, or components and so the bodies in them.
fn body_groups(doc: &crate::doc::Document) -> HashSet<ObjectId> {
    doc.browser_groups.iter().filter(|g| g.folder == "bodies" || g.folder == "components").map(|g| g.id).collect()
}

/// Whether the browser folder or group `key` holds bodies in the placement at `path` or in one inside it: its Bodies
/// folder, or one of `groups` ([`body_groups`]).
fn holds_bodies_in(key: &str, path: &[u64], groups: &HashSet<ObjectId>) -> bool {
    let Some((scope, folder)) = key.strip_prefix("o:").and_then(|key| key.rsplit_once('/')) else { return false };
    let group = || folder.strip_prefix('g').and_then(|id| id.parse().ok()).is_some_and(|id: u64| groups.contains(&ObjectId::numbered(id)));
    let mut ids = scope.split('/').map(|id| id.parse::<u64>().ok());
    path.iter().all(|id| ids.next() == Some(Some(*id))) && (folder == "bodies" || group())
}

/// Whether something in the placement at `path` is hidden that `browser.visibility` with `folder: bodies` and that path
/// brings back: a body, a placement in it or itself, or a Bodies folder or group there. The hides of the placements
/// around it do not count.
pub fn bodies_hidden_in(s: &Session, path: &[u64]) -> bool {
    let v = &s.visibility;
    if v.hidden_occurrences.iter().any(|hidden| hidden.starts_with(path)) {
        return true;
    }
    let groups = body_groups(&s.doc);
    v.hidden_folders.iter().any(|key| holds_bodies_in(key, path, &groups))
        || (!v.hidden_bodies.is_empty() && s.occurrence_bodies(path, true).is_ok_and(|bodies| bodies.iter().any(|b| v.hidden_bodies.contains(b))))
}

fn visibility(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "browser.visibility";
    let visible = bool_(p, "visible").ok_or_else(|| bad(cmd, "`visible` must be true or false"))?;
    let contents = match p.get("contents") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(bad(cmd, "`contents` must be true or false")),
    };
    if contents && p.get("tree_folders").is_none() {
        return Err(bad(cmd, "`contents` goes with `tree_folders` of groups, Bodies folders, Sketches folders or the Canvases folder"));
    }
    let isolate = flag(p, "isolate", cmd)?;
    if flag(p, "unisolate", cmd)? {
        return unisolate(s, p, visible);
    }
    // `changed` counts the settings the call really changes, not the targets it names.
    let before = OwnStates::of(&s.visibility);
    if p.get("path").is_some_and(|v| !v.is_null()) && p.get("features").is_none_or(Value::is_null) {
        return Err(bad(cmd, "`path` goes with `features`; use `paths` to show or hide occurrences"));
    }
    if let Some(value) = p.get("tree_folders") {
        if ["items", "folder", "features", "joints", "routes", "paths"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null())) {
            return Err(bad(cmd, "give `tree_folders`, `items`, `folder`, `features`, `joints`, `routes` or `paths`, not several"));
        }
        let keys = value
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 10_000)
            .ok_or_else(|| bad(cmd, "`tree_folders` must list 1..10000 browser folder or group keys"))?;
        // A script recorded up to 0.77.0 names one weld's symbol by a folder key.
        let (symbols, keys): (Vec<&Value>, Vec<&Value>) =
            keys.iter().partition(|k| !contents && !isolate && k.as_str().and_then(solidcraft_doc::weld_symbol_key).is_some());
        // Every key is checked before anything changes.
        let keys: Vec<String> = keys
            .into_iter()
            .map(|k| {
                k.as_str().filter(|k| tree_folder_key(k)).map(str::to_string).ok_or_else(|| {
                    bad(cmd, "a browser folder or group key is `<c0 | o:ids>/<folder | g<group id>>`, such as `c0/bodies` or `o:4/g7`")
                })
            })
            .collect::<Result<_>>()?;
        if bool_(p, "isolate").unwrap_or(false) {
            if !visible || contents {
                return Err(bad(cmd, "isolate requires visible:true, and no `contents`"));
            }
            return isolate_welds(s, keys);
        }
        // With `contents`, the groups inside each group and every item in them go too (#26012).
        let (keys, items) = if contents { group_contents(s, &keys, cmd)? } else { (keys, Vec::new()) };
        // A component Origin folder's placement has to exist, and showing one is bounded.
        for path in keys.iter().filter_map(|key| crate::origins::folder_path(key)) {
            s.occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?;
        }
        if visible {
            let mut shown: BTreeSet<_> = s.visibility.shown_component_origins.iter().cloned().collect();
            shown.extend(keys.iter().filter_map(|key| crate::origins::folder_path(key)));
            if shown.len() > crate::origins::MAX_SHOWN {
                return Err(bad(cmd, "at most 10000 component origins can be shown at once"));
            }
        }
        for id in symbols.into_iter().filter_map(Value::as_str).filter_map(solidcraft_doc::weld_symbol_key) {
            s.visibility.hidden_weld_symbols.retain(|h| *h != id);
            if !visible && s.doc.welds.iter().any(|w| w.id == id) {
                s.visibility.hidden_weld_symbols.push(id);
            }
        }
        for k in &keys {
            if let Some(path) = crate::origins::folder_path(k) {
                if visible {
                    if !s.visibility.shown_component_origins.contains(&path) {
                        s.visibility.shown_component_origins.push(path);
                    }
                } else {
                    s.visibility.shown_component_origins.retain(|p| p != &path);
                }
                continue;
            }
            s.visibility.hidden_folders.retain(|h| h != k);
            if !visible {
                s.visibility.hidden_folders.push(k.clone());
            }
        }
        set_items_visible(s, &items, visible);
        let canvases = set_canvases_visible(s, &items, visible);
        let changed = Some(before.changed(&s.visibility) + canvases);
        s.refresh_display();
        // A group around the shown one can still be hidden.
        let hidden_by_folder = if visible { still_hidden_by_folder(s, &items) } else { Vec::new() };
        let visibility = VisibilityState::from(&s.visibility);
        return reply(cmd, BrowserVisibilityResult { visible, changed, isolated: None, hidden_by_folder, visibility, param_warnings: Vec::new() });
    }
    if let Some(value) = p.get("paths") {
        let every_body = str_(p, "folder") == Some("bodies");
        if ["items", "features", "joints", "routes"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null()))
            || (!every_body && p.get("folder").is_some_and(|v| !v.is_null()))
        {
            return Err(bad(cmd, "give `paths`, `items`, `folder`, `features`, `joints` or `routes`, not several"));
        }
        if every_body && (!visible || isolate) {
            return Err(bad(cmd, "`folder: bodies` goes with `paths` only to show every body in them"));
        }
        let paths = placement_paths(s, value, cmd)?;
        if isolate {
            if !visible {
                return Err(bad(cmd, "isolate requires visible:true"));
            }
            let mut hidden = Vec::new();
            let mut ancestor_bodies = Vec::new();
            let mut stack = vec![Vec::<u64>::new()];
            let mut count = 0;
            while let Some(parent) = stack.pop() {
                for child in s.occurrence_children(&parent)? {
                    count += 1;
                    if count > 100_000 {
                        return Err(bad(cmd, "isolate exceeds 100000 placements"));
                    }
                    if paths.iter().any(|selected| child.path.starts_with(selected)) {
                        continue;
                    }
                    if paths.iter().any(|selected| selected.starts_with(&child.path)) {
                        ancestor_bodies.extend(child.bodies.into_iter().map(|b| b.world));
                        stack.push(child.path);
                    } else {
                        hidden.push(child.path);
                    }
                }
            }
            let mut shown_folders = BTreeSet::new();
            for path in &paths {
                component_groups_holding_path(s, path, &mut shown_folders);
            }
            let mut root_bodies: Vec<String> =
                s.model.state().bodies.iter().filter(|b| s.doc.model_body_component(b) == 0).map(|b| b.name.clone()).collect();
            root_bodies.extend(ancestor_bodies);
            remember_before_isolate(s);
            s.visibility.hidden_folders.retain(|k| !shown_folders.contains(k));
            s.visibility.hidden_occurrences = hidden;
            s.visibility.hidden_bodies = root_bodies;
            s.refresh_display();
            let visibility = VisibilityState::from(&s.visibility);
            return reply(
                cmd,
                BrowserVisibilityResult {
                    visible: true,
                    changed: None,
                    isolated: Some(Isolated::Paths(paths)),
                    hidden_by_folder: Vec::new(),
                    visibility,
                    param_warnings: Vec::new(),
                },
            );
        }
        // Showing a placement shows the bodies hidden one by one under it too (#33539): hiding
        // one stores its world name in `hidden_bodies`, and showing the placement used to clear
        // only the hidden occurrences, so such a body stayed hidden under a shown component.
        // A placement that is hidden itself is different (#42537): showing it takes back that hide
        // alone, so hiding and showing leaves each body as it was. Unless every body under it is
        // hidden one by one: then nothing would appear, and they show too. Asked for every body in
        // them (#42087), they all show.
        // Every shown path's bodies are expanded before anything changes, as the folder keys
        // above are: an invalid path or an expansion over the limit leaves the state as it was.
        let shown = if visible && !s.visibility.hidden_bodies.is_empty() {
            let mut shown = HashSet::new();
            let hidden: HashSet<&String> = s.visibility.hidden_bodies.iter().collect();
            for path in &paths {
                let bodies = s.occurrence_bodies(path, true)?;
                if every_body || !s.visibility.hidden_occurrences.contains(path) || bodies.iter().all(|name| hidden.contains(name)) {
                    shown.extend(bodies);
                }
            }
            shown
        } else {
            HashSet::new()
        };
        for path in &paths {
            s.visibility.hidden_occurrences.retain(|p| p != path);
            if !visible {
                s.visibility.hidden_occurrences.push(path.clone());
            }
        }
        s.visibility.hidden_bodies.retain(|n| !shown.contains(n));
        // Every body in them (#42087): also in the placements inside, in Bodies folders and in groups.
        if every_body {
            let groups = body_groups(&s.doc);
            s.visibility.hidden_occurrences.retain(|hidden| !paths.iter().any(|path| hidden.starts_with(path)));
            s.visibility.hidden_folders.retain(|key| !paths.iter().any(|path| holds_bodies_in(key, path, &groups)));
        }
        let changed = Some(before.changed(&s.visibility));
        s.refresh_display();
        let visibility = VisibilityState::from(&s.visibility);
        return reply(
            cmd,
            BrowserVisibilityResult { visible, changed, isolated: None, hidden_by_folder: Vec::new(), visibility, param_warnings: Vec::new() },
        );
    }
    if isolate {
        return isolate_bodies(s, p, visible);
    }
    // A target given as null is not given, as the typed parameters take it.
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    let items: Vec<Shown> = match (str_(p, "folder"), p.get("items")) {
        _ if p.get("features").is_some() => {
            if ["items", "folder", "joints", "routes"].iter().any(|k| given(k)) {
                return Err(bad(cmd, "give `features`, `items`, `folder`, `joints` or `routes`, not several"));
            }
            feature_items(s, p, cmd)?
        }
        _ if p.get("joints").is_some() => {
            if ["items", "folder", "routes"].iter().any(|k| given(k)) {
                return Err(bad(cmd, "give `joints`, `routes`, `items` or `folder`, not several"));
            }
            let list = p
                .get("joints")
                .and_then(Value::as_array)
                .filter(|a| !a.is_empty() && a.len() <= 10_000)
                .ok_or_else(|| bad(cmd, "`joints` must list 1..10000 joints or joint origins"))?;
            list.iter().map(|j| shown_joint(s, j, cmd)).collect::<Result<_>>()?
        }
        _ if given("routes") => {
            if given("items") || given("folder") {
                return Err(bad(cmd, "give `routes`, `items` or `folder`, not several"));
            }
            let list = p
                .get("routes")
                .and_then(Value::as_array)
                .filter(|a| !a.is_empty() && a.len() <= 10_000)
                .ok_or_else(|| bad(cmd, "`routes` must list 1..10000 cable route ids or names"))?;
            list.iter().map(|r| super::motion::route_id(s, r, cmd).map(Shown::Route)).collect::<Result<_>>()?
        }
        (Some(_), Some(_)) => return Err(bad(cmd, "give `items` or `folder`, not both")),
        (Some("bodies"), None) => s.world_state()?.bodies.iter().map(|b| Shown::Body(b.name.clone())).collect(),
        (Some("sketches"), None) => s.model.state().sketches.iter().map(|x| Shown::Sketch(x.feature)).collect(),
        (Some("construction"), None) => s.doc.features.iter().filter(|f| f.kind.is_construction()).map(|f| Shown::Origin(f.name.clone())).collect(),
        (Some("origin"), None) => crate::origins::ITEMS.iter().map(|o| Shown::Origin(o.to_string())).collect(),
        (Some("joints"), None) => joint_items(s).collect(),
        (Some("routes"), None) => s.doc.cable_routes.iter().map(|r| Shown::Route(r.id)).collect(),
        // Everything at once, for a single "show all" step: every body, sketch, construction
        // item, origin item, joint, joint origin and cable route.
        (Some("all"), None) => {
            let mut all: Vec<Shown> = s.world_state()?.bodies.iter().map(|b| Shown::Body(b.name.clone())).collect();
            all.extend(s.model.state().sketches.iter().map(|x| Shown::Sketch(x.feature)));
            all.extend(s.doc.features.iter().filter(|f| f.kind.is_construction()).map(|f| Shown::Origin(f.name.clone())));
            all.extend(crate::origins::ITEMS.iter().map(|o| Shown::Origin(o.to_string())));
            all.extend(joint_items(s));
            all.extend(s.doc.cable_routes.iter().map(|r| Shown::Route(r.id)));
            all
        }
        (Some(f), None) => return Err(bad(cmd, format!("unknown folder `{f}` (bodies, sketches, construction, origin, joints, routes, all)"))),
        (None, Some(_)) => {
            let keys = item_keys(p, cmd)?;
            if keys.is_empty() {
                return Err(bad(cmd, "`items` must list sketches, bodies or construction geometry"));
            }
            // Every item is found before anything changes.
            let world = s.world_state()?;
            keys.iter()
                .map(|k| shown_item(s, &world, k).ok_or_else(|| bad(cmd, format!("no sketch, body, construction item, joint or joint origin `{k}`"))))
                .collect::<Result<_>>()?
        }
        (None, None) => return Err(bad(cmd, "`items` or `folder` is required")),
    };
    // Showing all of a kind also shows the browser folders and groups that hold it.
    if visible && let Some(f) = str_(p, "folder") {
        if f == "all" {
            // Everything includes the folders and groups themselves, every weld symbol hidden by
            // its row's eye (#24180 W18), and nothing is isolated.
            s.visibility.hidden_folders.clear();
            s.visibility.hidden_weld_symbols.clear();
            s.visibility.swapped = false;
            s.visibility.before_isolate = None;
        } else {
            let groups: Vec<String> = s
                .doc
                .browser_groups
                .iter()
                .filter(|g| g.folder == f || (f == "bodies" && g.folder == "components"))
                .map(|g| format!("/g{}", g.id))
                .collect();
            let own = format!("/{f}");
            s.visibility.hidden_folders.retain(|k| !k.ends_with(&own) && !groups.iter().any(|g| k.ends_with(g.as_str())));
        }
    }
    let v = &mut s.visibility;
    match str_(p, "folder") {
        Some("bodies" | "all") if visible => {
            v.hidden_bodies.clear();
            v.hidden_occurrences.clear();
        }
        // Showing a whole folder shows the folder too.
        Some("origin") if visible => v.origin_hidden = Some(false),
        _ => {}
    }
    set_items_visible(s, &items, visible);
    let changed = Some(before.changed(&s.visibility));
    s.refresh_display();
    let hidden_by_folder = if visible { still_hidden_by_folder(s, &items) } else { Vec::new() };
    let visibility = VisibilityState::from(&s.visibility);
    reply(cmd, BrowserVisibilityResult { visible, changed, isolated: None, hidden_by_folder, visibility, param_warnings: Vec::new() })
}

/// The settings of [`Visibility`](crate::Visibility) that `browser.visibility` sets one by one, as
/// they were before a call, so that its `changed` counts what really changed: a target already
/// hidden (or shown) as asked is no change.
struct OwnStates {
    bodies: Vec<String>,
    occurrences: Vec<Vec<u64>>,
    origin: Vec<String>,
    hidden_sketches: Vec<u64>,
    hidden_sketch_copies: BTreeMap<u64, BTreeSet<Vec<u64>>>,
    shown_sketches: Vec<u64>,
    joints: Vec<u64>,
    joint_origins: Vec<String>,
    routes: Vec<u64>,
    folders: Vec<String>,
    component_origins: Vec<Vec<u64>>,
    weld_symbols: Vec<u64>,
    origin_hidden: Option<bool>,
}

impl OwnStates {
    fn of(v: &crate::Visibility) -> Self {
        Self {
            bodies: v.hidden_bodies.clone(),
            occurrences: v.hidden_occurrences.clone(),
            origin: v.hidden_origin.clone(),
            hidden_sketches: v.hidden_sketches.clone(),
            hidden_sketch_copies: v.hidden_sketch_copies.clone(),
            shown_sketches: v.shown_sketches.clone(),
            joints: v.hidden_joints.clone(),
            joint_origins: v.hidden_joint_origins.clone(),
            routes: v.hidden_routes.clone(),
            folders: v.hidden_folders.clone(),
            component_origins: v.shown_component_origins.clone(),
            weld_symbols: v.hidden_weld_symbols.clone(),
            origin_hidden: v.origin_hidden,
        }
    }

    /// How many bodies, placements, construction and origin items, joints, cable routes, sketches, browser
    /// folders and groups and weld symbols are hidden or shown in `v` and were not before, each
    /// counted once.
    fn changed(&self, v: &crate::Visibility) -> usize {
        fn moved<'a, T: Eq + std::hash::Hash>(before: &'a [T], after: &'a [T]) -> HashSet<&'a T> {
            if before == after {
                return HashSet::new();
            }
            let (before, after): (HashSet<&T>, HashSet<&T>) = (before.iter().collect(), after.iter().collect());
            before.symmetric_difference(&after).copied().collect()
        }
        // Count each sketch once even if both its shared eye and its copy settings changed.
        let mut sketches = moved(&self.hidden_sketches, &v.hidden_sketches);
        sketches.extend(moved(&self.shown_sketches, &v.shown_sketches));
        for id in self.hidden_sketch_copies.keys().chain(v.hidden_sketch_copies.keys()) {
            if self.hidden_sketch_copies.get(id) != v.hidden_sketch_copies.get(id) {
                sketches.insert(id);
            }
        }
        moved(&self.bodies, &v.hidden_bodies).len()
            + moved(&self.occurrences, &v.hidden_occurrences).len()
            + moved(&self.origin, &v.hidden_origin).len()
            + sketches.len()
            + moved(&self.joints, &v.hidden_joints).len()
            + moved(&self.joint_origins, &v.hidden_joint_origins).len()
            + moved(&self.routes, &v.hidden_routes).len()
            + moved(&self.folders, &v.hidden_folders).len()
            + moved(&self.component_origins, &v.shown_component_origins).len()
            + moved(&self.weld_symbols, &v.hidden_weld_symbols).len()
            + usize::from(self.origin_hidden != v.origin_hidden)
    }
}

/// Update a whole folder in one pass, keeping unrelated hides, order and no-ops.
fn set_names_visible<'a>(hidden: &mut Vec<String>, names: impl Iterator<Item = &'a str>, visible: bool) {
    let mut names = names.peekable();
    if names.peek().is_none() {
        return;
    }
    if visible {
        let targets: HashSet<_> = names.collect();
        hidden.retain(|name| !targets.contains(name.as_str()));
    } else {
        let mut seen: HashSet<&str> = hidden.iter().map(String::as_str).collect();
        let to_add: Vec<_> = names.filter(|name| seen.insert(*name)).map(str::to_owned).collect();
        hidden.extend(to_add);
    }
}

/// Set each item to `visible`, as `browser.visibility` does for `items`.
fn set_items_visible(s: &mut Session, items: &[Shown], visible: bool) {
    // Only a sketch a feature uses is kept shown on its own: one nothing uses yet is shown anyway,
    // and marking it would keep it shown once an Extrude uses it (#9954).
    let used: Vec<u64> =
        items.iter().filter_map(|it| if let Shown::Sketch(id) = it { crate::view::sketch_consumed(s, *id).then_some(*id) } else { None }).collect();
    let v = &mut s.visibility;
    let bodies = items.iter().filter_map(|it| if let Shown::Body(n) = it { Some(n.as_str()) } else { None });
    set_names_visible(&mut v.hidden_bodies, bodies, visible);
    let origins = items.iter().filter_map(|it| if let Shown::JointOrigin(n) = it { Some(n.as_str()) } else { None });
    set_names_visible(&mut v.hidden_joint_origins, origins, visible);
    for it in items {
        // Each item ends in the state asked for, and asking for the state it already has leaves
        // the lists exactly as they were: no reordering, so a redundant hide shows up as no
        // change at all (no undo step, no unsaved changes).
        match it {
            Shown::Sketch(id) => {
                v.hidden_sketch_copies.remove(id);
                if visible {
                    v.hidden_sketches.retain(|x| x != id);
                    if used.contains(id) && !v.shown_sketches.contains(id) {
                        v.shown_sketches.push(*id);
                    }
                } else {
                    v.shown_sketches.retain(|x| x != id);
                    if !v.hidden_sketches.contains(id) {
                        v.hidden_sketches.push(*id);
                    }
                }
            }
            // Bodies and joint origins are set above, canvases by `set_canvases_visible`.
            Shown::Body(_) | Shown::JointOrigin(_) | Shown::Canvas(_) => {}
            Shown::Origin(n) => {
                if visible {
                    v.hidden_origin.retain(|x| x != n);
                } else if !v.hidden_origin.contains(n) {
                    v.hidden_origin.push(n.clone());
                }
            }
            Shown::Joint(id) => {
                if visible {
                    v.hidden_joints.retain(|x| x != id);
                } else if !v.hidden_joints.contains(id) {
                    v.hidden_joints.push(*id);
                }
            }
            Shown::Route(id) => {
                if visible {
                    v.hidden_routes.retain(|x| x != id);
                } else if !v.hidden_routes.contains(id) {
                    v.hidden_routes.push(*id);
                }
            }
            Shown::Occurrence(path) => {
                if visible {
                    v.hidden_occurrences.retain(|p| p != path);
                } else if !v.hidden_occurrences.contains(path) {
                    v.hidden_occurrences.push(path.clone());
                }
            }
        }
    }
}

/// Set each canvas among `items` to `visible`, a locked one too, and return how many changed. The
/// design is touched only when one does, so a redundant call leaves no undo step.
fn set_canvases_visible(s: &mut Session, items: &[Shown], visible: bool) -> usize {
    let ids: HashSet<ObjectId> = items.iter().filter_map(|it| if let Shown::Canvas(id) = it { Some(*id) } else { None }).collect();
    let changed = s.doc.canvases.iter().filter(|c| c.visible != visible && ids.contains(&c.id)).count();
    if changed > 0 {
        for c in s.doc_mut().canvases.iter_mut().filter(|c| ids.contains(&c.id)) {
            c.visible = visible;
        }
    }
    changed
}

/// The bodies among `items`, just shown, that a hidden folder or group still keeps out of the view.
/// A folder keeps its own state, so a body shown in a hidden one is still not drawn (#31170).
fn still_hidden_by_folder(s: &Session, items: &[Shown]) -> Vec<HiddenByFolder> {
    items
        .iter()
        .filter_map(|item| match item {
            Shown::Body(body) => Some(HiddenByFolder { folder: s.body_hiding_folder(body)?, body: body.clone() }),
            _ => None,
        })
        .collect()
}

/// `contents` (#26012): the group keys given, each followed by the keys of the groups inside it, and
/// the items in all of them. A Bodies (#29120) or Sketches (#29117) folder's key stands for the
/// folder, its groups and its component's bodies (placed names in `o:<ids>`) or sketches; the
/// Canvases folder's key (#29121) for the folder and the design's canvases. Any other key is
/// refused. An item the group still lists but the design no longer has is left out.
fn group_contents(s: &Session, keys: &[String], cmd: &str) -> Result<(Vec<String>, Vec<Shown>)> {
    let world = s.world_state()?;
    let state = s.model.state();
    // Build a name set lazily so placed Bodies folders and body groups check membership in O(1)
    // instead of rescanning every body in the design for each item.
    let mut known_bodies: Option<HashSet<&str>> = None;
    let mut body_known = |name: &str| {
        known_bodies.get_or_insert_with(|| world.bodies.iter().chain(state.bodies.iter()).map(|b| b.name.as_str()).collect()).contains(name)
    };
    // One index names every placed body, rather than a scan of the design for each; only a
    // placement's group or Bodies folder (`o:<ids>`) needs it.
    let names = keys.iter().any(|k| k.starts_with("o:")).then(|| solidcraft_doc::WorldNames::new(&s.doc, &state));
    let mut body_owners: Option<Vec<u64>> = None;
    // Deduplicate emitted folder/group keys separately from explicit group-item expansion so
    // `["c0/bodies", "c0/g1"]` and `["c0/g1", "c0/bodies"]` expand the same items regardless of
    // key order.
    let mut seen = HashSet::new();
    let mut expanded_groups = HashSet::new();
    let mut seen_items = HashSet::new();
    let (mut groups, mut items) = (Vec::new(), Vec::new());
    let mut push_item = |item: Shown| {
        if seen_items.insert(item.clone()) {
            items.push(item);
        }
    };
    for key in keys {
        // A Bodies folder (#29120): the folder, the groups in it and every body it lists.
        if let Some(scope) = key.strip_suffix("/bodies") {
            let (component, path) = folder_scope(s, scope).ok_or_else(|| bad(cmd, format!("`{key}` is not a Bodies folder the Browser lists")))?;
            if !seen.insert(key.clone()) {
                continue;
            }
            groups.push(key.clone());
            for g in s.doc.browser_groups.iter().filter(|g| g.component == component && g.folder == "bodies") {
                let k = format!("{scope}/g{}", g.id);
                if seen.insert(k.clone()) {
                    groups.push(k);
                }
            }
            let owners = body_owners.get_or_insert_with(|| s.doc.model_body_components(&state));
            for (b, owner) in state.bodies.iter().zip(owners.iter()) {
                if *owner != component || s.body_removed_later(&b.name) {
                    continue;
                }
                match &names {
                    Some(names) if !path.is_empty() => {
                        let name = names.name(&b.name, component, &path);
                        if body_known(&name) {
                            push_item(Shown::Body(name));
                        }
                    }
                    // Root bodies come straight from `state.bodies`, so membership is already known.
                    _ => push_item(Shown::Body(b.name.clone())),
                }
            }
            continue;
        }
        // A Sketches folder (#29117): the folder, the groups in it and every sketch it lists.
        if let Some(scope) = key.strip_suffix("/sketches") {
            let (component, _) = folder_scope(s, scope).ok_or_else(|| bad(cmd, format!("`{key}` is not a Sketches folder the Browser lists")))?;
            if !seen.insert(key.clone()) {
                continue;
            }
            groups.push(key.clone());
            for g in s.doc.browser_groups.iter().filter(|g| g.component == component && g.folder == "sketches") {
                let k = format!("{scope}/g{}", g.id);
                if seen.insert(k.clone()) {
                    groups.push(k);
                }
            }
            let live = s.doc.marker.unwrap_or(s.doc.features.len());
            for f in s.doc.features.iter().take(live).filter(|f| f.component == component && matches!(f.kind, FeatureKind::Sketch { .. })) {
                push_item(Shown::Sketch(f.id));
            }
            continue;
        }
        // The Canvases folder (#29121): the folder and every canvas. Only the design has one, and it
        // has no groups.
        if let Some(scope) = key.strip_suffix("/canvases") {
            if scope != "c0" {
                return Err(bad(cmd, format!("`{key}` is not a Canvases folder the Browser lists")));
            }
            if seen.insert(key.clone()) {
                groups.push(key.clone());
                for c in &s.doc.canvases {
                    push_item(Shown::Canvas(c.id));
                }
            }
            continue;
        }
        let group = key
            .rsplit_once('/')
            .and_then(|(scope, last)| Some((scope, ObjectId::numbered(last.strip_prefix('g')?.parse::<u64>().ok()?))))
            .filter(|(_, id)| s.doc.browser_group(*id).is_some());
        let Some((scope, id)) = group else {
            return Err(bad(
                cmd,
                format!(
                    "`contents` takes the keys of existing groups, such as `c0/g7`, or of Bodies, Sketches or Canvases folders, such as `c0/bodies`, `c0/sketches` or `c0/canvases`; `{key}` is not one"
                ),
            ));
        };
        // A group lists its component's own body names; a placement (`o:<ids>`) shows each under
        // its placed name (`KB (K:2)`), and that is the body whose eye the group's row stands for.
        let path: Vec<u64> = scope.strip_prefix("o:").map(|ids| ids.split('/').filter_map(|id| id.parse().ok()).collect()).unwrap_or_default();
        // The placement must exist, be spelt as the Browser keys it, and be one of the group's
        // component: another placement would name some other component's bodies.
        if scope.starts_with("o:") {
            let component = s.doc.browser_group(id).map(|g| g.component);
            let spelt = format!("o:{}", path.iter().map(u64::to_string).collect::<Vec<_>>().join("/"));
            if spelt != scope || !s.occurrence_placement(&path).is_ok_and(|p| Some(p.component) == component) {
                return Err(bad(cmd, format!("`{key}` is not a group in a placement of its component")));
            }
        }
        for g in s.doc.browser_groups.iter().filter(|g| s.doc.group_within(g.id, id)) {
            let k = format!("{scope}/g{}", g.id);
            if seen.insert(k.clone()) {
                groups.push(k.clone());
            }
            if !expanded_groups.insert(k) {
                continue;
            }
            for item in g.item_keys() {
                let shown = match g.folder.as_str() {
                    "bodies" => {
                        let name = match &names {
                            Some(names) if !path.is_empty() => names.name(item, g.component, &path),
                            _ => item.to_string(),
                        };
                        body_known(&name).then_some(Shown::Body(name))
                    }
                    "sketches" => item
                        .parse::<u64>()
                        .ok()
                        .filter(|id| s.doc.feature(*id).is_some_and(|f| matches!(f.kind, FeatureKind::Sketch { .. })))
                        .map(Shown::Sketch),
                    "components" => item.parse::<u64>().ok().and_then(|occ_id| {
                        let mut child_path = path.clone();
                        child_path.push(occ_id);
                        s.occurrence_placement(&child_path).is_ok().then_some(Shown::Occurrence(child_path))
                    }),
                    _ => item
                        .parse::<u64>()
                        .ok()
                        .and_then(|id| s.doc.feature(id))
                        .filter(|f| f.kind.is_construction())
                        .map(|f| Shown::Origin(f.name.clone())),
                };
                if let Some(shown) = shown {
                    push_item(shown);
                }
            }
        }
    }
    Ok((groups, items))
}

/// The component and placement path whose folder a scope key names: `c0` the design's own,
/// `o:<ids>` an existing placement's, spelt as the Browser keys it.
fn folder_scope(s: &Session, scope: &str) -> Option<(u64, Vec<u64>)> {
    if scope == "c0" {
        return Some((0, Vec::new()));
    }
    let path: Vec<u64> = scope.strip_prefix("o:")?.split('/').map(|id| id.parse().ok()).collect::<Option<_>>()?;
    let spelt = format!("o:{}", path.iter().map(u64::to_string).collect::<Vec<_>>().join("/"));
    (spelt == scope).then(|| s.occurrence_placement(&path).ok().map(|p| (p.component, path))).flatten()
}

/// The percentage `browser.see_through` gives what is opaque.
const SEE_THROUGH: u8 = 40;

/// The `bodies` and `paths` a display opacity command names, each of which must exist.
fn opacity_targets(s: &mut Session, p: &Value, cmd: &str) -> Result<(Vec<String>, Vec<Vec<u64>>)> {
    let bodies = match p.get("bodies") {
        None => Vec::new(),
        Some(list) => crate::schema::browser::opacity_bodies(list).ok_or_else(|| bad(cmd, "`bodies` must list 1..10000 body names"))?,
    };
    let paths = match p.get("paths") {
        None => Vec::new(),
        Some(list) => placement_paths(s, list, cmd)?,
    };
    if !bodies.is_empty() {
        let world = s.world_state()?;
        let known: HashSet<&str> = world.bodies.iter().map(|b| b.name.as_str()).collect();
        if let Some(unknown) = bodies.iter().find(|b| !known.contains(b.as_str())) {
            return Err(bad(cmd, format!("no body `{unknown}`")));
        }
    }
    Ok((bodies, paths))
}

/// Draw `bodies` and `paths` at `percent`, and answer for `cmd`.
fn set_opacity(s: &mut Session, cmd: &str, percent: u8, bodies: &[String], paths: &[Vec<u64>]) -> Result<Value> {
    let mut next = (*s.visibility.opacity).clone();
    for body in bodies {
        next.set_body(body, percent);
    }
    for path in paths {
        next.set_placement(path, percent);
    }
    if next.len() > solidcraft_doc::MAX_PLACEMENTS {
        return Err(bad(cmd, format!("at most {} bodies and placements can be below 100%", solidcraft_doc::MAX_PLACEMENTS)));
    }
    // The state it already has is no change: no undo step, no unsaved changes.
    if next != *s.visibility.opacity {
        s.visibility.opacity = next.into();
        s.refresh_display();
    }
    let opacity = OpacityState::from(&*s.visibility.opacity);
    reply(cmd, BrowserOpacityResult { percent, changed: bodies.len().saturating_add(paths.len()), opacity, param_warnings: Vec::new() })
}

/// `browser.see_through`: the targets, or the selection, see-through, or opaque again once all of
/// them are see-through (#42624).
fn see_through(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "browser.see_through";
    let (mut bodies, mut paths) = opacity_targets(s, p, cmd)?;
    if bodies.is_empty() && paths.is_empty() {
        // Select All's whole-body scope counts as its bodies.
        for item in s.selected_items()?.iter() {
            if let crate::Sel::Occurrence { path } = item {
                paths.push(path.clone());
            } else if let Some(name) = item.body_name().filter(|name| !bodies.iter().any(|b| b == name)) {
                bodies.push(name.to_owned());
            }
        }
        // A selected placement stands for the bodies in it.
        for path in &paths {
            let held = s.occurrence_bodies_shared(path, true)?;
            bodies.retain(|b| !held.contains(b));
        }
    }
    if bodies.is_empty() && paths.is_empty() {
        return Err(bad(cmd, "select a body or component to make see-through"));
    }
    let (clear_bodies, opaque_bodies): (Vec<_>, Vec<_>) = bodies.into_iter().partition(|b| s.display_opacity(b) < 1.0);
    let (clear_paths, opaque_paths): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| s.visibility.opacity.placement_factor(p) < 1.0);
    if !opaque_bodies.is_empty() || !opaque_paths.is_empty() {
        return set_opacity(s, cmd, SEE_THROUGH, &opaque_bodies, &opaque_paths);
    }
    // What makes a target see-through can be a placement above it.
    let mut placements = Vec::new();
    for set in s.visibility.opacity.placements() {
        let above = clear_paths.iter().any(|p| p.starts_with(&set.path));
        if above || (!clear_bodies.is_empty() && s.occurrence_bodies_shared(&set.path, true)?.iter().any(|b| clear_bodies.contains(b))) {
            placements.push(set.path);
        }
    }
    let own: Vec<String> = clear_bodies.into_iter().filter(|b| s.visibility.opacity.body(b) < solidcraft_doc::display_opacity::OPAQUE).collect();
    set_opacity(s, cmd, solidcraft_doc::display_opacity::OPAQUE, &own, &placements)
}

/// `browser.opacity`: how opaque bodies and placements are drawn, apart from their appearances.
fn opacity(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "browser.opacity";
    let percent = p
        .get("percent")
        .and_then(crate::schema::browser::opacity_percent)
        .ok_or_else(|| bad(cmd, "`percent` must be a whole number from 0 to 100"))?;
    // Every target is found before anything changes.
    let (bodies, paths) = opacity_targets(s, p, cmd)?;
    if bodies.is_empty() && paths.is_empty() {
        return Err(bad(cmd, "give `bodies`, `paths` or both"));
    }
    set_opacity(s, cmd, percent, &bodies, &paths)
}

/// The placements a `paths` parameter lists, each of which must exist.
fn placement_paths(s: &Session, value: &Value, cmd: &str) -> Result<Vec<Vec<u64>>> {
    let paths =
        value.as_array().filter(|a| !a.is_empty() && a.len() <= 10_000).ok_or_else(|| bad(cmd, "paths must list 1..10000 occurrence paths"))?;
    paths
        .iter()
        .map(|value| {
            let path = value
                .as_array()
                .filter(|a| !a.is_empty() && a.len() <= 64)
                .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
                .ok_or_else(|| bad(cmd, "each path must list 1..64 occurrence ids"))?;
            s.occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?;
            Ok(path)
        })
        .collect()
}

/// `browser.toggle_bodies`: hide every body that shows, or show again the ones it hid (#36130).
/// What it hid is still in effect while each of those bodies there is now is hidden itself: not
/// after Show All, nor while one of them shows, but again once that one is hidden too. An undo step
/// keeps it beside the visibility, so Undo and Redo bring both back.
fn toggle_bodies(s: &mut Session, _: &Value) -> Result<Value> {
    let cmd = "browser.toggle_bodies";
    let state = s.model.state();
    let bodies: Vec<String> = s.doc.body_frames_with_source(&state).into_iter().map(|(name, ..)| name).collect();
    if bodies.is_empty() {
        return Err(bad(cmd, "the design has no bodies"));
    }
    let before = OwnStates::of(&s.visibility);
    let hidden: HashSet<&str> = s.visibility.hidden_bodies.iter().map(String::as_str).collect();
    let mut held = bodies.iter().filter(|name| s.bodies_hidden_together.contains(*name)).peekable();
    let show = held.peek().is_some() && held.all(|name| hidden.contains(name.as_str()));
    let mut hidden_by_folder = Vec::new();
    if show {
        let back = std::mem::take(&mut s.bodies_hidden_together);
        s.visibility.hidden_bodies.retain(|name| !back.contains(name));
        // A folder hidden in the meantime still hides its bodies: the answer names them.
        let back: Vec<Shown> = bodies.into_iter().filter(|name| back.contains(name)).map(Shown::Body).collect();
        hidden_by_folder = still_hidden_by_folder(s, &back);
    } else {
        let shown: BTreeSet<String> = bodies.into_iter().filter(|name| s.body_visible(name)).collect();
        if shown.is_empty() {
            return Err(bad(cmd, "no body shows, and this command hid none that it could show again: use Show All"));
        }
        s.visibility.hidden_bodies.extend(shown.iter().cloned());
        s.bodies_hidden_together = shown;
    }
    s.refresh_display();
    let changed = Some(before.changed(&s.visibility));
    let visibility = VisibilityState::from(&s.visibility);
    reply(cmd, BrowserVisibilityResult { visible: show, changed, isolated: None, hidden_by_folder, visibility, param_warnings: Vec::new() })
}

/// `browser.toggle_planes`: the origin planes and the construction planes, hidden when any shows.
fn toggle_planes(s: &mut Session, _: &Value) -> Result<Value> {
    let mut names: Vec<String> = ["XY", "XZ", "YZ"].iter().map(|n| n.to_string()).collect();
    names.extend(s.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::ConstructionPlane { .. })).map(|f| f.name.clone()));
    toggle_category(s, "browser.toggle_planes", &names, false)
}

/// `browser.toggle_reference`: the origin, construction geometry and sketches, hidden when any shows.
fn toggle_reference(s: &mut Session, _: &Value) -> Result<Value> {
    let mut names: Vec<String> = crate::origins::ITEMS.iter().map(|n| n.to_string()).collect();
    names.extend(s.doc.features.iter().filter(|f| f.kind.is_construction()).map(|f| f.name.clone()));
    toggle_category(s, "browser.toggle_reference", &names, true)
}

/// Hide the origin and construction items `names` (and, with `sketches`, every sketch) when any
/// of them shows; otherwise show them all, the origin folder too. A sketch a feature uses comes
/// back only if it was shown on its own, as before it was hidden.
///
/// Showing also shows the Construction folder (and, with `sketches`, the Sketches folder) and
/// their groups, at every placement, since an item in a hidden folder stays hidden. Another
/// construction item the Construction folder was hiding (an axis, for the planes) is hidden on
/// its own instead, so it looks as it did.
fn toggle_category(s: &mut Session, cmd: &str, names: &[String], sketches: bool) -> Result<Value> {
    let sketch_ids: Vec<u64> =
        if sketches { s.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Sketch { .. })).map(|f| f.id).collect() } else { Vec::new() };
    let origin_shown = s.visibility.origin_hidden != Some(true);
    let item_shown = |n: &String| {
        if crate::origins::ITEMS.contains(&n.as_str()) { origin_shown && !s.visibility.hidden_origin.contains(n) } else { s.construction_visible(n) }
    };
    let any_shown = names.iter().any(item_shown) || sketch_ids.iter().any(|id| crate::view::sketch_shown(s, *id));
    let visible = !any_shown;
    let (folder_keys, keep_hidden) = if visible { category_folders(s, names, sketches) } else { (Vec::new(), Vec::new()) };
    let v = &mut s.visibility;
    for n in names {
        if visible {
            v.hidden_origin.retain(|x| x != n);
        } else if !v.hidden_origin.contains(n) {
            v.hidden_origin.push(n.clone());
        }
    }
    for id in &sketch_ids {
        v.hidden_sketch_copies.remove(id);
        if visible {
            v.hidden_sketches.retain(|x| x != id);
        } else if !v.hidden_sketches.contains(id) {
            v.hidden_sketches.push(*id);
        }
    }
    v.hidden_folders.retain(|k| !folder_keys.contains(k));
    for n in keep_hidden {
        if !v.hidden_origin.contains(&n) {
            v.hidden_origin.push(n);
        }
    }
    if visible && names.iter().any(|n| crate::origins::ITEMS.contains(&n.as_str())) {
        v.origin_hidden = Some(false);
    }
    s.refresh_display();
    let visibility = VisibilityState::from(&s.visibility);
    reply(
        cmd,
        BrowserVisibilityResult {
            visible,
            changed: Some(names.len() + sketch_ids.len()),
            isolated: None,
            hidden_by_folder: Vec::new(),
            visibility,
            param_warnings: Vec::new(),
        },
    )
}

/// The hidden folder and group keys showing a category clears (the Construction folder, and with
/// `sketches` the Sketches folder, and groups of theirs), and the construction items outside
/// `names` those keys hide, which stay hidden on their own.
fn category_folders(s: &Session, names: &[String], sketches: bool) -> (Vec<String>, Vec<String>) {
    let folders: &[&str] = if sketches { &["construction", "sketches"] } else { &["construction"] };
    let ours = |key: &str| {
        let Some(last) = key.rsplit('/').next() else { return false };
        folders.contains(&last)
            || last
                .strip_prefix('g')
                .and_then(|id| id.parse::<u64>().ok())
                .and_then(|id| s.doc.browser_group(ObjectId::numbered(id)))
                .is_some_and(|g| folders.contains(&g.folder.as_str()))
    };
    let keys: Vec<String> = s.visibility.hidden_folders.iter().filter(|k| ours(k)).cloned().collect();
    if keys.is_empty() {
        return (keys, Vec::new());
    }
    let keep = s
        .doc
        .features
        .iter()
        .filter(|f| f.kind.is_construction() && !names.contains(&f.name) && !s.visibility.hidden_origin.contains(&f.name))
        .filter(|f| s.feature_folder_hidden(f.id, "construction"))
        .map(|f| f.name.clone())
        .collect();
    (keys, keep)
}

/// Browser rows that start open (`c0`, Bodies, placements) vs closed (Origin, Features), plus
/// any rows that `browser.expand_visible` explicitly closes.
struct FoldKeys<'a> {
    cmd: &'a str,
    open: BTreeSet<String>,
    closed: BTreeSet<String>,
    close: BTreeSet<String>,
    placements_left: usize,
    rows_left: usize,
    bytes_left: usize,
}

/// Which list of [`FoldKeys`] a row goes in.
#[derive(Clone, Copy)]
enum FoldList {
    Open,
    Closed,
    Close,
}

impl<'a> FoldKeys<'a> {
    fn new(cmd: &'a str) -> Self {
        Self {
            cmd,
            open: BTreeSet::new(),
            closed: BTreeSet::new(),
            close: BTreeSet::new(),
            placements_left: MAX_FOLD_PLACEMENTS,
            rows_left: MAX_FOLD_KEYS,
            bytes_left: MAX_FOLD_KEY_BYTES,
        }
    }

    fn add_open(&mut self, key: String) -> Result<()> {
        self.add(key, FoldList::Open)
    }

    fn add_closed(&mut self, key: String) -> Result<()> {
        self.add(key, FoldList::Closed)
    }

    fn add_close(&mut self, key: String) -> Result<()> {
        self.add(key, FoldList::Close)
    }

    /// The row opens when `open`; otherwise `browser.expand_visible` closes it.
    fn add_open_or_close(&mut self, key: String, open: bool) -> Result<()> {
        self.add(key, if open { FoldList::Open } else { FoldList::Close })
    }

    // Stop while collecting. A component with many groups can multiply into
    // millions of row keys well before the placement walk reaches its own bound.
    fn add(&mut self, key: String, list: FoldList) -> Result<()> {
        self.rows_left =
            self.rows_left.checked_sub(1).ok_or_else(|| bad(self.cmd, format!("expand/collapse exceeds {MAX_FOLD_KEYS} browser rows")))?;
        self.bytes_left =
            self.bytes_left.checked_sub(key.len()).ok_or_else(|| bad(self.cmd, "expand/collapse exceeds the browser row key size limit"))?;
        let rows = match list {
            FoldList::Open => &mut self.open,
            FoldList::Closed => &mut self.closed,
            FoldList::Close => &mut self.close,
        };
        rows.insert(key);
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FoldMode {
    ExpandAll,
    ExpandVisible,
    CollapseAll,
}

enum FoldScope {
    Tree,
    Component(u64),
    Occurrence(Vec<u64>),
    Folder { prefix: String, component: u64, folder: &'static str, path: Option<Vec<u64>> },
    Group { prefix: String, component: u64, id: ObjectId, path: Option<Vec<u64>> },
}

const MAX_FOLD_PLACEMENTS: usize = solidcraft_doc::MAX_PLACEMENTS;

fn occurrence_fold_key(path: &[u64]) -> String {
    format!("o:{}", path.iter().map(u64::to_string).collect::<Vec<_>>().join("/"))
}

fn fold_path(s: &Session, p: &Value, cmd: &str) -> Result<Vec<u64>> {
    let value = p.get("path").ok_or_else(|| bad(cmd, "`path` is required"))?;
    let path = value
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 64)
        .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
        .ok_or_else(|| bad(cmd, "`path` must list 1..64 occurrence ids"))?;
    s.occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(path)
}

fn fold_scope(s: &Session, p: &Value, cmd: &str) -> Result<FoldScope> {
    let has_path = p.get("path").is_some();
    let has_component = p.get("component").is_some();
    let has_folder = p.get("folder").is_some();
    let has_group = p.get("group").is_some();
    if has_path && has_component {
        return Err(bad(cmd, "give `path` or `component`, not both"));
    }
    if has_folder && has_group {
        return Err(bad(cmd, "give `folder` or `group`, not both"));
    }
    let path = if has_path { Some(fold_path(s, p, cmd)?) } else { None };
    let component = if has_component {
        let id = p.get("component").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`component` must be a component id"))?;
        if id != 0 && !s.doc.components.iter().any(|c| c.id == id) {
            return Err(bad(cmd, format!("no component {id}")));
        }
        Some(id)
    } else {
        None
    };
    if has_folder {
        let raw = p.get("folder").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`folder` must be bodies, sketches or construction"))?;
        let folder = FOLDERS.into_iter().find(|f| *f == raw).ok_or_else(|| bad(cmd, "`folder` must be bodies, sketches or construction"))?;
        let (prefix, comp) = match (&path, component) {
            (Some(path), _) => (occurrence_fold_key(path), s.occurrence_placement(path)?.component),
            (None, Some(id)) => (format!("c{id}"), id),
            (None, None) => ("c0".to_string(), 0),
        };
        return Ok(FoldScope::Folder { prefix, component: comp, folder, path });
    }
    if has_group {
        let id = p.get("group").and_then(Value::as_u64).map(ObjectId::numbered).ok_or_else(|| bad(cmd, "`group` must be a group id"))?;
        let g = s.doc.browser_group(id).ok_or_else(|| bad(cmd, format!("no group {id}")))?;
        let prefix = match (&path, component) {
            (Some(path), _) => {
                let comp = s.occurrence_placement(path)?.component;
                if comp != g.component {
                    return Err(bad(cmd, format!("group {id} is not in placement at `path`")));
                }
                occurrence_fold_key(path)
            }
            (None, Some(comp)) => {
                if comp != g.component {
                    return Err(bad(cmd, format!("group {id} is not in component {comp}")));
                }
                format!("c{comp}")
            }
            (None, None) => format!("c{}", g.component),
        };
        return Ok(FoldScope::Group { prefix, component: g.component, id, path });
    }
    if let Some(path) = path {
        return Ok(FoldScope::Occurrence(path));
    }
    if let Some(id) = component {
        return Ok(if id == 0 { FoldScope::Tree } else { FoldScope::Component(id) });
    }
    Ok(FoldScope::Tree)
}

/// The rows under each component, common to every placement of it. Read the
/// timeline, groups and body owners once, even for thousands of copies.
#[derive(Default)]
struct ComponentRows<'a> {
    folders: BTreeSet<&'static str>,
    /// Each group and the folder it is in.
    groups: Vec<(ObjectId, &'a str)>,
    sketches: Vec<u64>,
    features: bool,
}

fn component_rows(s: &Session) -> BTreeMap<u64, ComponentRows<'_>> {
    let mut rows = BTreeMap::<u64, ComponentRows<'_>>::new();
    for component in s.doc.body_owners(&s.model.state()) {
        rows.entry(component).or_default().folders.insert("bodies");
    }
    for g in &s.doc.browser_groups {
        let row = rows.entry(g.component).or_default();
        row.groups.push((g.id, g.folder.as_str()));
        if let Some(folder) = FOLDERS.into_iter().find(|folder| *folder == g.folder) {
            row.folders.insert(folder);
        }
    }
    for f in &s.doc.features {
        let row = rows.entry(f.component).or_default();
        if let FeatureKind::Sketch { sketch, .. } = &f.kind {
            row.folders.insert("sketches");
            if sketch_has_children(sketch) {
                row.sketches.push(f.id);
            }
        } else {
            row.features = true;
        }
        if f.kind.is_construction() {
            row.folders.insert("construction");
        }
    }
    rows
}

fn sketch_has_children(sketch: &solidcraft_sketch::Sketch) -> bool {
    !sketch.patterns.is_empty() || !sketch.links.is_empty() || !sketch.groups.is_empty()
}

fn group_visible(s: &Session, prefix: &str, id: ObjectId) -> bool {
    !std::iter::successors(Some(id), |id| s.doc.browser_group(*id).and_then(|g| g.parent))
        .take(solidcraft_doc::MAX_GROUP_NESTING + 1)
        .any(|id| s.folder_hidden(&format!("{prefix}/g{id}")))
}

fn sketch_row_visible(s: &Session, prefix: &str, component: u64, path: Option<&[u64]>, id: u64) -> bool {
    if path.is_some_and(|p| !s.occurrence_visible(p)) {
        return false;
    }
    !s.item_folder_hidden(prefix, component, "sketches", &id.to_string())
        && !s.sketch_hidden(id, path)
        && (s.active_sketch == Some(id)
            || s.feature_edit_sketch == Some(id)
            || s.visibility.shown_sketches.contains(&id)
            || !crate::view::sketch_consumed(s, id))
}

fn collect_folder_keys(
    s: &Session,
    prefix: &str,
    component: u64,
    folder: &str,
    path: Option<&[u64]>,
    mode: FoldMode,
    keys: &mut FoldKeys<'_>,
) -> Result<()> {
    let visible_only = mode == FoldMode::ExpandVisible;
    let placement_visible = !visible_only || path.is_none_or(|p| s.occurrence_visible(p));
    let folder_key = format!("{prefix}/{folder}");
    let folder_visible = placement_visible && (!visible_only || !s.folder_hidden(&folder_key));
    keys.add_open_or_close(folder_key, folder_visible)?;
    for g in s.doc.browser_groups.iter().filter(|g| g.component == component && g.folder == folder) {
        let open = folder_visible && (!visible_only || group_visible(s, prefix, g.id));
        keys.add_open_or_close(format!("{prefix}/g{}", g.id), open)?;
    }
    if folder == "sketches" {
        let occurrence = prefix.starts_with("o:");
        for f in s.doc.features.iter().filter(|f| f.component == component) {
            if let FeatureKind::Sketch { sketch, .. } = &f.kind
                && sketch_has_children(sketch)
            {
                let key = if occurrence { format!("{prefix}/s:{}/patterns", f.id) } else { format!("s:{}/patterns", f.id) };
                let open = folder_visible && (!visible_only || sketch_row_visible(s, prefix, component, path, f.id));
                keys.add_open_or_close(key, open)?;
            }
        }
    }
    Ok(())
}

fn collect_group_keys(
    s: &Session,
    prefix: &str,
    component: u64,
    id: ObjectId,
    path: Option<&[u64]>,
    mode: FoldMode,
    keys: &mut FoldKeys<'_>,
) -> Result<()> {
    let visible_only = mode == FoldMode::ExpandVisible;
    let placement_visible = !visible_only || path.is_none_or(|p| s.occurrence_visible(p));
    let folder_visible = !visible_only || s.doc.browser_group(id).is_some_and(|g| !s.folder_hidden(&format!("{prefix}/{}", g.folder)));
    let mut sketch_ids = BTreeSet::new();
    let mut occurrence_ids = BTreeSet::new();
    for g in s.doc.browser_groups.iter().filter(|g| g.component == component && s.doc.group_within(g.id, id)) {
        let open = placement_visible && folder_visible && (!visible_only || group_visible(s, prefix, g.id));
        keys.add_open_or_close(format!("{prefix}/g{}", g.id), open)?;
        if g.folder == "sketches" {
            for key in g.item_keys() {
                if let Ok(fid) = key.parse::<u64>() {
                    sketch_ids.insert(fid);
                }
            }
        } else if g.folder == "components" {
            for key in g.item_keys() {
                if let Ok(oid) = key.parse::<u64>() {
                    occurrence_ids.insert(oid);
                }
            }
        }
    }
    if !sketch_ids.is_empty() {
        let occurrence = prefix.starts_with("o:");
        for f in s.doc.features.iter().filter(|f| f.component == component && sketch_ids.contains(&f.id)) {
            if let FeatureKind::Sketch { sketch, .. } = &f.kind
                && sketch_has_children(sketch)
            {
                let key = if occurrence { format!("{prefix}/s:{}/patterns", f.id) } else { format!("s:{}/patterns", f.id) };
                let open = placement_visible && folder_visible && (!visible_only || sketch_row_visible(s, prefix, component, path, f.id));
                keys.add_open_or_close(key, open)?;
            }
        }
    }
    if !occurrence_ids.is_empty() {
        let base_path: Option<Vec<u64>> = if prefix == "c0" {
            Some(Vec::new())
        } else {
            prefix.strip_prefix("o:").and_then(|ids| ids.split('/').map(|id| id.parse::<u64>().ok()).collect())
        };
        if let Some(base) = base_path {
            let tables = FoldTables::new(s);
            for oid in occurrence_ids {
                if base.contains(&oid) || base.len() >= 64 {
                    continue;
                }
                let mut child = Vec::with_capacity(base.len() + 1);
                child.extend_from_slice(&base);
                child.push(oid);
                if s.occurrence_placement(&child).is_ok() {
                    walk_fold_in(s, &tables, &child, false, mode, keys)?;
                }
            }
        }
    }
    Ok(())
}

fn collect_annotation_keys(s: &Session, component: u64, mode: FoldMode, keys: &mut FoldKeys<'_>) -> Result<()> {
    let planes: Vec<_> = s.doc.annotations.planes.iter().filter(|p| p.component == component).collect();
    let has_unattached_notes =
        s.doc.notes.iter().any(|n| {
            n.component == component && n.plane.filter(|id| s.doc.annotations.plane(*id).is_some_and(|p| p.component == component)).is_none()
        });
    let has_welds = component == 0 && s.doc.welds.iter().any(|r| r.symbol.is_some() || r.settings.symbol().is_ok());
    if planes.is_empty() && !has_unattached_notes && !has_welds {
        return Ok(());
    }
    let visible_only = mode == FoldMode::ExpandVisible;
    let folder_key = format!("c{component}/annotations");
    let folder_visible = !visible_only || !s.folder_hidden(&folder_key);
    keys.add_open_or_close(folder_key, folder_visible)?;
    for plane in planes {
        let has_children =
            !plane.datums.is_empty() || !plane.frames.is_empty() || s.doc.notes.iter().any(|n| n.component == component && n.plane == Some(plane.id));
        if !has_children {
            continue;
        }
        keys.add_open_or_close(format!("annotation_plane:{}", plane.id), folder_visible && (!visible_only || !plane.hidden))?;
    }
    if has_unattached_notes {
        let key = format!("c{component}/annotations/notes");
        let open = folder_visible && (!visible_only || !s.folder_hidden(&key));
        keys.add_open_or_close(key, open)?;
    }
    if has_welds {
        let key = "c0/annotations/welds".to_string();
        let open = folder_visible && (!visible_only || !s.folder_hidden(&key));
        keys.add_open_or_close(key, open)?;
    }
    Ok(())
}

fn collect_component_keys(
    s: &Session,
    prefix: &str,
    component: u64,
    rows: Option<&ComponentRows<'_>>,
    path: Option<&[u64]>,
    root_extras: bool,
    mode: FoldMode,
    keys: &mut FoldKeys<'_>,
) -> Result<()> {
    let visible_only = mode == FoldMode::ExpandVisible;
    keys.add_open(prefix.to_string())?;
    let occurrence = prefix.starts_with("o:");
    if occurrence {
        let key = format!("{prefix}/origin");
        if visible_only && s.folder_hidden(&key) {
            keys.add_close(key)?;
        } else {
            keys.add_closed(key)?;
        }
    } else {
        collect_annotation_keys(s, component, mode, keys)?;
    }
    if let Some(rows) = rows {
        for folder in &rows.folders {
            let key = format!("{prefix}/{folder}");
            let open = !visible_only || !s.folder_hidden(&key);
            keys.add_open_or_close(key, open)?;
        }
        for (id, folder) in &rows.groups {
            let open = !visible_only || (!s.folder_hidden(&format!("{prefix}/{folder}")) && group_visible(s, prefix, *id));
            keys.add_open_or_close(format!("{prefix}/g{id}"), open)?;
        }
        if rows.features {
            let key = format!("{prefix}/features");
            if visible_only {
                keys.add_close(key)?;
            } else {
                keys.add_closed(key)?;
            }
        }
        for id in &rows.sketches {
            let key = if occurrence { format!("{prefix}/s:{id}/patterns") } else { format!("s:{id}/patterns") };
            keys.add_open_or_close(key, !visible_only || sketch_row_visible(s, prefix, component, path, *id))?;
        }
    }
    if root_extras {
        if visible_only {
            keys.add_close("docsettings".into())?;
            keys.add_close("namedviews".into())?;
            if s.visibility.origin_hidden == Some(true) {
                keys.add_close("origin".into())?;
            } else {
                keys.add_closed("origin".into())?;
            }
        } else {
            keys.add_closed("docsettings".into())?;
            keys.add_closed("namedviews".into())?;
            keys.add_closed("origin".into())?;
        }
        // Named Selections and Exploded Views start open: Expand All and Collapse All fold them
        // like the other root folders (#35493). Expand All Visible leaves them as they are.
        if !visible_only {
            if !s.doc.named_selections.is_empty() {
                keys.open.insert("namedselections".into());
            }
            if !s.doc.assembly.exploded.is_empty() || !s.exploded.is_empty() {
                keys.open.insert("explodedviews".into());
            }
        }
        if !s.doc.canvases.is_empty() {
            keys.add_open_or_close("canvases".into(), !visible_only || !s.folder_hidden("c0/canvases"))?;
        }
        if !s.doc.point_clouds.is_empty() {
            keys.add_open_or_close("point_clouds".into(), !visible_only || !s.folder_hidden(crate::view::POINT_CLOUDS_FOLDER))?;
        }
        if !s.doc.assembly.joints.is_empty() {
            keys.add_open_or_close("c0/joints".into(), !visible_only || !s.folder_hidden("c0/joints"))?;
        }
        if !s.section.is_empty() || !s.section_hidden.is_empty() {
            keys.add_open_or_close("analysis".into(), !visible_only || s.section_folder.is_none())?;
        }
    }
    Ok(())
}

/// What [`walk_fold_in`] looks up, read from the design once: a folder of components walks each of them.
struct FoldTables<'a> {
    /// The placements in each component: the placement and the component it places.
    children: BTreeMap<u64, Vec<(u64, u64)>>,
    rows: BTreeMap<u64, ComponentRows<'a>>,
}

impl<'a> FoldTables<'a> {
    fn new(s: &'a Session) -> Self {
        let mut children: BTreeMap<u64, Vec<(u64, u64)>> = BTreeMap::new();
        for o in &s.doc.occurrences {
            children.entry(o.parent).or_default().push((o.id, o.component));
        }
        Self { children, rows: component_rows(s) }
    }
}

/// Every placement row from `start` down, at every level, as the browser lists them: a
/// component's placements under each placement of it, an id already on the path left out. The
/// walk reads the design's placements only, so one placement whose transform or component is
/// broken neither stops the fold nor costs a world placement per row (#11866).
fn walk_fold(s: &Session, start: &[u64], root_extras: bool, mode: FoldMode, keys: &mut FoldKeys<'_>) -> Result<()> {
    walk_fold_in(s, &FoldTables::new(s), start, root_extras, mode, keys)
}

fn walk_fold_in(s: &Session, tables: &FoldTables<'_>, start: &[u64], root_extras: bool, mode: FoldMode, keys: &mut FoldKeys<'_>) -> Result<()> {
    let start_component = if start.is_empty() { 0 } else { s.occurrence_placement(start)?.component };
    let FoldTables { children, rows } = tables;
    // Keep only the current path and one child cursor per level. A wide assembly
    // repeated down a deep branch must not queue copies of every descendant path.
    let mut path = start.to_vec();
    let mut stack = vec![(start_component, 0usize)];
    while let Some((component, next)) = stack.last_mut() {
        if *next == 0 {
            keys.placements_left = keys
                .placements_left
                .checked_sub(1)
                .ok_or_else(|| bad(keys.cmd, format!("expand/collapse exceeds {MAX_FOLD_PLACEMENTS} placements")))?;
            let prefix = if path.is_empty() { "c0".to_string() } else { occurrence_fold_key(&path) };
            if mode == FoldMode::ExpandVisible && !path.is_empty() && !s.occurrence_visible(&path) {
                // A hidden placement closes, and nothing under it is listed.
                keys.add_close(prefix)?;
                stack.pop();
                path.pop();
                continue;
            }
            let placed = (!path.is_empty()).then_some(path.as_slice());
            collect_component_keys(s, &prefix, *component, rows.get(component), placed, root_extras && path.is_empty(), mode, keys)?;
        }
        let Some(&(id, child)) = children.get(component).and_then(|list| list.get(*next)).filter(|_| path.len() < 64) else {
            stack.pop();
            path.pop();
            continue;
        };
        *next += 1;
        if !path.contains(&id) {
            path.push(id);
            stack.push((child, 0));
        }
    }
    Ok(())
}

fn fold_tree(s: &mut Session, p: &Value, mode: FoldMode, cmd: &str) -> Result<Value> {
    let scope = fold_scope(s, p, cmd)?;
    let mut keys = FoldKeys::new(cmd);
    match &scope {
        FoldScope::Component(id) => collect_component_keys(s, &format!("c{id}"), *id, component_rows(s).get(id), None, false, mode, &mut keys)?,
        FoldScope::Tree => walk_fold(s, &[], true, mode, &mut keys)?,
        FoldScope::Occurrence(path) => walk_fold(s, path, false, mode, &mut keys)?,
        FoldScope::Folder { prefix, component, folder, path } => {
            collect_folder_keys(s, prefix, *component, folder, path.as_deref(), mode, &mut keys)?;
        }
        FoldScope::Group { prefix, component, id, path } => collect_group_keys(s, prefix, *component, *id, path.as_deref(), mode, &mut keys)?,
    }
    let open = mode != FoldMode::CollapseAll;
    if !open {
        // Collapse All folds what is under the clicked row; the row itself stays open.
        let own = match &scope {
            FoldScope::Tree => "c0".to_string(),
            FoldScope::Component(id) => format!("c{id}"),
            FoldScope::Occurrence(path) => occurrence_fold_key(path),
            FoldScope::Folder { prefix, folder, .. } => format!("{prefix}/{folder}"),
            FoldScope::Group { prefix, id, .. } => format!("{prefix}/g{id}"),
        };
        keys.open.remove(&own);
    }
    let (open_by_default, closed_by_default, close) =
        (keys.open.into_iter().collect(), keys.closed.into_iter().collect(), keys.close.into_iter().collect());
    reply(cmd, BrowserFoldResult { open, open_by_default, closed_by_default, close, param_warnings: Vec::new() })
}

fn expand_all(s: &mut Session, p: &Value) -> Result<Value> {
    fold_tree(s, p, FoldMode::ExpandAll, "browser.expand_all")
}

fn expand_visible(s: &mut Session, p: &Value) -> Result<Value> {
    fold_tree(s, p, FoldMode::ExpandVisible, "browser.expand_visible")
}

fn collapse_all(s: &mut Session, p: &Value) -> Result<Value> {
    fold_tree(s, p, FoldMode::CollapseAll, "browser.collapse_all")
}

/// `features` (and `path`) of `browser.visibility`: the bodies those features made (#5099).
fn feature_items(s: &Session, p: &Value, cmd: &str) -> Result<Vec<Shown>> {
    let keys = keys(p, "features", cmd)?;
    if keys.is_empty() {
        return Err(bad(cmd, "`features` must list feature ids or names"));
    }
    let mut ids = Vec::with_capacity(keys.len());
    let mut component = None;
    // An id first, as before; a name by the rule every name lookup follows (#11258, #28953),
    // among the features that can be given here, so a name several of them share is refused with
    // their ids, never read as the first of them.
    let not_sketch = |f: &solidcraft_doc::Feature| !matches!(f.kind, FeatureKind::Sketch { .. });
    for k in &keys {
        let named = match k.parse::<u64>().ok().and_then(|id| s.doc.feature(id)) {
            Some(f) => Some(f),
            None => s.doc.find_one_feature_in(k, Some(s.active_component), not_sketch).map_err(|ids| {
                let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
                bad(cmd, format!("several features are called `{k}` (ids {ids}): give the feature's id"))
            })?,
        };
        let f = named.or_else(|| s.doc.find_feature(k)).ok_or_else(|| bad(cmd, format!("no feature `{k}`")))?;
        if matches!(f.kind, FeatureKind::Sketch { .. }) {
            return Err(bad(cmd, format!("`{k}` is a sketch: give it in `items`")));
        }
        ids.push(f.id);
        component = Some(f.component);
    }
    let path = match p.get("path") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let path = v
                .as_array()
                .filter(|a| a.len() <= 64)
                .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
                .ok_or_else(|| bad(cmd, "`path` must list at most 64 occurrence ids"))?;
            // A known path can be valid even when the bounded walk stops before this copy.
            let placement = s.doc.path_placement(&path).ok_or_else(|| bad(cmd, "no placement at `path`"))?;
            if ids.iter().any(|id| s.doc.feature(*id).is_some_and(|f| f.component != placement.0)) {
                return Err(bad(cmd, "`path` must be a placement of the features' component"));
            }
            Some((component.unwrap_or(placement.0), path))
        }
    };
    let bodies = s.feature_bodies(&ids, path.as_ref().map(|(c, at)| (*c, at.as_slice())));
    if bodies.is_empty() {
        return Err(bad(cmd, "those features made no bodies that are in the design now (a feature that changes bodies shows and hides with them)"));
    }
    Ok(bodies.into_iter().map(Shown::Body).collect())
}

fn document_units(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "document.units";
    let u = match p.get("units") {
        None => return Err(bad(cmd, "`units` is required")),
        Some(Value::String(u)) if crate::schema::browser::DESIGN_UNITS.contains(&u.as_str()) => u.as_str(),
        Some(other) => return Err(bad(cmd, format!("`units` {}", crate::schema::browser::DesignUnits::refusal(other)))),
    };
    let old = s.doc.units.clone();
    let reply = |kept: Vec<String>, left: Vec<String>, needs_attention: Vec<u64>| {
        let warning = (!left.is_empty())
            .then(|| format!("read in `{u}` now, not in `{old}`, so the size may differ: {}; give the numbers a unit", left.join(", ")));
        serde_json::to_value(DocumentUnitsResult { units: u.to_string(), kept, needs_attention, warning, param_warnings: Vec::new() })
            .map_err(|e| bad(cmd, e.to_string()))
    };
    if old == u {
        return reply(Vec::new(), Vec::new(), Vec::new());
    }
    // What the geometry reads: every feature's length inputs.
    let matched_configuration = s.doc.configuration_matches().then(|| s.doc.configs.active.clone()).flatten();
    let before = s.doc.length_inputs();
    let solved = s.solved_sketches();
    let was = s.doc.clone();
    s.doc_mut().units = u.to_string();
    // Unit-less user parameters holding a bare number read it in the design's units where they
    // stand for lengths. If any input moved, those numbers keep the old unit, written out.
    let same = |a: &[Option<f64>]| {
        a.iter().zip(&before).filter(|(x, y)| matches!((x, y), (Some(x), Some(y)) if (x - y).abs() <= 1e-9 * y.abs().max(1.0))).count()
    };
    let after = s.doc.length_inputs();
    let mut kept = Vec::new();
    if same(&after) < before.len() {
        let bare: Vec<(String, String)> = s
            .doc
            .params
            .iter()
            .filter(|p| !p.model && p.unit.is_empty() && solidcraft_doc::expr::is_bare_number(&p.expr))
            .map(|p| (p.name.clone(), p.expr.trim().to_string()))
            .collect();
        for (name, e) in bare {
            let now = same(&s.doc.length_inputs());
            let probe = {
                let mut d = (*s.doc).clone();
                let _ = d.change_param(&name, &format!("{e} {old}"), Some(&old), None);
                same(&d.length_inputs())
            };
            // Only when writing the old unit puts more inputs back where they were.
            if probe > now {
                s.doc_mut().change_param(&name, &format!("{e} {old}"), Some(&old), None)?;
                kept.push(name);
            }
        }
    }
    // A sum or a parameter with no unit typed straight into a feature (`10/2`, `w+1`) keeps the
    // old unit too.
    let values = s.doc.param_values().0;
    let mut left: Vec<String> = Vec::new();
    let rewritten: Vec<(u64, solidcraft_doc::FeatureKind)> = s
        .doc
        .features
        .iter()
        .filter_map(|f| {
            let mut kind = f.kind.clone();
            let (changed, unkept) = super::clipboard_foreign::keep_length_units(&mut kind, &old, &values);
            left.extend(unkept.iter().map(|e| format!("`{e}` of {}", f.name)));
            changed.then_some((f.id, kind))
        })
        .collect();
    for (id, kind) in rewritten {
        s.doc_mut().feature_mut(id).ok_or_else(|| bad(cmd, "missing feature"))?.kind = kind;
    }
    // A plain number in an equation curve follows the unit (#9333): the reply says so (#43637).
    let values = s.doc.evaluation_values();
    for f in &s.doc.features {
        if let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &f.kind
            && sketch.equations.iter().any(|eq| solidcraft_doc::sketch_equation::differs_in(&values, eq, &old))
        {
            left.push(format!("the equation curve of {}", f.name));
        }
    }
    left.extend(parameters_read_in_the_unit(&was, &s.doc));
    s.doc_mut().preserve_configuration_units(&old, &kept, &|cell, values| super::clipboard_foreign::cell_with_unit(cell, &old, values));
    if let Some(row) = matched_configuration {
        s.doc_mut().apply_configuration(row.as_str())?;
    }
    // The open Edit Face is no feature yet: its moves keep their size too.
    if let Some(form) = s.forms_prototype.as_deref_mut() {
        form.keep_driven_units(&was, &s.doc)?;
    }
    s.settle_value_edit(&solved)?;
    // A component that has chosen no standard takes the other one's rules with the units.
    let needs_attention = was.annotations.newly_refused(&old, &s.doc.annotations, u);
    reply(kept, left, needs_attention)
}

/// The parameters whose own formula reads a plain number in the design's unit, so that their value is
/// another in `now` than it was in `was`, each with what uses it: `(w + 1) / 1 mm`, a number, or an area
/// (a length has a unit of its own to be read in). One that nothing uses is left out.
fn parameters_read_in_the_unit(was: &solidcraft_doc::Document, now: &solidcraft_doc::Document) -> Vec<String> {
    use solidcraft_doc::{ParamUser, expr};
    let scale = |doc: &solidcraft_doc::Document| expr::unit_info(expr::length_unit_or_mm(&doc.units)).map_or(1.0, |(_, scale)| scale);
    let values = now.param_values().0;
    let look = |name: &str| values.get(name).copied().ok_or_else(|| solidcraft_doc::DocError::Expr(format!("unknown parameter {name}")));
    let differs = |def: &expr::ParamDef| {
        let read = |doc: &solidcraft_doc::Document| expr::eval_def(def, &look, scale(doc)).ok().map(|value| value.v);
        matches!((read(was), read(now)), (Some(a), Some(b)) if (a - b).abs() > 1e-9 * a.abs().max(1.0))
    };
    let mut out = Vec::new();
    for p in &now.params {
        if !differs(&expr::ParamDef { name: p.name.clone(), expr: p.expr.clone(), unit: p.unit.clone() }) {
            continue;
        }
        // What reads it, through other parameters too.
        let (mut names, mut users): (Vec<String>, Vec<String>) = (vec![p.name.clone()], Vec::new());
        let mut next = 0;
        while let Some(name) = names.get(next).cloned() {
            next += 1;
            // A feature's own input (`d1`) is a parameter to `param_readers`: the feature is what it is for.
            for f in now.features.iter().filter(|f| f.param_names.contains(&name)) {
                if !users.contains(&f.name) {
                    users.push(f.name.clone());
                }
            }
            for user in now.param_readers(&name) {
                let (list, user) = match user {
                    ParamUser::Parameter { name } => (&mut names, name),
                    ParamUser::Feature { name, .. } | ParamUser::Dimension { name, .. } => (&mut users, name),
                    other => (&mut users, other.describe()),
                };
                if !list.contains(&user) {
                    list.push(user);
                }
            }
        }
        if !users.is_empty() {
            out.push(format!("`{}` of the parameter {} (used by {})", p.expr, p.name, users.join(", ")));
        }
    }
    out
}

fn document_certify_geometry(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "document.certify_geometry";
    let on = p.get("on").and_then(Value::as_bool).ok_or_else(|| bad(cmd, "`on` must be true or false"))?;
    if s.doc.certify_geometry != on {
        s.doc_mut().certify_geometry = on;
        s.refresh();
    }
    serde_json::to_value(DocumentCertifyGeometryResult { on, param_warnings: Vec::new() }).map_err(|e| bad(cmd, e.to_string()))
}

/// Whether a camera says which frame its angles are in: a `frame` key, `null` (no design frame:
/// the up axis) included, as every camera the view commands and `ui.camera` give back has. A
/// camera with no `frame` key is written by hand and means the design's current frame
/// ([`solidcraft_viewport::stated_frame`]; the forms below refuse a bad `frame`).
fn has_frame(c: &Value) -> bool {
    c.get("frame").is_some()
}

/// The current view `view.frame` reads, as the handler reads it (and `FrameCamera`, its contract
/// type): a camera of finite numbers with a positive distance and whether it names its frame, or
/// the message the handler refuses it with.
pub(crate) fn frame_camera_form(c: &Value) -> std::result::Result<(solidcraft_viewport::Camera, bool), String> {
    solidcraft_viewport::stated_frame(c)?;
    let cam: solidcraft_viewport::Camera = serde_json::from_value(c.clone()).map_err(|e| format!("bad camera: {e}"))?;
    if !cam.is_valid() {
        return Err(camera_problem(&cam));
    }
    Ok((cam, has_frame(c)))
}

/// A camera `view.save` keeps, as the handler reads it (and `ViewCamera`, its contract type): a
/// [`solidcraft_doc::NamedView`] of finite numbers with a positive distance, or the message the
/// handler refuses it with.
pub(crate) fn saved_view_form(c: &Value) -> std::result::Result<solidcraft_doc::NamedView, String> {
    solidcraft_viewport::stated_frame(c)?;
    let v: solidcraft_doc::NamedView = serde_json::from_value(c.clone()).map_err(|e| format!("bad camera: {e}"))?;
    let values = [v.target.x, v.target.y, v.target.z, v.yaw, v.pitch, v.distance, v.fov, v.roll];
    if !(values.iter().all(|x| x.is_finite()) && v.distance > 0.0) {
        return Err("the camera must be finite with a positive distance".into());
    }
    // Within what a design file may hold, or the design would save and not open again.
    if values.iter().any(|x| x.abs() > solidcraft_doc::format::MAX_REAL) {
        return Err("the camera's values must be within ±1e9".into());
    }
    Ok(v)
}

/// The camera `view.apply` turns to for a `camera` it is given, as the handler reads it (and
/// `ApplyCamera`, its contract type), or the message the handler refuses it with.
pub(crate) fn applied_camera_form(c: &Value) -> std::result::Result<solidcraft_viewport::Camera, String> {
    if has_eye(c) {
        return eye_camera_form(c);
    }
    if c.get("position").is_some() && !has_orbit_angles(c) {
        return Err("camera `position` is not read: give the point the camera looks from as `eye`, with `target`".into());
    }
    if c.get("up").is_some() {
        return Err("camera `up` is not supported: the up axis comes from the design settings".into());
    }
    solidcraft_viewport::stated_frame(c)?;
    let roll = match c.get("roll") {
        Some(value) => value.as_f64().filter(|r| r.is_finite()).ok_or("camera `roll` must be a finite number in radians")?,
        None => 0.0,
    };
    let v: solidcraft_doc::NamedView = serde_json::from_value(c.clone()).map_err(|e| format!("bad camera: {e}"))?;
    // Past a pole the same view has other angles; the orbit would snap it back (#6032).
    if !(v.pitch.abs() <= std::f64::consts::FRAC_PI_2 + 1e-9) {
        return Err("camera `pitch` must be within ±π/2 radians (±90°)".into());
    }
    let cam = solidcraft_viewport::Camera { roll: roll.clamp(-std::f64::consts::PI, std::f64::consts::PI), ..camera_of(&v) };
    if !usable_camera(&cam) {
        return Err(camera_problem(&cam));
    }
    Ok(cam)
}

/// Whether a camera is placed by the point it looks from ([`eye_camera_form`]).
fn has_eye(c: &Value) -> bool {
    c.get("eye").is_some() && !has_orbit_angles(c)
}

/// A complete angle form keeps its original interpretation even with extra camera metadata.
fn has_orbit_angles(c: &Value) -> bool {
    ["target", "yaw", "pitch", "distance"].iter().all(|key| c.get(*key).is_some())
}

/// A camera given by the point it looks from: `eye` and `target` in world mm, the screen's up
/// leaning to `up` (a world direction; default: the world's +Z, as `roll` 0) or turned by `roll`,
/// and `fov`. Its angles come out about the world's Z-up axes (`frame: null`); `view.apply`
/// expresses them in the design's frame or viewport up axis, keeping the view. Agents think
/// of a camera this way, and the angles the other form wants are easy to get
/// wrong (degrees for radians, the sign of the yaw).
fn eye_camera_form(c: &Value) -> std::result::Result<solidcraft_viewport::Camera, String> {
    use cad_geom::view_orientation::{EyeRefusal, eye_angles};
    for key in ["yaw", "pitch", "distance", "frame"] {
        if c.get(key).is_some() {
            return Err(format!("camera `{key}` is not read with `eye`: the eye and the target give the direction and the distance"));
        }
    }
    if c.get("up").is_some() && c.get("roll").is_some() {
        return Err("give camera `up` or `roll`, not both".into());
    }
    let point = |key: &str| -> std::result::Result<cad_values::Vec3, String> {
        let v = c.get(key).ok_or_else(|| format!("camera `{key}` is required with `eye`"))?;
        serde_json::from_value::<cad_values::Vec3>(v.clone())
            .ok()
            .filter(|p| p.is_finite())
            .ok_or_else(|| format!("camera `{key}` must be a point [x, y, z] of finite numbers in mm"))
    };
    let (eye, target) = (point("eye")?, point("target")?);
    let fov = match c.get("fov") {
        Some(value) => value.as_f64().ok_or("camera `fov` must be a number in radians")?,
        None => 0.0,
    };
    let up = match c.get("up") {
        Some(up) => Some(
            serde_json::from_value::<cad_values::Vec3>(up.clone())
                .ok()
                .filter(|u| u.is_finite())
                .ok_or("camera `up` with `eye` must be a world direction [x, y, z]")?,
        ),
        None => None,
    };
    let angles = eye_angles(eye, target, up).map_err(|refusal| match refusal {
        EyeRefusal::EyeOnTarget => "camera `eye` must be away from `target`",
        EyeRefusal::UpAlongSight => "camera `up` must not point along the line from `eye` to `target`",
    })?;
    let roll = match (up, c.get("roll")) {
        (None, Some(value)) => value.as_f64().filter(|r| r.is_finite()).ok_or("camera `roll` must be a finite number in radians")?,
        _ => angles.roll,
    };
    let cam = solidcraft_viewport::Camera {
        target,
        yaw: angles.yaw,
        pitch: angles.pitch,
        distance: angles.distance,
        fov,
        roll: roll.clamp(-std::f64::consts::PI, std::f64::consts::PI),
        frame: None,
        ..Default::default()
    };
    if !usable_camera(&cam) {
        return Err(camera_problem(&cam));
    }
    Ok(cam)
}

/// Why a camera that is not [`usable_camera`] is refused: its field of view, named with its value
/// and the limit, when the camera would be usable at 0 (orthographic), else the numbers or the
/// distance. Every command that takes a camera, and the screenshot tool, give this one rule.
pub(crate) fn camera_problem(cam: &solidcraft_viewport::Camera) -> String {
    if (solidcraft_viewport::Camera { fov: 0.0, ..*cam }).is_valid() {
        format!("camera `fov` is {}, but must be a number from 0 up to, but not including, π radians (0 is orthographic)", cam.fov)
    } else {
        "the camera must be finite with a positive distance".into()
    }
}

/// A camera the viewport can be put at: finite, with a positive distance and a field of view of
/// at least 0.
fn usable_camera(cam: &solidcraft_viewport::Camera) -> bool {
    cam.is_valid() && cam.fov.is_finite() && cam.fov >= 0.0
}

/// The warning a named view gets when `view.apply` turns to something else first for its name, in
/// any letter case, so the saved camera is never reached by that name (#30302). `None` for a name
/// of the view's own.
fn standard_view_name_warning(name: &str) -> Option<String> {
    solidcraft_viewport::StandardView::parse(name)?;
    // `home` goes to the design's own Home view when it keeps one, and to the iso view otherwise.
    Some(if name.eq_ignore_ascii_case("home") {
        format!(
            "`{name}` is the design's Home view first, or the iso view when the design keeps no Home view of its own, so this saved view cannot be restored by its name: give it a name of its own"
        )
    } else {
        format!(
            "`{name}` is also a standard view's name, and view.apply turns to that standard view first, so this saved view cannot be restored by its name: give it a name of its own"
        )
    })
}

fn view_save(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.save";
    let c = p.get("camera").ok_or_else(|| bad(cmd, "`camera` is required"))?;
    let mut v = saved_view_form(c).map_err(|e| bad(cmd, e))?;
    if !has_frame(c) {
        v.frame = s.doc.view_frame;
    }
    // Saved for `view.apply` to go to, as Home is: a view it would refuse (a field of view outside
    // 0 up to π, say) is not kept.
    if !usable_camera(&camera_of(&v)) {
        return Err(bad(cmd, camera_problem(&camera_of(&v))));
    }
    let n = s.doc.named_views.len();
    v.name = match str_(p, "name").map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) if n.chars().count() <= 128 => n.to_string(),
        Some(_) => return Err(bad(cmd, "`name` is too long")),
        None => (n + 1..).map(|k| format!("Named View{k}")).find(|x| !s.doc.named_views.iter().any(|v| v.name == *x)).unwrap_or_default(),
    };
    if n >= 1000 {
        return Err(bad(cmd, "too many named views"));
    }
    let name = v.name.clone();
    let warning = standard_view_name_warning(&name);
    let d = s.doc_mut();
    d.named_views.retain(|x| x.name != name);
    d.named_views.push(v);
    reply(cmd, ViewSaved { view: name, warning, param_warnings: Vec::new() })
}

fn view_set_home(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.set_home";
    let c = p.get("camera").ok_or_else(|| bad(cmd, "`camera` is required"))?;
    let mut v = saved_view_form(c).map_err(|e| bad(cmd, e))?;
    if !has_frame(c) {
        v.frame = s.doc.view_frame;
    }
    // Home must be a camera `view.apply` can go to: a field of view outside 0 up to π is refused
    // here, and the Home kept so far stays.
    if !usable_camera(&camera_of(&v)) {
        return Err(bad(cmd, camera_problem(&camera_of(&v))));
    }
    s.doc_mut().home_view = Some(solidcraft_doc::NamedView { name: String::new(), ..v });
    reply(cmd, ViewHome { home: s.doc.home_view.clone(), param_warnings: Vec::new() })
}

/// `view.reset_home` has something to reset only while the design keeps a Home view of its own.
fn has_home_view(s: &Session) -> std::result::Result<(), String> {
    match s.doc.home_view {
        Some(_) => Ok(()),
        None => Err("the design has no Home view of its own: Home already frames the model from the iso view".into()),
    }
}

fn view_reset_home(s: &mut Session, _p: &Value) -> Result<Value> {
    s.doc_mut().home_view = None;
    reply("view.reset_home", ViewHome { home: None, param_warnings: Vec::new() })
}

/// Most a plane's drawn rectangle reaches from its origin, mm.
const MAX_PLANE_EXTENT: f64 = 1e7;

/// The size a construction plane is drawn at: a rectangle of its own (dragged by its edges and
/// corners in the view), or (`extent: null`) a square that follows the zoom.
fn plane_size(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.plane_size";
    let name = str_(p, "plane").ok_or_else(|| bad(cmd, "`plane` must name a construction plane"))?;
    let id = crate::view::construction_planes(s)
        .into_iter()
        .find(|(_, n, _)| n == name)
        .map(|(id, _, _)| id)
        .ok_or_else(|| bad(cmd, format!("no construction plane `{name}`")))?;
    let extent = match p.get("extent") {
        None => return Err(bad(cmd, "`extent` must be [x0, y0, x1, y1] or null")),
        Some(Value::Null) => None,
        Some(v) => {
            let e: [f64; 4] = serde_json::from_value(v.clone()).map_err(|_| bad(cmd, "`extent` must be [x0, y0, x1, y1] or null"))?;
            if !e.iter().all(|x| x.is_finite() && x.abs() <= MAX_PLANE_EXTENT) || e[2] - e[0] < 1e-3 || e[3] - e[1] < 1e-3 {
                return Err(bad(cmd, "`extent` must be finite, within 10 km of the plane's origin, with x1 > x0 and y1 > y0"));
            }
            Some(e)
        }
    };
    if s.doc.plane_extents.get(&id).copied() == extent {
        return Err(bad(cmd, "the plane already has that size"));
    }
    let d = s.doc_mut();
    match extent {
        Some(e) => d.plane_extents.insert(id, e),
        None => d.plane_extents.remove(&id),
    };
    reply(cmd, PlaneSized { plane: name.to_string(), extent, param_warnings: Vec::new() })
}

fn view_frame(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_viewport::{FrameFace, StandardView, ViewFrame};
    let cmd = "view.frame";
    // Read through the contract type, so a wrong-typed `reset` or `set` is refused with the
    // check's message at every check level, not read as left out.
    let params: ViewFrameParams = crate::schema::read(cmd, p)?;
    let reset = params.reset.unwrap_or(false);
    let (frame, view) = match (params.set, reset) {
        (Some(_), true) => return Err(bad(cmd, "give `set` or `reset`, not both")),
        (None, false) => return Err(bad(cmd, "`set` (front|top) or `reset: true` is required")),
        (None, true) => (None, StandardView::Iso),
        (Some(FrameFaceParam(face)), false) => {
            let view = match face {
                FrameFace::Front => StandardView::Front,
                FrameFace::Top => StandardView::Top,
            };
            let c = params.camera.ok_or_else(|| bad(cmd, "`camera` (the current view) is required"))?;
            let cam =
                if c.framed { c.camera.in_frame(s.doc.view_frame) } else { solidcraft_viewport::Camera { frame: s.doc.view_frame, ..c.camera } };
            let frame = ViewFrame::set_from_view(&cam, face)
                .ok_or_else(|| bad(cmd, "the view is midway between two faces: turn it to look straight at one"))?;
            (Some(frame), view)
        }
    };
    if s.doc.view_frame != frame {
        s.doc_mut().view_frame = frame;
    }
    // The viewport turns to the face that was set, or to Home after a reset.
    let mut cam = match params.camera {
        Some(c) => c.camera,
        None => crate::view::home_camera(s)?,
    };
    cam.frame = frame;
    cam.set_view(view);
    if reset {
        cam.fit(&solidcraft_render::view_bounds(&crate::view::bounds(s)?));
    }
    s.camera = Some(cam);
    let axis = |v: cad_values::Vec3| [v.x, v.y, v.z];
    let result = match frame {
        Some(f) => ViewFrameResult::Set { front: axis(f.front()), top: axis(f.top()), camera: cam, param_warnings: Vec::new() },
        None => ViewFrameResult::Reset { frame: (), camera: cam, param_warnings: Vec::new() },
    };
    reply(cmd, result)
}

fn view_apply(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.apply";
    let cam = match (str_(p, "view"), p.get("camera")) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give `view` or `camera`, not both")),
        (None, None) => return Err(bad(cmd, "`view` (a name) or `camera` is required")),
        // A camera given without a `frame` key is read in the design's own frame; one with a
        // `frame` (null: no design frame) is turned into it, keeping the view it shows. So is one
        // given by its `eye`, whose angles are about the world's axes.
        (None, Some(c)) => {
            let cam = applied_camera_form(c).map_err(|e| bad(cmd, e))?;
            if has_eye(c) {
                cam.in_frame(s.doc.view_frame).in_up_axis(s.view_up_axis)
            } else if has_frame(c) {
                cam.in_frame(s.doc.view_frame)
            } else {
                solidcraft_viewport::Camera { frame: s.doc.view_frame, ..cam }
            }
        }
        (Some(name), None) => match crate::view::home_view(s).filter(|_| name.eq_ignore_ascii_case("home")) {
            // The design's own Home view, when it keeps one (#19972).
            Some(home) => home,
            // Standard view names come first, as in the browser's Named Views folder.
            None => match solidcraft_viewport::StandardView::parse(name) {
                Some(sv) => {
                    let mut c = crate::view::home_camera(s)?;
                    c.set_view(sv);
                    c.fit(&solidcraft_render::view_bounds(&crate::view::bounds(s)?));
                    c
                }
                None => s
                    .doc
                    .named_views
                    .iter()
                    .find(|v| v.name == name)
                    .map(|v| camera_of(v).in_frame(s.doc.view_frame))
                    .ok_or_else(|| bad(cmd, format!("no named view `{name}`")))?,
            },
        },
    };
    if !usable_camera(&cam) {
        return Err(bad(cmd, camera_problem(&cam)));
    }
    s.camera = Some(cam);
    reply(cmd, CameraReply { camera: cam, param_warnings: Vec::new() })
}

/// The full orbit camera of a named view, including its saved roll and up direction.
pub fn camera_of(v: &solidcraft_doc::NamedView) -> solidcraft_viewport::Camera {
    solidcraft_viewport::Camera {
        target: v.target,
        yaw: v.yaw,
        pitch: v.pitch,
        distance: v.distance,
        fov: v.fov,
        roll: v.roll,
        up: v.up,
        frame: v.frame,
    }
}

fn view_index(s: &Session, p: &Value, cmd: &str) -> Result<usize> {
    let k = str_(p, "view").ok_or_else(|| bad(cmd, "`view` must be a view name"))?;
    s.doc.named_views.iter().position(|v| v.name == k).ok_or_else(|| bad(cmd, format!("no named view `{k}`")))
}

fn view_rename(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.rename";
    let i = view_index(s, p, cmd)?;
    let name = str_(p, "name")
        .map(str::trim)
        .filter(|n| !n.is_empty() && n.chars().count() <= 128)
        .ok_or_else(|| bad(cmd, "`name` must be 1…128 characters"))?;
    if s.doc.named_views.iter().enumerate().any(|(j, v)| j != i && v.name == name) {
        return Err(bad(cmd, format!("another view is called `{name}`")));
    }
    if let Some(v) = s.doc_mut().named_views.get_mut(i) {
        v.name = name.to_string();
    }
    let warning = standard_view_name_warning(name);
    reply(cmd, ViewRenamed { view: name.to_string(), warning, param_warnings: Vec::new() })
}

fn view_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "view.delete";
    let i = view_index(s, p, cmd)?;
    let v = s.doc_mut().named_views.remove(i);
    reply(cmd, ViewDeleted { deleted: v.name, param_warnings: Vec::new() })
}

fn view_list(s: &mut Session, _p: &Value) -> Result<Value> {
    reply("view.list", ViewListResult { views: s.doc.named_views.clone(), param_warnings: Vec::new() })
}

/// The keys whose strings name bodies, alone or in a list (`body`, `targets`…), at any depth of a
/// feature: its own fields and the face, edge and link references inside it.
const BODY_KEYS: [&str; 7] = ["body", "bodies", "member", "target", "target_bodies", "targets", "tools"];

/// Replace body names matching `renames` where a string names a body (the value of one of
/// [`BODY_KEYS`]); other strings equal to them (sketch text, plane and feature names,
/// expressions) stay. True when something changed.
fn replace_body_names(v: &mut Value, renames: &BTreeMap<String, String>, names_body: bool, depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    match v {
        Value::String(s) if names_body => {
            if let Some(new) = renames.get(s.as_str()) {
                *s = new.clone();
                true
            } else {
                false
            }
        }
        Value::Array(a) => a.iter_mut().fold(false, |acc, x| replace_body_names(x, renames, names_body, depth + 1) | acc),
        Value::Object(o) => o.iter_mut().fold(false, |acc, (k, x)| replace_body_names(x, renames, BODY_KEYS.contains(&k.as_str()), depth + 1) | acc),
        _ => false,
    }
}

/// The names [`replace_body_names`] would look at in `v`, added to `names`.
fn collect_body_names(v: Value, names_body: bool, depth: usize, names: &mut BTreeSet<String>) {
    if depth > 64 {
        return;
    }
    match v {
        Value::String(s) if names_body => {
            names.insert(s);
        }
        Value::Array(a) => a.into_iter().for_each(|x| collect_body_names(x, names_body, depth + 1, names)),
        Value::Object(o) => o.into_iter().for_each(|(k, x)| collect_body_names(x, BODY_KEYS.contains(&k.as_str()), depth + 1, names)),
        _ => {}
    }
}

/// Like [`replace_body_names`], but compares against the pre-remap JSON `orig` and only updates
/// strings that `remap_bodies` / anchor remapping left untouched (`orig == curr`). Prevents chained
/// batch renames (`A -> X`, `B -> A`) from applying a second rename pass to already-remapped refs.
fn replace_unremapped_body_names(orig: &Value, curr: &mut Value, renames: &BTreeMap<String, String>, names_body: bool, depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    match (orig, curr) {
        (Value::String(o), Value::String(c)) if names_body && o == c => {
            if let Some(new) = renames.get(c.as_str()) {
                *c = new.clone();
                true
            } else {
                false
            }
        }
        (Value::Array(oa), Value::Array(ca)) => {
            oa.iter().zip(ca.iter_mut()).fold(false, |acc, (ox, cx)| replace_unremapped_body_names(ox, cx, renames, names_body, depth + 1) | acc)
        }
        (Value::Object(oo), Value::Object(co)) => co.iter_mut().fold(false, |acc, (k, cx)| {
            let Some(ox) = oo.get(k) else { return acc };
            replace_unremapped_body_names(ox, cx, renames, BODY_KEYS.contains(&k.as_str()), depth + 1) | acc
        }),
        _ => false,
    }
}

/// A frame member feature's bodies by member id (line, pair or piece), as its own result made
/// them: what pins each member's name to its member. `None` for any other feature, or when they
/// don't pair up: not one body per member, or a body named what another member is pinned to.
/// Under Auto a piece left wholly inside the tubes it crosses has no body (ruling C4): then each
/// member keeps its pinned name, which every body must have.
pub(super) fn member_pins(s: &Session, fid: u64) -> Option<BTreeMap<String, String>> {
    let f = s.doc.feature(fid)?;
    let FeatureKind::FrameMember { names, .. } = &f.kind else { return None };
    let result = s.model.result(fid)?;
    // A copy's bodies pair up by position with the members it is built with.
    let lines = if f.body_names.is_empty() {
        solidcraft_doc::frame::member_line_ids(&result.state, &f.kind).ok()?
    } else {
        solidcraft_doc::frame::copy_line_ids(&result.state, f).ok()??
    };
    let made: Vec<String> = result.state.bodies.iter().filter(|b| b.feature == fid).map(|b| b.name.clone()).collect();
    // A piece split off where another tube overlaps it (`L>X`) is no member listed: it is found by its name
    // ([`solidcraft_doc::frame::members_of_bodies`]), and a frame that has one pairs every body by name, never by
    // position, even when the counts happen to agree.
    let found = if f.body_names.is_empty() {
        let refs: Vec<&str> = made.iter().map(String::as_str).collect();
        solidcraft_doc::frame::members_of_bodies(&s.doc, &result.state, f, &refs).ok()?
    } else {
        Vec::new()
    };
    let overlap = found.iter().flatten().any(|id| solidcraft_doc::frame::overlap_parent(&lines, id).is_some());
    if lines.len() != made.len() || overlap {
        if !f.body_names.is_empty() {
            return None;
        }
        let mut pinned: BTreeMap<String, String> = lines.iter().filter_map(|l| Some((l.clone(), names.get(l)?.clone()))).collect();
        for (n, id) in made.iter().zip(found) {
            // A body no member is found for, or found for a member already pinned (one tube cut in three or more
            // pieces by a single other gives its later pieces one id), keeps its name unpinned, rather than unpinning
            // the frame.
            let Some(id) = id.filter(|id| !pinned.contains_key(id) && !pinned.values().any(|v| v == n)) else { continue };
            pinned.insert(id, n.clone());
        }
        let once = made.iter().all(|n| pinned.values().filter(|v| *v == n).count() <= 1);
        return once.then_some(pinned);
    }
    // A feature that names its own members gives each its pinned name when it can, and that name
    // to no other: a body with another member's pinned name was made for that member.
    if f.body_names.is_empty() {
        let pinned: std::collections::HashSet<&str> = lines.iter().filter_map(|l| names.get(l)).map(String::as_str).collect();
        if lines.iter().zip(&made).any(|(l, n)| names.get(l) != Some(n) && pinned.contains(n.as_str())) {
            return None;
        }
    }
    Some(lines.into_iter().zip(made).collect())
}

/// Whether the `i`-th new body of `f` is numbered by the body counter (`BodyN`): it has no stored
/// name of its own and is not numbered after the feature's first name (`Ribs (4)`).
pub(crate) fn counted(f: &solidcraft_doc::Feature, i: usize) -> bool {
    let first = f.body_names.first().is_some_and(|n| !n.trim().is_empty());
    f.body_names.get(i).is_none_or(|n| n.trim().is_empty()) && (f.shell_piece_order || i < f.body_names.len() || !first)
}

/// Repair Part (#8371): a feature, which repairs the part as it evaluates (a part with nothing
/// to repair fails it, with why, and the command changes nothing); the reply is what that
/// evaluation changed, face by face.
fn repair_body(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_doc::expr::Kind;
    use solidcraft_kernel::{Continuity, SurfaceKind};
    let cmd = "body.repair";
    let name = str_(p, "body").filter(|b| !b.trim().is_empty()).ok_or_else(|| bad(cmd, "`body` must name the part to repair"))?;
    // A placed copy's name means the body it shows (#9740); the repair goes on that body.
    let name = s.own_body_name(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
    let state = s.model.state();
    let source = state.body(&name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
    if source.body.is_mesh() {
        return Err(bad(cmd, "a mesh body has no faces to repair: convert it first"));
    }
    let gap = expr(p, "gap").unwrap_or_else(|| "0.2 mm".into());
    check_expr(s, &gap, Kind::Length, cmd, "gap")?;
    let patch_holes = bool_(p, "patch_holes").unwrap_or(false);
    let v = add_feature(s, p, FeatureKind::Repair { body: name.clone().into(), gap, patch_holes })?;
    let field = |k: &str| v.get(k).cloned().unwrap_or(Value::Null);
    let feature = field("feature").as_u64().unwrap_or(0);
    let report = s
        .model
        .result(feature)
        .and_then(|r| r.repair.clone())
        .ok_or_else(|| crate::EngineError::Other(format!("{cmd}: the feature kept no report of the repair")))?;
    let repaired = s.model.state().body(&name).map(|b| b.body.clone());
    let volume = repaired.filter(|_| report.closed).and_then(|b| solidcraft_kernel::measure(&b).ok()).map(|m| m.volume);
    let surface = |k: SurfaceKind| format!("{k:?}").to_lowercase();
    let face = |face: usize, k: SurfaceKind, why: &str| RepairFace { face, surface: surface(k), why: why.to_string() };
    let done = RepairDone {
        rebuilt: report.rebuilt.iter().map(|r| face(r.face, r.surface, &r.why)).collect(),
        refused: report.refused.iter().map(|r| face(r.face, r.surface, &r.why)).collect(),
        sewn: report.sewn.iter().map(|g| RepairSewn { faces: g.faces, gap: g.gap, at: [g.at.x, g.at.y, g.at.z] }).collect(),
        holes: report
            .holes
            .iter()
            .map(|h| {
                let g = if h.continuity == Continuity::G0 { "g0" } else { "g1" };
                let edges: Vec<[f64; 3]> = h.edges.iter().map(|q| [q.x, q.y, q.z]).collect();
                RepairHole {
                    faces: h.faces.clone(),
                    continuity: g.into(),
                    patched: h.patched,
                    why: h.why.clone(),
                    patch: json!({"command": "surface.patch", "params": {"body": name, "edges": edges, "continuity": g}}),
                }
            })
            .collect(),
        loose_faces: report
            .loose_faces
            .iter()
            .map(|l| RepairLoose { faces: l.faces.clone(), at: [l.at.x, l.at.y, l.at.z], nearest_gap: l.nearest_gap })
            .collect(),
        maybe_voids: report.maybe_voids.clone(),
        solids_made_voids: report.solids_made_voids.clone(),
        faces: report.faces,
        largest_edge_tolerance: report.largest_edge_tolerance,
        closed: report.closed,
        modelling: report.modelling,
        volume,
        healed: report.healed.as_ref().map(solidcraft_kernel::ToleranceHeal::summary),
        gap_repaired: report.gap_repaired.as_ref().map(solidcraft_kernel::GapRepair::summary),
        cusp_healed: report.cusp_healed.as_ref().map(solidcraft_kernel::CurveCuspHeal::summary),
        seam_healed: report.seam_healed.as_ref().map(solidcraft_kernel::SeamHeal::summary),
        loop_healed: report.loop_healed.as_ref().map(solidcraft_kernel::LoopHeal::summary),
        heal_failed: report.heal_failed.clone(),
        reoriented: report.reoriented,
    };
    let list =
        |k: &str| v.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    let reply = RepairResult {
        feature,
        name: field("name").as_str().unwrap_or_default().to_string(),
        bodies: list("bodies"),
        created_bodies: list("created_bodies"),
        changed_bodies: list("changed_bodies"),
        removed_bodies: list("removed_bodies"),
        warning: field("warning").as_str().map(str::to_string),
        ms: field("ms").as_f64(),
        repair: done,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// The longest body name `body.rename` gives.
pub(super) const MAX_BODY_NAME: usize = 128;

/// Whether `name` holds a control character (a line break, a tab): an Emboss on a face of a body
/// keeps the body's name, and a design file refuses such a name there, so the design would no
/// longer save.
pub(super) fn body_name_has_control(name: &str) -> bool {
    name.chars().any(char::is_control)
}

/// Rename a body and update the later references that identify it, including exact gusset faces.
fn rename_body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "body.rename";
    fn new_name<'a>(cmd: &str, p: &'a Value) -> Result<&'a str> {
        let name = str_(p, "name")
            .map(str::trim)
            .filter(|n| !n.is_empty() && n.chars().count() <= MAX_BODY_NAME)
            .ok_or_else(|| bad(cmd, "`name` must be 1…128 characters"))?;
        // A drawing's references and saved selections keep the name, and refuse a line break.
        if body_name_has_control(name) {
            return Err(bad(cmd, "`name` must not contain line breaks or other control characters"));
        }
        Ok(name)
    }
    let Some(list) = p.get("bodies").filter(|v| !v.is_null()) else {
        let given = str_(p, "body").ok_or_else(|| bad(cmd, "`body` must be a body name"))?;
        let renamed = rename_one(s, cmd, given, new_name(cmd, p)?, true)?;
        return reply(cmd, renamed);
    };
    // Several bodies with one name (#12341): each in turn takes the first of `name`,
    // `name (2)`, `name (3)`… that no other body has, all in this one command (one undo step;
    // a refused rename leaves every body as it was).
    if p.get("body").is_some_and(|b| !b.is_null()) {
        return Err(bad(cmd, "give `body` or `bodies`, not both"));
    }
    let max = crate::schema::browser::MAX_RENAMED_BODIES;
    let list: Vec<&str> = list
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= max)
        .and_then(|a| a.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
        .ok_or_else(|| bad(cmd, format!("`bodies` must be a list of 1 to {max} body names")))?;
    let mut olds: Vec<String> = Vec::new();
    for given in list {
        let old = s.own_body_name(given).ok_or_else(|| bad(cmd, format!("no body `{given}`")))?;
        // Two placed copies of one body name the same body: it is renamed once.
        if !olds.contains(&old) {
            olds.push(old);
        }
    }
    let name = new_name(cmd, p)?;
    // A name a Remove feature keeps for the body it removed is free once that body moves aside
    // (#28147), and so is the name of a body a Combine used up (#40532); one that can't move stays
    // taken, and the first body takes `name (2)`.
    let moved = !olds.iter().any(|old| old == name)
        && s.model.state().body(name).is_none()
        && match move_removed_body_aside(s, cmd, name, &olds, true)? {
            // So is one the design keeps settings under for a body a Combine used up (#41597).
            Aside::Free => matches!(move_recorded_body_aside(s, cmd, name, &olds), Aside::Moved),
            aside => matches!(aside, Aside::Moved),
        };
    let targets = numbered_names(s, &olds, name);
    if let Some(target) = targets.iter().find(|t| t.chars().count() > MAX_BODY_NAME) {
        return Err(bad(cmd, format!("`{target}` is longer than {MAX_BODY_NAME} characters; choose a shorter name")));
    }
    // Each rename reads the model (a feature's other bodies, the bodies named after this one),
    // so the model follows each one before the next, as it follows a `body.rename` of one body
    // (where it can't and the design must be evaluated, that waits for the last one);
    // so do the selection and the hidden and locked bodies (#9737). With one body that changes
    // its name the session follows it after the command, as for `body`, unless a removed body
    // moved aside first: that is a second change the session can't tell from this one.
    let changes = olds.iter().zip(&targets).filter(|(old, target)| old != target).count();
    let selection = s.selection.clone();
    let mut renamed = Vec::new();
    let mut owed = None;
    for (old, target) in olds.iter().zip(&targets) {
        // A removed or used-up body of that name, or one that keeps settings, moves aside in the design as
        // evaluated.
        if made_past_marker(s, target)
            || s.doc.features.iter().any(|f| matches!(&f.kind, FeatureKind::Remove { bodies, .. } if bodies.iter().any(|b| b == target)))
            || s.doc.recorded_body_names().contains(target.as_str())
        {
            s.finish_renames(&mut owed);
        }
        let before = s.doc.clone();
        let one = match rename_one(s, cmd, old, target, true) {
            Ok(one) => one,
            Err(e) => {
                // The session puts the design and the visibility back; the selection is this
                // command's to put back.
                s.finish_renames(&mut owed);
                s.selection = selection;
                return Err(e);
            }
        };
        if (changes > 1 || moved) && !std::sync::Arc::ptr_eq(&before, &s.doc) {
            s.refresh_renamed(&before, &mut owed);
        }
        renamed.push(RenamedBody { body: one.body, name: one.name });
    }
    s.finish_renames(&mut owed);
    let (body, name) = renamed.first().map(|r| (r.body.clone(), r.name.clone())).unwrap_or_default();
    reply(cmd, BodyRenamed { body, name, renamed, param_warnings: Vec::new() })
}

/// The names `body.rename` gives `bodies` (#12341): each in turn takes the first of `name`,
/// `name (2)`, `name (3)`… that is its own name now, or that no body has (the listed ones
/// included, as they are renamed one after another), no Remove feature and no settings of a body
/// that is gone keep, no used-up body had beside them ([`used_up_names`]), no body that isn't in the
/// model has where a feature uses it together with this one ([`used_together`]) or would take one for the
/// other ([`mistaken_once_back`]), and no earlier body of the list took.
fn numbered_names(s: &Session, olds: &[String], name: &str) -> Vec<String> {
    let st = s.model.state();
    // Sets, not lists: with up to MAX_RENAMED_BODIES bodies, each trying many candidates, a
    // linear search per candidate would make the command cubic in the list.
    let kept = super::clipboard::gone_body_names(s);
    let mut taken: HashSet<&str> = st.bodies.iter().map(|b| b.name.as_str()).chain(olds.iter().map(String::as_str)).collect();
    for f in &s.doc.features {
        if let FeatureKind::Remove { bodies, .. } = &f.kind {
            taken.extend(bodies.iter().map(|b| b.0.as_str()));
        }
    }
    taken.extend(kept.iter().map(String::as_str));
    taken.extend(used_up_names(s, olds, |n| n.starts_with(name)).into_keys());
    let together = used_together(s, olds, |n| n.starts_with(name));
    let back = mistaken_once_back(s, olds, |n| n.starts_with(name));
    let back = back.iter().map(|(both, _)| both);
    let apart: HashSet<(&str, &str)> = together.iter().chain(back).map(|t| (t.source.as_str(), t.name.as_str())).collect();
    let mut given: HashSet<String> = HashSet::with_capacity(olds.len());
    let mut out: Vec<String> = Vec::with_capacity(olds.len());
    for old in olds {
        // Every body, listed name, Remove target and body used together can rule out one candidate at most.
        let tries = taken.len() + apart.len() + out.len() + 1;
        let pick = (1..=tries)
            .map(|k| if k == 1 { name.to_string() } else { format!("{name} ({k})") })
            .find(|c| !given.contains(c) && (c == old || !taken.contains(c.as_str()) && !apart.contains(&(old.as_str(), c.as_str()))))
            .unwrap_or_else(|| format!("{name} ({})", tries + 1));
        given.insert(pick.clone());
        out.push(pick);
    }
    out
}

/// What [`move_removed_body_aside`] and [`move_recorded_body_aside`] did with a name a body that is
/// gone may keep.
pub(super) enum Aside {
    /// No body that is gone keeps the name.
    Free,
    /// The body that is gone took another name; the name is free now.
    Moved,
    /// Nothing changed: the feature named here used up the body that has the name, and that body
    /// can't be moved without changing what the design builds.
    UsedUp(String),
    /// Nothing changed: the feature named here took a body that keeps the name, and that body or
    /// another one with the name can't be moved without changing what the design builds.
    Kept(String),
}

/// The names `wanted` accepts of bodies a feature used up (a Combine its tools) while one of the
/// `sources` was in the model, each with the index of that feature. Both bodies are built before
/// it, so a source renamed to such a name would meet the other body there and get a counted name
/// in its place (#40532).
///
/// A Combine's own target as the only one of the `sources` doesn't count: that target and its tool
/// would then share the name in the Combine itself, which is a case of its own (#39591).
fn used_up_names<'a>(s: &'a Session, sources: &[String], wanted: impl Fn(&str) -> bool) -> std::collections::HashMap<&'a str, usize> {
    let sources: HashSet<&str> = sources.iter().map(String::as_str).collect();
    // Per name: the last feature after which a body has it, and whether a source was ever beside it.
    let mut seen: std::collections::HashMap<&str, (u64, bool)> = std::collections::HashMap::new();
    for r in &s.model.results {
        let mut beside = None;
        for b in r.state.bodies.iter().filter(|b| wanted(&b.name) && !sources.contains(b.name.as_str())) {
            let beside = *beside.get_or_insert_with(|| r.state.bodies.iter().any(|b| sources.contains(b.name.as_str())));
            let last = seen.entry(b.name.as_str()).or_default();
            *last = (r.id, last.1 || beside);
        }
    }
    if seen.is_empty() {
        return Default::default();
    }
    let now = s.model.state();
    for b in &now.bodies {
        seen.remove(b.name.as_str());
    }
    seen.into_iter()
        .filter(|(_, (_, beside))| *beside)
        .filter_map(|(name, (last, _))| {
            let at = s.doc.features.iter().position(|f| f.id == last)? + 1;
            let user = s.doc.features.get(at)?;
            let only_own_target = matches!(&user.kind, FeatureKind::Combine { target, .. } if sources.contains(target.0.as_str())
                && !s.model.results.iter().any(|r| r.state.body(name).is_some()
                    && r.state.bodies.iter().any(|b| b.name != target.0 && sources.contains(b.name.as_str()))));
            (!only_own_target).then_some((name, at))
        })
        .collect()
}

/// A body that isn't in the model, and that a feature uses together with a body to rename.
struct UsedTogether {
    source: String,
    name: String,
    feature: String,
}

/// The names `wanted` accepts of bodies that aren't in the model (used up, or the feature that makes
/// them is suppressed, fails or lies past the history marker) and that a feature uses together with one
/// of the `sources`: the other targets of a join, the other tools of a Combine, another body a sketch
/// projects. With the source renamed to such a name the feature would use one body twice and leave out
/// the other once it is back, or leave no body at all (#41557).
///
/// A feature uses a body by its name, or picks a feature that makes it. Of two bodies of one name the
/// one made first keeps it, so only a body used by its name and made after the other is mistaken
/// ([`mistaken`]). A Combine of the two, one its target and one a named tool, refuses the name itself
/// ([`remap_feature_bodies`]).
fn used_together(s: &Session, sources: &[String], wanted: impl Fn(&str) -> bool) -> Vec<UsedTogether> {
    let st = s.model.state();
    let combined = |a: &str, b: &str, from: usize| {
        let of = |f: &solidcraft_doc::Feature, a: &str, b: &str| match &f.kind {
            FeatureKind::Combine { target, tools, .. } => target.0 == a && tools.iter().any(|tool| tool.0 == b),
            _ => false,
        };
        s.doc.features.iter().skip(from).any(|f| of(f, a, b) || of(f, b, a))
    };
    // Per source: the feature that holds its name, where that is, and the first feature whose name for it is
    // that body.
    let mut held: std::collections::HashMap<&str, (u64, usize, usize)> = std::collections::HashMap::new();
    let mut found = Vec::new();
    for (i, f) in s.doc.features.iter().enumerate() {
        let picked = features_picked(&s.doc, f);
        // What a picked feature uses by name, the feature that picks it depends on too.
        let named: Vec<String> = std::iter::once(f).chain(picked.iter().copied()).flat_map(bodies_used).collect();
        // Read from the features: one that isn't built has no bodies in the model.
        let made: HashSet<&str> = picked.iter().copied().flat_map(stored_names).collect();
        let is_gone = |name: &&str| wanted(name) && st.body(name).is_none();
        let gone: BTreeSet<&str> = named.iter().map(String::as_str).chain(made.iter().copied()).filter(is_gone).collect();
        if gone.is_empty() {
            continue;
        }
        let by_feature: HashSet<&str> = picked.iter().flat_map(|g| st.feature_body_names(g.id)).chain(made).collect();
        for source in sources {
            let by_name = named.contains(source);
            if !by_name && !by_feature.contains(source.as_str()) {
                continue;
            }
            let Some(maker) = st.body(source).map(|b| b.feature) else { continue };
            let (holder, at, from) = *held.entry(source.as_str()).or_insert_with(|| {
                let holder = join_piece_owner(s, &st, source).unwrap_or(maker);
                let at = s.doc.features.iter().position(|f| f.id == holder);
                (holder, at.unwrap_or(0), first_reference(s, at, source, &split_pieces(s, holder)))
            });
            if f.id == holder || i < from {
                continue;
            }
            for &name in &gone {
                let gone_by_name = named.iter().any(|n| n == name);
                if mistaken(s, name, at, by_name, gone_by_name) && !combined(source, name, from) {
                    found.push(UsedTogether { source: source.clone(), name: name.to_string(), feature: f.name.clone() });
                }
            }
        }
    }
    found
}

/// The names `wanted` accepts of bodies whose feature is suppressed, fails or lies past the history
/// marker, where a feature that uses only that body, or only one of the `sources`, by its name would take
/// one for the other once both are there, each with the feature that makes the body (#40709). Of two
/// bodies of one name the one made first keeps it: what uses the one made later finds the first. Two
/// bodies that no row of the configuration table has together can share a name.
///
/// Read from the names the features store: nothing is built for it. A name counts as used up where a
/// Combine between the two features takes the earlier body as a tool.
fn mistaken_once_back(s: &Session, sources: &[String], wanted: impl Fn(&str) -> bool) -> Vec<(UsedTogether, String)> {
    let st = s.model.state();
    let unbuilt = |id: u64| s.model.result(id).is_none_or(|r| r.skipped || r.error.is_some());
    let gone: Vec<(usize, &solidcraft_doc::Feature, BTreeSet<&str>)> = (s.doc.features.iter().enumerate())
        .filter(|(_, f)| unbuilt(f.id))
        .map(|(made, f)| (made, f, names_it_makes(f).filter(|name| wanted(name) && st.body(name).is_none()).collect::<BTreeSet<_>>()))
        .filter(|(_, _, names)| !names.is_empty())
        .collect();
    if gone.is_empty() {
        return Vec::new();
    }
    let used: Vec<HashSet<String>> = s.doc.features.iter().map(|f| bodies_used(f).into_iter().collect()).collect();
    // The first feature from `from` on that uses the body `name` by its name.
    let user =
        |name: &str, from: usize| s.doc.features.iter().zip(&used).skip(from).find(|(_, used)| used.contains(name)).map(|(f, _)| f.name.clone());
    // Whether a Combine after the feature at `from` and before the one at `to` takes the body `name`.
    let used_up = |name: &str, from: usize, to: usize| {
        let maker = s.doc.features.get(from).map(|f| f.id);
        s.doc.features.iter().take(to).skip(from + 1).any(|f| match &f.kind {
            FeatureKind::Combine { tools, tool_features, keep_tools: false, .. } if !f.suppressed => {
                tools.iter().any(|tool| tool.0 == name) || tool_features.iter().any(|id| Some(id.0) == maker)
            }
            _ => false,
        })
    };
    let mut found = Vec::new();
    for source in sources {
        let Some(maker) = st.body(source).map(|b| b.feature) else { continue };
        let holder = join_piece_owner(s, &st, source).unwrap_or(maker);
        let Some(at) = s.doc.features.iter().position(|f| f.id == holder) else { continue };
        let of_source = user(source, first_reference(s, Some(at), source, &split_pieces(s, holder)).max(at + 1));
        for (made, f, names) in gone.iter().filter(|(_, f, _)| f.id != holder && !s.configuration_alternatives(holder, f.id)) {
            for name in names.iter().filter(|name| ***name != **source) {
                let (feature, used_up) =
                    if *made < at { (of_source.clone(), used_up(name, *made, at)) } else { (user(name, made + 1), used_up(source, at, *made)) };
                if let Some(feature) = feature.filter(|_| !used_up) {
                    found.push((UsedTogether { source: source.clone(), name: name.to_string(), feature }, f.name.clone()));
                }
            }
        }
    }
    found
}

/// Whether a feature that uses two bodies would take one for the other if both were called `name`: the
/// body to rename, held by the feature at `at` and used by its name or not (`by_name`), and the body that
/// has the name now (`gone_by_name`). The one made first keeps the name, and what uses the other by its
/// name finds the first. With both made by one feature, or no feature known to make the second, any use
/// by name counts. A body used up before the one to rename was made leaves its name free.
fn mistaken(s: &Session, name: &str, at: usize, by_name: bool, gone_by_name: bool) -> bool {
    let feature = |i: usize| s.doc.features.get(i).map(|f| f.id);
    let there = |state: &solidcraft_doc::ModelState| state.body(name).is_some();
    let used_up_before = |made: usize| {
        made < at
            && feature(made).and_then(|id| s.model.result(id)).is_some_and(|r| there(&r.state))
            && feature(at).is_some_and(|id| !there(&s.model.state_before(id)))
    };
    let mut makers = s.doc.features.iter().enumerate().filter(|(_, f)| stored_names(f).any(|n| n == name)).map(|(i, _)| i).peekable();
    if makers.peek().is_none() {
        return by_name || gone_by_name;
    }
    makers.any(|made| !used_up_before(made) && ((made <= at && by_name) || (made >= at && gone_by_name)))
}

/// The names stored in feature `f` for the bodies it makes. A Frame Member keeps its members' by line.
fn stored_names(f: &solidcraft_doc::Feature) -> impl Iterator<Item = &str> {
    let members = match &f.kind {
        FeatureKind::FrameMember { names, .. } => Some(names.values()),
        _ => None,
    };
    f.stored_body_names().chain(members.into_iter().flatten()).map(String::as_str).filter(|name| !name.is_empty())
}

/// Those of [`stored_names`] that `f` has for bodies it makes as it is now: a join stores names of its own
/// from before it was turned into one, and a cut those of what it kept before.
fn names_it_makes(f: &solidcraft_doc::Feature) -> impl Iterator<Item = &str> {
    let joins = solidcraft_doc::feature_operation(f) == Some(solidcraft_doc::Operation::Join);
    let unused = move |name: &str| {
        let has = |names: &[String]| names.iter().any(|n| n == name);
        !has(&f.split_names) && (joins && has(&f.body_names) || !f.keep_removed && has(&f.kept_names) && !has(&f.body_names))
    };
    stored_names(f).filter(move |name| !unused(name))
}

/// The features `f` picks for their bodies, those that these pick, and so on.
fn features_picked<'a>(doc: &'a solidcraft_doc::Document, f: &solidcraft_doc::Feature) -> Vec<&'a solidcraft_doc::Feature> {
    let picks = |f: &solidcraft_doc::Feature| {
        let mut ids: Vec<u64> = f.feature_body_ids().iter().map(|id| id.0).collect();
        // A sketch can project the bodies of a feature.
        if let FeatureKind::Sketch { sketch, .. } = &f.kind {
            ids.extend(sketch.links.iter().filter_map(|link| match &link.source {
                solidcraft_sketch::LinkSource::FeatureBodies { feature } => Some(*feature),
                _ => None,
            }));
        }
        ids
    };
    let mut seen = BTreeSet::new();
    let mut next = picks(f);
    let mut out = Vec::new();
    while let Some(id) = next.pop() {
        if seen.insert(id)
            && let Some(picked) = doc.feature(id)
        {
            next.extend(picks(picked));
            out.push(picked);
        }
    }
    out
}

/// The targets a feature of this kind names itself.
fn named_targets(kind: &FeatureKind) -> &[BodyName] {
    match kind {
        FeatureKind::Extrude { targets, .. }
        | FeatureKind::Revolve { targets, .. }
        | FeatureKind::Loft { targets, .. }
        | FeatureKind::Sweep { targets, .. }
        | FeatureKind::Pipe { targets, .. }
        | FeatureKind::SolidSweep { targets, .. }
        | FeatureKind::Emboss { targets, .. }
        | FeatureKind::Coil { targets, .. }
        | FeatureKind::CellGrid { targets, .. }
        | FeatureKind::LivingHinge { targets, .. }
        | FeatureKind::Thicken { targets, .. }
        | FeatureKind::Form { targets, .. } => targets,
        _ => &[],
    }
}

/// The bodies feature `f` uses by name. Targets of the feature's own, named or picked by feature, stand
/// in place of its participants, which are then not read.
fn bodies_used(f: &solidcraft_doc::Feature) -> Vec<String> {
    let mut names = f.kind.input_bodies();
    if named_targets(&f.kind).is_empty() && f.kind.target_features().is_empty() {
        names.extend(f.participants.iter().cloned());
    }
    if let FeatureKind::Sketch { sketch, .. } = &f.kind {
        names.extend(sketch.linked_bodies().into_iter().map(str::to_string));
    }
    names.extend(solidcraft_doc::feature_face_anchor_bodies(f));
    names
}

/// Whether a feature past the history marker makes a body called `name`: no result shows that body,
/// nor a feature that uses it up, until the marker is lifted.
fn made_past_marker(s: &Session, name: &str) -> bool {
    s.doc.marker.is_some_and(|at| s.doc.features.iter().skip(at).any(|f| f.body_names.iter().any(|n| n == name)))
}

/// The history marker at `marker`, and the model built to it.
pub(super) fn set_marker(s: &mut Session, marker: Option<usize>) {
    if s.doc.marker != marker {
        let before = s.doc.clone();
        s.doc_mut().marker = marker;
        s.refresh_from(&before, false);
    }
}

/// The names the bodies that the features `takers` remove or use up under `name` can take instead,
/// one each in that order, with every feature built: the first of `name (2)`, `name (3)`…
/// (`name (old)`, `name (old 2)`… for a body the design keeps settings for) that no body has
/// anywhere in the history, no feature stores and no Remove keeps. `None` when one can't move
/// without changing what the design builds: a feature is suppressed or fails (it could make or use
/// a body by either name that no result shows), a body names template names the body, or one more
/// body has had the name or one of the `sources` (the names the rename then gives `name`) at some
/// point: a rename finds references by name, so it would move that body's too. Nor can several
/// bodies that share something by the name: the component or the offset the design keeps under it, a
/// configuration table's material column, or the sheet a Remove leaves for the body kept as saved.
fn removed_body_new_names(s: &Session, name: &str, takers: &[usize], sources: &[String]) -> Option<Vec<String>> {
    if s.doc.features.iter().any(|f| s.model.result(f.id).is_none_or(|r| r.skipped || r.error.is_some())) {
        return None;
    }
    let producer = |at: &usize| Some(s.model.result(s.doc.features.get(at.checked_sub(1)?)?.id)?.state.body(name)?.feature);
    let producers = takers.iter().map(producer).collect::<Option<Vec<u64>>>()?;
    let templated =
        s.doc.features.iter().any(|f| producers.contains(&f.id) && matches!(&f.kind, FeatureKind::Pattern { body_name_template: Some(_), .. }));
    let one_owner = |n: &str| {
        let mut owners = s.model.results.iter().flat_map(|r| r.state.bodies.iter()).filter(|b| b.name == n).map(|b| b.feature);
        let first = owners.next();
        owners.all(|f| Some(f) == first)
    };
    let keeps_sheet = |r: &solidcraft_doc::FeatureResult| r.state.surface_sheets.iter().any(|sheet| sheet.body == name);
    let shared = takers.len() > 1
        && (s.doc.body_components.contains_key(name)
            || s.doc.body_offsets.contains_key(name)
            || s.doc.configs.columns.iter().any(|c| matches!(c, solidcraft_doc::config::Column::Material(body) if body == name))
            || takers.iter().filter_map(|&at| s.model.result(s.doc.features.get(at)?.id)).any(keeps_sheet));
    if templated
        || shared
        || s.model.results.iter().any(|r| r.state.bodies.iter().any(|b| b.name == name && !producers.contains(&b.feature)))
        || !sources.iter().all(|n| one_owner(n))
    {
        return None;
    }
    let mut taken: HashSet<&str> = s.model.results.iter().flat_map(|r| r.state.bodies.iter().map(|b| b.name.as_str())).collect();
    for f in &s.doc.features {
        taken.extend(f.body_names.iter().map(String::as_str));
        if let FeatureKind::Remove { bodies, .. } = &f.kind {
            taken.extend(bodies.iter().map(|b| b.0.as_str()));
        }
    }
    // A body with settings of its own takes a name no numbering gives: by `name (2)` they would go
    // to the next copy of the body that gets `name` (#41597).
    let settings = s.doc.recorded_body_names().contains(name);
    let numbered = |k: usize| match k {
        _ if !settings => format!("{name} ({k})"),
        2 => format!("{name} (old)"),
        _ => format!("{name} (old {})", k - 1),
    };
    let free = (2..).map(numbered).filter(|c| !taken.contains(c.as_str())).take(takers.len()).collect::<Vec<_>>();
    free.iter().all(|c| c.chars().count() <= MAX_BODY_NAME).then_some(free)
}

/// Free `name` for a body that stays when a Remove feature keeps it for the body it removed
/// (#28147). Remove finds its bodies by name when it builds, so a body renamed to that name would
/// be removed in its place (#6042). The removed body takes a free numbered name
/// ([`removed_body_new_names`]), renamed as by hand with the history marker just before its Remove,
/// so every feature that names it follows, the Remove too. The marker, the selection and what is
/// hidden or locked go back as they were; the removed body keeps its display state (hidden,
/// locked, opacity, Isolate) under its new name. `sources` are the bodies the rename then gives
/// `name`. Several Remove features can keep the name, for bodies made one after the other: each of
/// those bodies moves (#46224). Each keeps the material under the name, which a copy of it in the
/// model reads by its source's name. Other settings go with the last one: an earlier body with its
/// own moved aside when a later one was given the name ([`move_recorded_body_aside`]), unless it got
/// them later, with the history rolled back to it, or in an older design. Nothing changes when
/// `may_move` is false (a rename the user did not ask for, such as Relink's name sync) or a body
/// can't move.
///
/// A body another feature used up moves aside in the same way when it was in the model together
/// with one of the `sources` ([`used_up_names`], #40532).
fn move_removed_body_aside(s: &mut Session, cmd: &str, name: &str, sources: &[String], may_move: bool) -> Result<Aside> {
    let holders: Vec<usize> = s
        .doc
        .features
        .iter()
        .enumerate()
        .filter(|(_, f)| matches!(&f.kind, FeatureKind::Remove { bodies, .. } if bodies.iter().any(|b| b == name)))
        .map(|(at, _)| at)
        .collect();
    let at = match holders.first() {
        Some(&at) => at,
        None if !may_move => return Ok(Aside::Free),
        None => {
            // Past the marker nothing shows what uses the body up until every feature is built.
            let mut built = made_past_marker(s, name).then(|| s.scratch());
            if let Some(copy) = &mut built {
                set_marker(copy, None);
            }
            let used_up = used_up_names(built.as_ref().unwrap_or(s), sources, |n| n == name).get(name).copied();
            let Some(at) = used_up else { return Ok(Aside::Free) };
            at
        }
    };
    let holder = s.doc.features.get(at).map(|f| f.name.clone()).unwrap_or_default();
    if !may_move {
        return Ok(Aside::Kept(holder));
    }
    let takers = if holders.is_empty() { std::slice::from_ref(&at) } else { &holders[..] };
    Ok(match move_bodies_aside(s, cmd, name, takers, sources) {
        true => Aside::Moved,
        false if holders.is_empty() => Aside::UsedUp(holder),
        false => Aside::Kept(holder),
    })
}

/// What stands in the way of giving `name` to a body, where the design still keeps settings under
/// it (a material, the mass setting and the rest, [`solidcraft_doc::Document::recorded_body_names`])
/// for a body that is gone (#41597): one a Combine or another feature used up, or a Remove took.
/// That body is still made in the history and comes back with its settings, so they stay its own:
/// it moves aside with them, as a removed body does for a rename ([`move_removed_body_aside`]), and
/// the body then given `name` starts clean. Kept, with the feature that took the body, when it
/// can't move. A suppressed feature's body is not looked for: the alternatives of a configuration
/// table share its name on purpose. `sources` as there.
pub(super) fn move_recorded_body_aside(s: &mut Session, cmd: &str, name: &str, sources: &[String]) -> Aside {
    if !s.doc.recorded_body_names().contains(name) || s.model.state().body(name).is_some() {
        return Aside::Free;
    }
    let end = s.doc.marker.unwrap_or(usize::MAX).min(s.doc.features.len());
    let had = |f: &solidcraft_doc::Feature| s.model.result(f.id).is_some_and(|r| !r.skipped && r.state.body(name).is_some());
    let Some(last) = s.doc.features.iter().take(end).rposition(had) else { return Aside::Free };
    let Some(taker) = s.doc.features.get(last + 1).map(|f| f.name.clone()) else { return Aside::Free };
    if move_bodies_aside(s, cmd, name, &[last + 1], sources) { Aside::Moved } else { Aside::Kept(taker) }
}

/// Give the body called `name` just before each of the features `takers`, which takes it, a free
/// name ([`removed_body_new_names`]), as [`move_removed_body_aside`] says. The features are in the
/// order of the history. False, and nothing changed, when a body can't move.
///
/// The history is rolled on a copy, and what is renamed there is the design as it was: rolling it
/// solves the joints and places the saved sections again, and in the design itself parts driven
/// past a captured position went back to it.
fn move_bodies_aside(s: &mut Session, cmd: &str, name: &str, takers: &[usize], sources: &[String]) -> bool {
    let mut copy = s.scratch();
    // Every feature built, those past the marker too, to see every body that ever has the name;
    // and checked: a background check still running may yet fail a feature.
    set_marker(&mut copy, None);
    copy.settle_feature_checks(true);
    let Some(free) = removed_body_new_names(&copy, name, takers, sources) else { return false };
    let before = s.doc.clone();
    let mut renamed = (*before).clone();
    let live = s.model.state();
    let mut shown = BTreeMap::new();
    // The last one first: a rename takes along what names the body from where it is made on, so the
    // references to the earlier bodies of that name stay theirs. What is hidden, locked or see-through
    // under the name follows the last one.
    for (&at, free) in takers.iter().zip(&free).rev() {
        set_marker(&mut copy, Some(at));
        let rolled = copy.doc_mut();
        *rolled = renamed;
        rolled.marker = Some(at);
        let st = copy.model.state();
        let placed = copy.doc.body_frames_with_source(&st);
        if rename_one(&mut copy, cmd, name, free, false).is_err() {
            return false;
        }
        let further = super::sketch_project::collect_placed_renames(&copy.doc, &st, &placed, |own| (own == name).then_some(free.as_str()));
        // A body in the model that is itself called `Bit (Drill:2)` keeps its own.
        for (old, new) in further.into_iter().filter(|(old, _)| live.body(old).is_none()).chain([(name.to_string(), free.clone())]) {
            shown.entry(old).or_insert(new);
        }
        renamed = (*copy.doc).clone();
    }
    renamed.marker = before.marker;
    // The last one took the material along; the others showed it too, and so do their copies.
    if let Some((last, others)) = free.split_last() {
        for materials in [&mut renamed.materials, &mut renamed.file_materials] {
            if let Some(material) = materials.get(last).cloned() {
                materials.extend(others.iter().map(|other| (other.clone(), material.clone())));
            }
        }
    }
    let (selection, visibility) = (s.selection.clone(), s.visibility.clone());
    *s.doc_mut() = renamed;
    s.refresh_from(&before, false);
    s.selection = selection;
    s.visibility = visibility;
    follow_moved_bodies(s, &shown);
    true
}

/// The display state bodies have under their old names (hidden, locked, opacity, what an Isolate
/// put back) follows each to its new one (`names`), as a rename's refresh does for a body in the
/// model.
pub(in crate::cmd) fn follow_moved_bodies(s: &mut Session, names: &BTreeMap<String, String>) {
    if names.is_empty() {
        return;
    }
    let rename = |b: &mut String| {
        if let Some(new) = names.get(b) {
            b.clone_from(new);
        }
    };
    let v = &mut s.visibility;
    v.hidden_bodies.iter_mut().chain(v.locked_bodies.iter_mut()).for_each(rename);
    if let Some(before) = v.before_isolate.as_mut() {
        before.hidden_bodies.iter_mut().for_each(rename);
        before.shown_bodies = std::mem::take(&mut before.shown_bodies).into_iter().map(|b| names.get(&b).cloned().unwrap_or(b)).collect();
    }
    s.bodies_hidden_together = std::mem::take(&mut s.bodies_hidden_together).into_iter().map(|b| names.get(&b).cloned().unwrap_or(b)).collect();
    let mut opacity = (*v.opacity).clone();
    opacity.rename_bodies(names, &names.values().cloned().collect());
    if opacity != *v.opacity {
        v.opacity = opacity.into();
    }
}

/// Validate that `old` can be renamed to `name`: checks that `old` exists in `live_has`,
/// `name` does not already exist in `live_has`, no `Remove` feature holds `name`
/// (`remove_holder`), and no `Pattern` body-name template owns `old`.
fn validate_body_rename(s: &Session, cmd: &str, old: &str, name: &str, live_has: impl Fn(&str) -> bool, remove_holder: Option<&str>) -> Result<()> {
    if !live_has(old) {
        return Err(bad(cmd, format!("no body `{old}`")));
    }
    if live_has(name) {
        return Err(bad(cmd, format!("another body is called `{name}`")));
    }
    if let Some(remove) = remove_holder {
        return Err(bad(cmd, format!("`{name}` is still used by Remove feature `{remove}`; choose a different body name")));
    }
    // Check the producer, even when later operations have modified this copy.
    if let Some(f) = s.doc.features.iter().find(|f| {
        matches!(&f.kind, FeatureKind::Pattern { body_name_template: Some(_), .. })
            && s.model.result(f.id).is_some_and(|r| r.state.bodies.iter().any(|b| b.feature == f.id && b.name == old))
    }) && let FeatureKind::Pattern { body_name_template: Some(template), .. } = &f.kind
    {
        return Err(bad(
            cmd,
            format!(
                "`{old}` is named by pattern `{}`'s body names template {template:?}; change the template or clear it to rename this copy",
                f.name
            ),
        ));
    }
    Ok(())
}

/// Rewrite every body reference inside `f` according to `renames` (participants, typed
/// `remap_bodies`, face-plane anchors on `Sketch` / `FramePlate` / `FrameEndCap` /
/// `FrameEndPlate` / `FrameTrim` / `FrameGusset`, and the fallback JSON `BODY_KEYS` pass).
/// Skips the JSON pass for `Import` / `MeshImport` features and guards against chained
/// renames (`A -> X`, `B -> A`) double-remapping a reference that typed/anchor remapping
/// already rewrote.
fn remap_feature_bodies(f: &mut solidcraft_doc::Feature, cmd: &str, renames: &BTreeMap<String, String>, has_chain: bool) -> Result<()> {
    // A consumed tool is absent from the live bodies, but Combine still needs its name on replay.
    // Compare both sides after the simultaneous rename, including when a tool itself moves aside.
    if let FeatureKind::Combine { target, tools, .. } = &f.kind {
        let renamed = renames.get(&target.0).unwrap_or(&target.0);
        if tools.iter().any(|tool| tool != target && renames.get(&tool.0).unwrap_or(&tool.0) == renamed) {
            return Err(bad(cmd, format!("`{renamed}` would be both target and tool of Combine feature `{}`; choose a different body name", f.name)));
        }
    }
    // The bodies a join/cut/intersect may change (a primitive's `targets`) are kept beside
    // the feature's kind, not in it (#1108).
    for b in &mut f.participants {
        if let Some(target) = renames.get(b.as_str()) {
            b.clone_from(target);
        }
    }
    let skip_json = matches!(f.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. });
    let orig_json = if has_chain && !skip_json { serde_json::to_value(&f.kind).ok() } else { None };
    // Every typed body reference, those outside `BODY_KEYS` too: a sweep along a body's
    // edges (`path_body`) or a mutual surface trim (`with`) (#17386).
    f.kind.remap_bodies(renames);
    if let FeatureKind::Sketch { plane, sketch } = &mut f.kind
        && let Some(anchor) = super::sketch::face::anchor_mut(plane)
        && let Some(new_body) = renames.get(&anchor.target.body)
    {
        let prev_body = anchor.target.body.clone();
        let ids = BTreeMap::from([(anchor.target.origin_feature, anchor.target.origin_feature)]);
        let bodies = BTreeMap::from([(prev_body.clone(), new_body.clone())]);
        anchor.remap_target(&ids, &bodies)?;
        for link in &mut sketch.links {
            if link.auto_face && matches!(&link.source, solidcraft_sketch::LinkSource::Face { body, .. } if *body == prev_body) {
                link.face_name = Some(anchor.target.name.clone());
            }
        }
    }
    if let FeatureKind::FramePlate { plane, .. } = &mut f.kind
        && let Some(anchor) = super::sketch::face::anchor_mut(plane)
        && renames.contains_key(&anchor.target.body)
    {
        let ids = BTreeMap::from([(anchor.target.origin_feature, anchor.target.origin_feature)]);
        anchor.remap_target(&ids, renames)?;
    }
    {
        let end_planes: Vec<&mut solidcraft_doc::PlaneRef> = match &mut f.kind {
            FeatureKind::FrameEndCap { ends, .. } => ends.iter_mut().map(|e| &mut e.plane).collect(),
            FeatureKind::FrameEndPlate { ends, .. } => ends.iter_mut().map(|e| &mut e.plane).collect(),
            _ => Vec::new(),
        };
        for plane in end_planes {
            if let Some(anchor) = super::sketch::face::anchor_mut(plane)
                && renames.contains_key(&anchor.target.body)
            {
                let ids = BTreeMap::from([(anchor.target.origin_feature, anchor.target.origin_feature)]);
                anchor.remap_target(&ids, renames)?;
            }
        }
    }
    if let FeatureKind::FrameTrim { to, .. } = &mut f.kind {
        for target in to {
            if let solidcraft_doc::frame::TrimTarget::Plane { plane } = target
                && let Some(anchor) = super::sketch::face::anchor_mut(plane)
                && renames.contains_key(&anchor.target.body)
            {
                let ids = BTreeMap::from([(anchor.target.origin_feature, anchor.target.origin_feature)]);
                anchor.remap_target(&ids, renames)?;
            }
        }
    }
    if let FeatureKind::FrameGusset { supports, .. } = &mut f.kind {
        for support in supports {
            if let Some(anchor) = super::sketch::face::anchor_mut(&mut support.plane)
                && renames.contains_key(&anchor.target.body)
            {
                let ids = BTreeMap::from([(anchor.target.origin_feature, anchor.target.origin_feature)]);
                anchor.remap_target(&ids, renames)?;
            }
        }
    }
    if let FeatureKind::FrameJointPlate { joints, .. } = &mut f.kind {
        for joint in joints {
            if let Some(anchor) = super::sketch::face::anchor_mut(&mut joint.plane)
                && renames.contains_key(&anchor.target.body)
            {
                let ids = BTreeMap::from([(anchor.target.origin_feature, anchor.target.origin_feature)]);
                anchor.remap_target(&ids, renames)?;
            }
        }
    }
    if skip_json {
        return Ok(());
    }
    let Ok(mut v) = serde_json::to_value(&f.kind) else { return Ok(()) };
    let changed = match orig_json.as_ref() {
        Some(orig) => replace_unremapped_body_names(orig, &mut v, renames, false, 0),
        None => replace_body_names(&mut v, renames, false, 0),
    };
    if changed {
        f.kind = serde_json::from_value(v).map_err(|e| bad(cmd, e.to_string()))?;
    }
    Ok(())
}

/// The number a pattern copy's stored name carries after its source's name prefix: copy
/// `Block (2)` of source `Block` gives `2`. A name that is not numbered (`A (spare)`) gives
/// `None` and keeps its name when its source is renamed.
fn copy_number(stored: &str, derived: &str) -> Option<String> {
    let number = stored.strip_prefix(derived)?.strip_suffix(')')?;
    (!number.is_empty() && number.bytes().all(|c| c.is_ascii_digit())).then(|| number.to_string())
}

/// The join that split body `name` off one of its targets, where its name is kept (#30840): the
/// last one whose pieces include it ([`split_pieces`]). `None` for a body that is no such piece.
/// A piece is known by its name and the feature that made it, which it keeps through later changes:
/// a feature that cuts or moves it does not keep its `split_from` (#40814).
fn join_piece_owner(s: &Session, st: &solidcraft_doc::ModelState, name: &str) -> Option<u64> {
    let maker = st.body(name)?.feature;
    let made_so = |id: u64| s.model.result(id).and_then(|r| r.state.body(name)).is_some_and(|b| b.feature == maker);
    s.doc.features.iter().rev().map(|f| f.id).find(|&id| split_pieces(s, id).iter().any(|p| p == name) && made_so(id))
}

/// The body names each feature holds: those stored in it, and those the pieces its join split off
/// have now, which are stored only once such a piece is renamed.
pub(super) fn held_body_names(s: &Session) -> Vec<(u64, Vec<String>)> {
    let held = s.doc.features.iter().map(|f| {
        let mut names: Vec<String> = f.stored_body_names().filter(|name| !name.is_empty()).cloned().collect();
        names.extend(split_pieces(s, f.id));
        names.sort_unstable();
        names.dedup();
        (f.id, names)
    });
    held.filter(|(_, names)| !names.is_empty()).collect()
}

/// The pieces join `fid` split off its targets, in the order its `split_names` names them
/// (#30840): as its result records them (`split_off`), or, where a model cache saved before that
/// record (0.62.0) has none, read from the results as 0.62.0 read them: the bodies split off a
/// body that its result has and the result before it did not. Only a join that keeps touching
/// bodies apart has any; a body Pattern keeps its copies' names in its `body_names`.
fn split_pieces(s: &Session, fid: u64) -> Vec<String> {
    let Some(after) = s.model.result(fid).map(|r| &r.state) else { return Vec::new() };
    let recorded = after.split_off(fid);
    if !recorded.is_empty() {
        return recorded.to_vec();
    }
    let Some(at) = s.doc.features.iter().position(|f| f.id == fid) else { return Vec::new() };
    let Some(f) = s.doc.features.get(at) else { return Vec::new() };
    if matches!(f.kind, FeatureKind::Pattern { .. })
        || f.touching != solidcraft_doc::Touching::Separate
        || solidcraft_doc::feature_operation(f) != Some(solidcraft_doc::Operation::Join)
    {
        return Vec::new();
    }
    let before = s.doc.features.iter().take(at).rev().find_map(|g| s.model.result(g.id)).map(|r| &r.state);
    let had = |n: &str| before.is_some_and(|b| b.body(n).is_some());
    after.bodies.iter().filter(|b| b.split_from.is_some() && !had(&b.name)).map(|b| b.name.clone()).collect()
}

/// The index of the first feature whose `old` is the body that the feature at `at` made (`split`: the
/// pieces a join there split off). A name can be freed and used again: Remove History removes the
/// body its kept features build and gives its base feature the same name, as does opening a design
/// whose rebuild differs (#30886). The features up to the last one whose result has no body of the
/// old name refer to an earlier body of that name.
fn first_reference(s: &Session, at: Option<usize>, old: &str, split: &[String]) -> usize {
    let Some(at) = at else { return 0 };
    // A join can use up a body and give a piece its name: before the join, the name is that body's.
    if split.iter().any(|piece| piece == old) {
        return at;
    }
    // Up to its conversion, the name is the mesh's, which keeps it (#31973).
    if s.doc.features.get(at).is_some_and(|f| matches!(f.kind, FeatureKind::MeshConvert { .. })) {
        return at;
    }
    s.doc.features.iter().take(at).rposition(|g| s.model.result(g.id).is_some_and(|r| r.state.body(old).is_none())).map_or(0, |i| i + 1)
}

/// Apply one or more validated `(old, target)` body renames on producer feature `fid` in a
/// single document pass: pins later counted/derived bodies, updates `fid`'s stored names
/// (`FrameMember`, `Pattern`, or default/`Import` slots), remaps every other feature via
/// [`remap_feature_bodies`], and updates body-keyed document maps and canvases.
fn apply_feature_body_renames(
    s: &mut Session,
    cmd: &str,
    fid: u64,
    pairs: &[(String, String)],
    renames: &BTreeMap<String, String>,
    st: &solidcraft_doc::ModelState,
) -> Result<()> {
    // Each body is the k-th new body of its feature; its siblings keep the names they have now
    // (unpinned pattern copies would otherwise be renumbered into the freed name, #265). That
    // includes siblings whose stored name is shared: the solids of a STEP file with one label
    // are stored as `X`, `X`, `X` and built as `X`, `X (2)`, `X (3)`, so the stored names are
    // set to the numbered ones, or `X (3)` would turn into `X (2)` once the second solid is
    // renamed. Read the feature's own result so siblings removed by later features keep their
    // names too.
    let made = s.model.result(fid).map_or(&st.bodies, |r| &r.state.bodies);
    // The material a cut kept (#29393) has its names in the feature's `kept_names`, in the order
    // it makes them, apart from the names of its other bodies.
    let siblings: Vec<String> = made.iter().filter(|x| x.feature == fid && !x.kept_removed).map(|x| x.name.clone()).collect();
    // So do the pieces a join split off in its `split_names` (#30840), in the order it lists them.
    let split: Vec<String> = split_pieces(s, fid);
    let split_renames: Vec<(usize, &str)> =
        pairs.iter().filter_map(|(old, target)| split.iter().position(|n| n == old).map(|k| (k, target.as_str()))).collect();
    let kept_siblings: Vec<String> = made.iter().filter(|x| x.feature == fid && x.kept_removed).map(|x| x.name.clone()).collect();
    let kept_index: std::collections::HashMap<&str, usize> = kept_siblings.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
    let kept_renames: Vec<(usize, &str)> =
        pairs.iter().filter_map(|(old, target)| kept_index.get(old.as_str()).map(|k| (*k, target.as_str()))).collect();
    let sibling_index: std::collections::HashMap<&str, usize> = siblings.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
    let indexed: Vec<(&str, usize, &str)> = pairs
        .iter()
        .filter(|(old, _)| !kept_index.contains_key(old.as_str()) && !split.contains(old))
        .map(|(old, target)| (old.as_str(), sibling_index.get(old.as_str()).copied().unwrap_or(0), target.as_str()))
        .collect();
    // A kept body with no name stored for it is numbered by the counter.
    let kept_counted = |f: &solidcraft_doc::Feature, k: usize| f.kept_names.get(k).is_none_or(|n| n.trim().is_empty());
    let (own_left_out, own_layout) =
        s.model.result(fid).map(|r| (r.state.pattern_left_out(fid).to_vec(), r.state.pattern_body_layout(fid).cloned())).unwrap_or_default();
    // A body numbered by the counter (`BodyN`) gives its number back once it has a name of its
    // own, and every counted body after it would move down one (`Body3` becoming `Body1`) and
    // break what names it. Those later features keep the names they made too (#1109): each
    // one's own result holds them, also for bodies a later feature joins away.
    // Bodies later features name after this one (`Top (1)`, a split's other piece) keep their
    // names too: they would otherwise follow it, and break what names them (#3510).
    let at = s.doc.features.iter().position(|f| f.id == fid);
    let any_counts = at
        .and_then(|i| s.doc.features.get(i))
        .is_some_and(|f| indexed.iter().any(|(_, k, _)| counted(f, *k)) || kept_renames.iter().any(|(k, _)| kept_counted(f, *k)));
    let derived_prefixes: Vec<String> = pairs.iter().map(|(old, _)| format!("{old} (")).collect();
    let later: Vec<_> = match at {
        Some(at) => s
            .doc
            .features
            .iter()
            .skip(at + 1)
            .filter_map(|f| {
                let state = &s.model.result(f.id)?.state;
                let made: Vec<String> = state.bodies.iter().filter(|x| x.feature == f.id && !x.kept_removed).map(|x| x.name.clone()).collect();
                let kept: Vec<String> = state.bodies.iter().filter(|x| x.feature == f.id && x.kept_removed).map(|x| x.name.clone()).collect();
                let keep = (any_counts && ((0..made.len()).any(|i| counted(f, i)) || (0..kept.len()).any(|k| kept_counted(f, k))))
                    || made.iter().chain(&kept).any(|n| derived_prefixes.iter().any(|p| n.starts_with(p)));
                keep.then(|| (f.id, made, kept, state.pattern_left_out(f.id).to_vec(), state.pattern_body_layout(f.id).cloned()))
            })
            .collect(),
        None => Vec::new(),
    };
    // Frame members are named by their lines (#4003): each keeps the name it has now on its
    // line, whichever lines come and go later, and each renamed one takes its new name.
    let later_pins: Vec<Option<BTreeMap<String, String>>> = later.iter().map(|(id, ..)| member_pins(s, *id)).collect();
    let own_pins = member_pins(s, fid).and_then(|mut pins| {
        let mut any = false;
        for name in pins.values_mut() {
            if let Some(target) = renames.get(name.as_str()) {
                name.clone_from(target);
                any = true;
            }
        }
        any.then_some(pins)
    });
    let max_k = indexed.iter().map(|(_, k, _)| *k).max().unwrap_or(0);
    let has_chain = renames.values().any(|target| renames.contains_key(target));
    // A pattern's copies named after a source (`Block (2)`) take the source's new name while the
    // pattern is not built yet (#22761). A template names its copies itself (#23605), and a copy
    // another feature already names keeps its name.
    let marker = s.doc.marker.unwrap_or(usize::MAX);
    let unbuilt: HashSet<u64> = s.doc.features.iter().enumerate().filter(|(i, _)| *i >= marker).map(|(_, f)| f.id).collect();
    let follows: Vec<(String, String, String)> = pairs
        .iter()
        .filter_map(|(old, target)| {
            let derived = format!("{old} (");
            let any = s.doc.features.iter().any(|f| {
                unbuilt.contains(&f.id)
                    && matches!(&f.kind, FeatureKind::Pattern { bodies, body_name_template: None, .. }
                        if bodies.iter().any(|b| b.0 == *old) || f.inactive_pattern_pieces.as_ref().is_some_and(|p| p.source() == *old))
                    && f.body_names.iter().chain(f.inactive_pattern_pieces.iter().flat_map(|p| p.names())).any(|n| n.starts_with(&derived))
            });
            any.then(|| (old.clone(), target.clone(), derived))
        })
        .collect();
    let mut taken: HashSet<String> = HashSet::new();
    let mut copies_named_elsewhere: Vec<bool> = Vec::new();
    if !follows.is_empty() {
        taken.extend(st.bodies.iter().map(|b| b.name.clone()));
        for f in &s.doc.features {
            taken.extend(f.body_names.iter().cloned());
            if let FeatureKind::Remove { bodies, .. } = &f.kind {
                taken.extend(bodies.iter().map(|b| b.0.clone()));
            }
        }
        // As the feature's JSON writes the name: a quote or a backslash in it is escaped there.
        copies_named_elsewhere = follows
            .iter()
            .map(|(old, _, derived)| {
                let quoted =
                    serde_json::to_string(derived).map(|json| json.trim_end_matches('"').to_string()).unwrap_or_else(|_| format!("\"{derived}"));
                s.doc.features.iter().any(|f| {
                    !matches!(&f.kind, FeatureKind::Pattern { bodies, .. } if !bodies.is_empty() && bodies.iter().all(|b| b.0 == *old))
                        && (f.participants.iter().any(|b| b.starts_with(derived.as_str()))
                            || serde_json::to_string(&f.kind).is_ok_and(|json| json.contains(&quoted)))
                })
            })
            .collect();
    }

    let first_ref: BTreeMap<&str, usize> = pairs.iter().map(|(old, _)| (old.as_str(), first_reference(s, at, old, &split))).collect();

    let d = s.doc_mut();
    for ((id, made, kept, left_out, layout), pins) in later.iter().zip(later_pins) {
        if let Some(f) = d.feature_mut(*id) {
            if let (Some(pins), FeatureKind::FrameMember { names, .. }) = (pins, &mut f.kind) {
                *names = pins;
                f.body_names.clear();
            } else {
                f.pin_body_names(made, left_out, layout.as_ref());
            }
            if let Some(names) = f.kept_names_pinned(kept) {
                f.kept_names = names;
            }
        }
    }
    let f = d.feature_mut(fid).ok_or_else(|| bad(cmd, "the body's feature is gone"))?;
    if !kept_renames.is_empty() {
        if let Some(names) = f.kept_names_pinned(&kept_siblings) {
            f.kept_names = names;
        }
        for &(k, target) in &kept_renames {
            if let Some(stored) = f.kept_names.get_mut(k) {
                *stored = target.to_string();
            }
            f.set_requested_kept_name(k, target);
        }
    }
    // Only the renamed pieces take another name: the others keep the names stored for them
    // ([`Session::pin_body_names`]).
    for &(k, target) in &split_renames {
        if f.split_names.len() <= k {
            f.split_names.resize(k + 1, String::new());
        }
        if let Some(stored) = f.split_names.get_mut(k) {
            *stored = target.to_string();
        }
    }
    if indexed.is_empty() && (!kept_renames.is_empty() || !split_renames.is_empty()) {
        // Only kept bodies or split-off pieces were renamed: the feature's other names stay.
    } else if let (Some(pins), FeatureKind::FrameMember { names, .. }) = (own_pins, &mut f.kind) {
        *names = pins;
        f.body_names.clear();
    } else if let Some((names, slots)) = f.pattern_pins(&siblings, &own_left_out, own_layout.as_ref()) {
        // A body Pattern keeps the names of the skipped copies and left-out sources in their places.
        f.pattern_names_by_place = f.stores_by_place(siblings.len(), own_layout.as_ref());
        f.body_names = names;
        for &(_, k, target) in &indexed {
            if let Some(slot) = slots.get(k) {
                f.set_requested_body_name(*slot, target);
            }
            if let Some(stored) = slots.get(k).and_then(|slot| f.body_names.get_mut(*slot)) {
                *stored = target.to_string();
            }
        }
    } else if let Some(places) = f.pin_touching_names(&siblings, own_layout.as_ref()) {
        // While some of a Join's copies touch, a piece has the place of one of them, and the names
        // of the others wait in theirs.
        for &(_, k, target) in &indexed {
            let Some(place) = places.get(k) else { continue };
            f.set_requested_body_name(*place, target);
            if let Some(stored) = f.body_names.get_mut(*place) {
                *stored = target.to_string();
            }
        }
    } else {
        // An Import keeps its names by the file's body index, its skipped bodies' too (#2175).
        let slots = f.body_name_slots_left_out(siblings.len().max(max_k + 1), &own_left_out);
        for &(_, k, target) in &indexed {
            if let Some(slot) = slots.get(k) {
                f.set_requested_body_name(*slot, target);
            }
        }
        if let Some(end) = slots.last().map(|s| s + 1).filter(|end| f.body_names.len() < *end) {
            f.body_names.resize(end, String::new());
        }
        for (slot, current) in slots.iter().zip(&siblings) {
            if let Some(stored) = f.body_names.get_mut(*slot) {
                stored.clone_from(current);
            }
        }
        for &(_, k, target) in &indexed {
            if let Some(stored) = slots.get(k).and_then(|slot| f.body_names.get_mut(*slot)) {
                *stored = target.to_string();
            }
        }
    }
    // Later features refer to bodies by name.
    let mut renamed_copies: Vec<(String, String)> = Vec::new();
    // The same renames with the feature that made each body: what kept measurements are found by.
    let maker = |old: &str| st.body(old).map_or(fid, |b| b.feature);
    let mut measured: Vec<(u64, String, String)> = pairs.iter().map(|(old, new)| (maker(old), old.clone(), new.clone())).collect();
    let mut remapped_inactive: Vec<u64> = Vec::new();
    for (i, f) in d.features.iter_mut().enumerate().filter(|(_, f)| f.id != fid) {
        let mut piece_renames: BTreeMap<String, String> = BTreeMap::new();
        // An unbuilt pattern's copies named after a renamed source take the new name (#22761),
        // unless a template names them itself (#23605) or another feature already names a copy.
        if !follows.is_empty() && unbuilt.contains(&f.id) && matches!(&f.kind, FeatureKind::Pattern { body_name_template: None, .. }) {
            // The renames of one call are simultaneous (A -> B with B -> C): each copy follows its
            // own source once, from the name it had before, so a copy of A ends as B's, not C's.
            let before = f.body_names.clone();
            let before_pieces: Vec<String> = f.inactive_pattern_pieces.as_ref().map(|p| p.names().to_vec()).unwrap_or_default();
            for ((old, target, derived), named_elsewhere) in follows.iter().zip(&copies_named_elsewhere) {
                if !*named_elsewhere
                    && matches!(&f.kind, FeatureKind::Pattern { bodies, body_name_template: None, .. }
                        if bodies.iter().any(|b| b.0 == *old) || f.inactive_pattern_pieces.as_ref().is_some_and(|p| p.source() == *old))
                {
                    let renamed: Vec<(usize, String)> = before
                        .iter()
                        .enumerate()
                        .filter_map(|(i, stored)| copy_number(stored, derived).map(|number| (i, format!("{target} ({number})"))))
                        .collect();
                    if renamed.iter().all(|(i, new)| before.get(*i) == Some(new) || !taken.contains(new)) {
                        for (i, new) in renamed {
                            if let Some(name) = f.body_names.get_mut(i) {
                                *name = new;
                            }
                        }
                    }
                    let piece_derived: Vec<(usize, String)> = before_pieces
                        .iter()
                        .enumerate()
                        .filter_map(|(i, stored)| copy_number(stored, derived).map(|number| (i, format!("{target} ({number})"))))
                        .collect();
                    if piece_derived.iter().all(|(i, new)| before_pieces.get(*i) == Some(new) || !taken.contains(new)) {
                        for (i, new) in piece_derived {
                            if let Some(orig) = before_pieces.get(i)
                                && orig != &new
                            {
                                piece_renames.insert(orig.clone(), new);
                            }
                        }
                    }
                }
            }
            for (orig, final_name) in before.iter().zip(&f.body_names) {
                if orig != final_name {
                    renamed_copies.push((orig.clone(), final_name.clone()));
                    measured.push((f.id, orig.clone(), final_name.clone()));
                    piece_renames.entry(orig.clone()).or_insert_with(|| final_name.clone());
                }
            }
        }
        // A solid named after its mesh follows the mesh's new name (#31973).
        if let FeatureKind::MeshConvert { body, .. } = &f.kind
            && let Some(target) = renames.get(&body.0)
            && first_ref.get(body.0.as_str()).is_none_or(|from| *from <= i)
            && let Some(stored) = f.body_names.first_mut()
            && *stored == body.0
        {
            stored.clone_from(target);
        }
        if first_ref.values().all(|from| *from <= i) {
            remap_feature_bodies(f, cmd, renames, has_chain)?;
            for (o, t) in renames {
                piece_renames.entry(o.clone()).or_insert_with(|| t.clone());
            }
        } else {
            let own: BTreeMap<String, String> = renames
                .iter()
                .filter(|(old, _)| first_ref.get(old.as_str()).is_none_or(|from| *from <= i))
                .map(|(o, t)| (o.clone(), t.clone()))
                .collect();
            if !own.is_empty() {
                remap_feature_bodies(f, cmd, &own, has_chain)?;
                for (o, t) in &own {
                    piece_renames.entry(o.clone()).or_insert_with(|| t.clone());
                }
            }
        }
        if !piece_renames.is_empty()
            && let Some(pieces) = f.inactive_pattern_pieces.as_mut()
            && std::sync::Arc::make_mut(pieces).remap_bodies(&piece_renames)
        {
            remapped_inactive.push(f.id);
        }
    }
    d.rename_body_keys_batch(pairs);
    d.rename_body_keys_batch(&renamed_copies);
    d.rename_measured_bodies(&measured);
    if !d.canvases.is_empty() {
        d.rename_canvas_bodies_batch(pairs, st);
    }
    let mut logged: Vec<(String, String)> = Vec::with_capacity(pairs.len() + renamed_copies.len());
    logged.extend(pairs.iter().cloned());
    logged.extend(renamed_copies);
    d.note_body_renames(logged);
    for id in remapped_inactive {
        s.forget_noted_pattern(id);
    }
    Ok(())
}

/// Rename the body `given` (or the body a placed copy's name shows) to `name`. With
/// `move_removed`, a body a Remove feature removed, or another feature used up, under `name` moves
/// aside first ([`move_removed_body_aside`]), and the name is refused when it can't. So is the name of a
/// body that isn't in the model and that a feature uses together with this one ([`used_together`]) or
/// would take for it ([`mistaken_once_back`]).
/// Without `move_removed`, the name of a removed body is refused, and that of a used-up body or one that
/// isn't in the model is not looked at.
pub(super) fn rename_one(s: &mut Session, cmd: &str, given: &str, name: &str, move_removed: bool) -> Result<BodyRenamed> {
    // A placed copy's name (`KB (K:2)`, the name the browser lists a pasted placement's body by)
    // means the body it shows, as appearance.assign takes it (#9740): renaming it renames that body,
    // in every placement of its component (#10017).
    let old = s.own_body_name(given).ok_or_else(|| bad(cmd, format!("no body `{given}`")))?;
    if name == old {
        return Ok(BodyRenamed { body: old, name: name.to_string(), renamed: Vec::new(), param_warnings: Vec::new() });
    }
    {
        let st = s.model.state();
        validate_body_rename(s, cmd, &old, name, |n| st.body(n).is_some(), None)?;
    }
    let moved = match move_removed_body_aside(s, cmd, name, std::slice::from_ref(&old), move_removed)? {
        // A body used up by a Combine moves aside too when the design keeps settings for it, or
        // the renamed body would take them over (#41597).
        Aside::Free if move_removed => match move_recorded_body_aside(s, cmd, name, std::slice::from_ref(&old)) {
            Aside::Free => false,
            Aside::Moved => true,
            Aside::UsedUp(taker) | Aside::Kept(taker) => {
                return Err(bad(
                    cmd,
                    format!(
                        "`{name}` still keeps the material or other settings of a body that `{taker}` took, and that body can't take another name (a feature is suppressed or fails, or two bodies had the name); choose a different body name"
                    ),
                ));
            }
        },
        Aside::Free => false,
        Aside::Moved => true,
        Aside::UsedUp(user) => {
            return Err(bad(cmd, format!("`{name}` is still the name of a body that feature `{user}` used up; choose a different body name")));
        }
        Aside::Kept(remove) => {
            let st = s.model.state();
            validate_body_rename(s, cmd, &old, name, |n| st.body(n).is_some(), Some(&remove))?;
            false
        }
    };
    if move_removed && let Some(UsedTogether { feature, .. }) = used_together(s, std::slice::from_ref(&old), |n| n == name).first() {
        return Err(bad(
            cmd,
            format!(
                "`{feature}` uses both `{old}` and a body called `{name}` that isn't in the model now (it is used up, or its feature is suppressed, fails or lies past the history marker), so they can't share that name; choose a different body name"
            ),
        ));
    }
    if move_removed && let Some((UsedTogether { feature, .. }, maker)) = mistaken_once_back(s, std::slice::from_ref(&old), |n| n == name).first() {
        return Err(bad(
            cmd,
            format!(
                "`{name}` is the name of a body of feature `{maker}`, which is suppressed, after the history marker or failing now, and `{feature}` would use the wrong one of the two once it is back; choose a different body name"
            ),
        ));
    }
    let previous = s.doc.clone();
    let st = s.model.state();
    let placed = s.doc.body_frames_with_source(&st);
    let maker = st.body(&old).ok_or_else(|| bad(cmd, format!("no body `{old}`")))?.feature;
    // A piece a join split off is still its first piece's feature's body, but its name is kept on
    // the join (#30840).
    let fid = join_piece_owner(s, &st, &old).unwrap_or(maker);
    let pairs = vec![(old.clone(), name.to_string())];
    let renames = BTreeMap::from([(old.clone(), name.to_string())]);
    let from = first_reference(s, s.doc.features.iter().position(|f| f.id == fid), &old, &split_pieces(s, fid));
    apply_feature_body_renames(s, cmd, fid, &pairs, &renames, &st)?;
    // A sketch projecting the body in another placement of its component keeps it.
    super::sketch_project::follow_placed_renames(s.doc_mut(), &st, &placed, Some((&old, name, from)));
    s.remember_body_rename(&previous, &old, name);
    if moved {
        // The command changed two names, so the refresh after it can't follow this rename on its
        // own: the selection and the hidden and locked bodies follow it here.
        s.refresh_from(&previous, false);
    }
    Ok(BodyRenamed { body: old, name: name.to_string(), renamed: Vec::new(), param_warnings: Vec::new() })
}

/// Batch version of [`rename_one`] for `component.relink` (`names: "sync"`, `move_removed = false`)
/// on an import feature `fid`: validates each `(old, _slot, target)` via [`validate_body_rename`]
/// (a taken `target` gives a numbered name), records per-body warnings, applies all accepted
/// renames in a single pass via [`apply_feature_body_renames`], records body-rename history, and
/// refreshes once. Returns `true` when at least one body was renamed.
pub(super) fn rename_import_bodies_batch(
    s: &mut Session,
    cmd: &str,
    fid: u64,
    candidates: &[(String, usize, String)],
    warnings: &mut Vec<String>,
) -> bool {
    if candidates.is_empty() {
        return false;
    }
    let st = s.model.state();
    let mut live_names: HashSet<String> = st.bodies.iter().map(|b| b.name.clone()).collect();
    let mut remove_targets: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for f in &s.doc.features {
        if let FeatureKind::Remove { bodies, .. } = &f.kind {
            for b in bodies {
                remove_targets.entry(b.0.clone()).or_insert_with(|| f.name.clone());
            }
        }
    }

    // A name the design keeps settings under for a body that is gone (one a Combine used up) is not
    // free either: a body renamed to it would take or overwrite them (#42592).
    let kept = super::clipboard::gone_body_names(s);

    // The bodies whose new name is free are renamed first, in order, and so is a body whose new
    // name a body renamed before it frees (a source whose names shift along its bodies). Next,
    // any body whose target is genuinely blocked outside the remaining batch (another body outside
    // this batch, an already-planned target, or a Remove feature) takes the first free `name (2)`,
    // `name (3)`… as Insert Design names it (or keeps its own numbered name), which may free its
    // old name for a body waiting on it. Only when every remaining body wants a name held by
    // another remaining body (a pure permutation cycle such as `A <-> B` or `A -> B -> C -> A`)
    // is that cycle accepted simultaneously with no collision warning. A numbered name is none of
    // the names the batch asks for, so it can't take a later body's name.
    let wanted: HashSet<&str> = candidates.iter().map(|(_, _, target)| target.as_str()).collect();
    // `(old, name, target, why)`: the renames to make, with why a body takes a numbered name.
    let mut planned: Vec<(String, String, String, Option<String>)> = Vec::new();
    let mut pending: Vec<&(String, usize, String)> = candidates.iter().collect();
    while !pending.is_empty() {
        if let Some(at) = pending.iter().position(|(_, _, target)| {
            !live_names.contains(target.as_str()) && !remove_targets.contains_key(target.as_str()) && !kept.contains(target)
        }) {
            let (old, _slot, target) = pending.remove(at);
            if let Err(e) =
                validate_body_rename(s, cmd, old, target, |n| live_names.contains(n), remove_targets.get(target.as_str()).map(String::as_str))
            {
                warnings.push(format!("body {old} keeps its name instead of {target}: {e}"));
                continue;
            }
            live_names.remove(old.as_str());
            live_names.insert(target.clone());
            if let Some(remove) = remove_targets.remove(old.as_str()) {
                remove_targets.entry(target.clone()).or_insert(remove);
            }
            planned.push((old.clone(), target.clone(), target.clone(), None));
            continue;
        }

        let pending_olds: HashSet<&str> = pending.iter().map(|(old, _, _)| old.as_str()).collect();
        if let Some(at) = pending.iter().position(|(_, _, target)| {
            remove_targets.contains_key(target.as_str()) || kept.contains(target) || !pending_olds.contains(target.as_str())
        }) {
            let (old, _slot, target) = pending.remove(at);
            let clash = if live_names.contains(target.as_str()) {
                Some(format!("another body is called `{target}`"))
            } else {
                remove_targets.get(target.as_str()).map(|remove| format!("`{target}` is still used by Remove feature `{remove}`")).or_else(|| {
                    kept.contains(target).then(|| format!("`{target}` still keeps the material or other settings of a body that is gone"))
                })
            };
            let why = clash.as_deref().unwrap_or("");
            let free = |c: &str| c == old || (!live_names.contains(c) && !remove_targets.contains_key(c) && !kept.contains(c) && !wanted.contains(c));
            // Every taken name can rule out one candidate at most.
            let tries = live_names.len() + remove_targets.len() + kept.len() + wanted.len() + 2;
            let name = match (2..=tries).map(|k| format!("{target} ({k})")).find(|c| free(c)).filter(|c| c.chars().count() <= MAX_BODY_NAME) {
                // Already the numbered name an earlier sync gave it.
                Some(name) if name == *old => {
                    warnings.push(format!("body {old} keeps its name instead of {target}: {why}"));
                    continue;
                }
                Some(name) => name,
                None => {
                    warnings.push(format!("body {old} keeps its name instead of {target}: {why}"));
                    continue;
                }
            };
            if let Err(e) =
                validate_body_rename(s, cmd, old, &name, |n| live_names.contains(n), remove_targets.get(name.as_str()).map(String::as_str))
            {
                warnings.push(format!("body {old} keeps its name instead of {target}: {e}"));
                continue;
            }
            live_names.remove(old.as_str());
            live_names.insert(name.clone());
            if let Some(remove) = remove_targets.remove(old.as_str()) {
                remove_targets.entry(name.clone()).or_insert(remove);
            }
            planned.push((old.clone(), name, target.clone(), clash));
            continue;
        }

        // Every remaining pending candidate wants a name held by another pending candidate (and
        // not by any Remove feature), so following `old -> target` reaches a pure cycle.
        let by_old: std::collections::HashMap<&str, usize> = pending.iter().enumerate().map(|(i, (old, _, _))| (old.as_str(), i)).collect();
        let mut seen: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        let mut path: Vec<usize> = Vec::new();
        let mut cur = 0usize;
        let cycle_start = loop {
            if let Some(&pos) = seen.get(&cur) {
                break Some(pos);
            }
            seen.insert(cur, path.len());
            path.push(cur);
            match pending.get(cur).and_then(|(_, _, target)| by_old.get(target.as_str())) {
                Some(&next) => cur = next,
                None => break None,
            }
        };
        // No cycle (the two passes above take every such rename, so this is not reached): the
        // bodies left keep their names.
        let Some(cycle_start) = cycle_start else {
            for (old, _slot, target) in pending.drain(..) {
                warnings.push(format!("body {old} keeps its name instead of {target}: `{target}` is not free"));
            }
            break;
        };
        let mut cycle_indices: Vec<usize> = path[cycle_start..].to_vec();
        cycle_indices.sort_unstable();
        let cycle_olds: HashSet<&str> = cycle_indices.iter().map(|&i| pending[i].0.as_str()).collect();
        let mut invalid: Option<(usize, String)> = None;
        for &i in &cycle_indices {
            let (old, _slot, target) = pending[i];
            if let Err(e) = validate_body_rename(
                s,
                cmd,
                old,
                target,
                |n| live_names.contains(n) && (n == old || !cycle_olds.contains(n)),
                remove_targets.get(target.as_str()).map(String::as_str),
            ) {
                invalid = Some((i, e.to_string()));
                break;
            }
        }
        if let Some((bad_idx, err)) = invalid {
            let (old, _slot, target) = pending.remove(bad_idx);
            warnings.push(format!("body {old} keeps its name instead of {target}: {err}"));
            continue;
        }
        let mut cycle_items: Vec<&(String, usize, String)> = Vec::with_capacity(cycle_indices.len());
        for &i in cycle_indices.iter().rev() {
            cycle_items.push(pending.remove(i));
        }
        cycle_items.reverse();
        let moved_removes: Vec<(String, String)> =
            cycle_items.iter().filter_map(|(old, _, target)| remove_targets.remove(old.as_str()).map(|rem| (target.clone(), rem))).collect();
        for (target, rem) in moved_removes {
            remove_targets.entry(target).or_insert(rem);
        }
        for (old, _slot, target) in cycle_items {
            planned.push((old.clone(), target.clone(), target.clone(), None));
        }
    }

    if planned.is_empty() {
        return false;
    }
    let numbered_note = |old: &str, name: &str, target: &str, why: &str| format!("body {old} is called {name} instead of {target}: {why}");

    let before_doc = s.doc.clone();
    let placed = s.doc.body_frames_with_source(&st);
    let pairs: Vec<(String, String)> = planned.iter().map(|(old, name, ..)| (old.clone(), name.clone())).collect();
    let renames_btree: BTreeMap<String, String> = pairs.iter().cloned().collect();

    if apply_feature_body_renames(s, cmd, fid, &pairs, &renames_btree, &st).is_err() {
        // Fall back to sequential per-body renames to isolate a single body's anchor/JSON error.
        s.doc = before_doc;
        let mut any = false;
        for (old, name, target, clash) in &planned {
            let before = s.doc.clone();
            match rename_one(s, cmd, old, name, false) {
                Ok(_) => {
                    s.refresh();
                    any = true;
                    if let Some(why) = clash {
                        warnings.push(numbered_note(old, name, target, why));
                    }
                }
                Err(e) => {
                    s.doc = before;
                    s.refresh();
                    warnings.push(format!("body {old} keeps its name instead of {target}: {e}"));
                }
            }
        }
        return any;
    }

    for (old, name, target, clash) in &planned {
        if let Some(why) = clash {
            warnings.push(numbered_note(old, name, target, why));
        }
    }
    s.follow_body_renames_batch(&before_doc, &st, &renames_btree);
    s.refresh();
    // Resolve placed-body projection/tool renames against the post-batch model state so a name
    // freed by an earlier rename in this batch does not collide under WorldNames.
    if !placed.is_empty() {
        let post_st = s.model.state();
        if super::sketch_project::follow_placed_renames_batch_session(s, &post_st, &placed, &renames_btree) {
            s.refresh();
        }
    }

    true
}

/// Rename bodies feature `fid` makes, `(old, new)` all at once, for `timeline.redefine`: also those a
/// later feature takes away, which goes on doing so by the new name (#43075). What is kept under the
/// names of `gone`, bodies the edit takes away, goes when another body takes the name. The caller
/// has seen that no other body has any of the names. False, with nothing changed, when a feature
/// can't follow.
pub(super) fn rename_made_bodies(s: &mut Session, fid: u64, pairs: &[(String, String)], gone: &BTreeSet<String>) -> bool {
    if pairs.is_empty() {
        return true;
    }
    let Some(made) = s.model.result(fid).map(|r| r.state.clone()) else { return false };
    // Each body is there in the model shown, or else in what the feature made.
    let shown = s.model.state();
    let st = if pairs.iter().all(|(old, _)| shown.body(old).is_some()) { shown } else { made };
    let before = s.doc.clone();
    let placed = s.doc.body_frames_with_source(&st);
    let renames: BTreeMap<String, String> = pairs.iter().cloned().collect();
    let taken: BTreeSet<String> = pairs.iter().map(|(_, new)| new).filter(|new| gone.contains(*new)).cloned().collect();
    if !taken.is_empty() {
        s.doc_mut().forget_bodies(&taken);
    }
    if apply_feature_body_renames(s, "timeline.redefine", fid, pairs, &renames, &st).is_err() {
        s.doc = before;
        return false;
    }
    let copies = placed.iter().filter(|(_, own, ..)| taken.contains(own)).map(|(shown, ..)| shown.clone());
    show_as_new(s, copies.chain(taken.iter().cloned()).collect());
    s.follow_body_renames_batch(&before, &st, &renames);
    s.refresh();
    if !placed.is_empty() {
        let state = s.model.state();
        if super::sketch_project::follow_placed_renames_batch_session(s, &state, &placed, &renames) {
            s.refresh();
        }
    }
    true
}

/// The body names that the steps after feature `fid` use.
pub(super) fn names_later_steps_use(s: &Session, fid: u64) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let Some(at) = s.doc.feature_index(fid) else { return names };
    for f in s.doc.features.iter().skip(at + 1) {
        names.extend(f.participants.iter().cloned());
        // Those outside `BODY_KEYS` too, such as the body whose edges a pipe runs along (`path_body`).
        names.extend(f.kind.input_bodies());
        if let Ok(kind) = serde_json::to_value(&f.kind) {
            collect_body_names(kind, false, 0, &mut names);
        }
    }
    names
}

/// Drop what is kept under `names`, of bodies that are gone and whose names new bodies take.
pub(super) fn forget_gone_bodies(s: &mut Session, names: &BTreeSet<String>) {
    if names.is_empty() {
        return;
    }
    let placed = s.doc.body_frames_with_source(&s.model.state());
    s.doc_mut().forget_bodies(names);
    let copies = placed.iter().filter(|(_, own, ..)| names.contains(own)).map(|(shown, ..)| shown.clone());
    show_as_new(s, copies.chain(names.iter().cloned()).collect());
}

/// A body that takes the name of one that is gone is not hidden, locked, see-through or selected for it.
fn show_as_new(s: &mut Session, shown: BTreeSet<String>) {
    s.selection.retain(|item| item.body_name().is_none_or(|name| !shown.contains(name)));
    s.forget_display_of(&shown);
}

/// Whether sketch `id` fails on its new plane (`trial`) only for projections it lost, so the
/// plane is no reason to refuse: a lost projection fails a sketch on any plane, and a name is
/// looked up on its body, not on the plane, so no plane loses one more. On its old plane (`before`,
/// the design with the old plane up to the sketch) it failed for the same projections or a subset
/// of them, or it failed before reaching them (its own plane was lost).
pub(crate) fn only_lost_before(before: &solidcraft_doc::Model, trial: &Session, id: u64) -> bool {
    let Some(now) = trial.model.result(id).and_then(|r| r.lost_projections.clone()) else { return false };
    let earlier = match before.result(id) {
        Some(r) if r.error.is_some() && r.lost_projections.is_none() => true,
        Some(r) => r.lost_projections.as_ref().is_some_and(|was| now.iter().all(|l| was.iter().any(|w| w.link == l.link))),
        None => false,
    };
    earlier && trial.model.failed_sketch_shown(&trial.doc, id).is_some()
}

/// Validated placement and explicit-plane frame shared by `redefine_sketch`, `redefine_in_place`,
/// and `redefine_after` so invalid inputs fail before any timeline reorder runs.
struct RedefineTarget {
    author_path: Vec<u64>,
    frame: Option<&'static str>,
    placement: solidcraft_doc::Mat,
}

fn redefine_sketch(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.redefine";
    let key = match p.get("sketch") {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(x)) => x.clone(),
        _ => return Err(bad(cmd, "`sketch` must be an id or name")),
    };
    let id = match super::features::find_sketch(s, &key, cmd)? {
        Some(f) => f.id,
        None => return Err(bad(cmd, format!("no sketch `{key}`"))),
    };
    if p.get("plane").is_none() && (p.get("attachment").is_none() || ["offset", "flip", "frame"].iter().any(|key| p.get(key).is_some())) {
        return Err(bad(cmd, "`plane` is required"));
    }
    let feature = s.doc.feature(id).ok_or_else(|| bad(cmd, "sketch disappeared"))?;
    let component = feature.component;
    let author_path = super::sketch::author_path_for_rebind(s, feature, p, cmd)?;
    let frame = super::sketch::plane_frame(p, cmd)?;
    let placement = solidcraft_doc::EmbossFace::component_frame(&s.placed_document(), component, &author_path)?;
    let target = RedefineTarget { author_path, frame, placement };
    let later = later_plane(s, id, p, cmd)?;
    // The construction planes the sketch is on now.
    let on = match &feature.kind {
        FeatureKind::Sketch { plane, .. } => FeatureKind::ConstructionPlane { plane: plane.clone() }.referenced_features(),
        _ => Vec::new(),
    };
    let out = match later {
        // In place, the sketch would stay where the plane was saved instead of following it. One
        // that is on this plane already, in a saved design, moves too when nothing needs it where
        // it is. Otherwise it is edited in place, and the reply says why it did not move.
        Some(plane) if s.doc.later_face_plane(vec![plane], id).is_some() => match redefine_after(s, id, plane, p, cmd, &target) {
            Err(error) if on.contains(&plane) => {
                let why = match error {
                    crate::EngineError::BadParams { msg, .. } => msg,
                    other => other.to_string(),
                };
                let mut out = redefine_in_place(s, id, p, cmd, &target)?;
                let note = format!("the sketch stays where it is in the timeline: {why}");
                out.note = Some(match out.note.take() {
                    Some(frame) => format!("{note}; {frame}"),
                    None => note,
                });
                out
            }
            moved => moved?,
        },
        later => match redefine_in_place(s, id, p, cmd, &target) {
            Ok(out) => out,
            // A construction plane made after the sketch may be built from features that come after
            // the sketch too, which redefine can't see where the sketch is (#14675). The sketch moves
            // to just after the plane first, in the same step.
            Err(error) => match later {
                Some(plane) => redefine_after(s, id, plane, p, cmd, &target)?,
                None => return Err(error),
            },
        },
    };
    reply(cmd, out)
}

/// The construction plane `p` names, as its feature id, when it comes after sketch `id` in the
/// timeline.
fn later_plane(s: &Session, id: u64, p: &Value, cmd: &str) -> Result<Option<u64>> {
    let Some(v @ (Value::String(_) | Value::Number(_))) = p.get("plane") else { return Ok(None) };
    let solidcraft_doc::PlaneRef::Construction { feature, .. } = super::features::plane_param(s, Some(v), cmd)? else { return Ok(None) };
    let sketch = s.doc.feature_index(id).ok_or_else(|| bad(cmd, "sketch disappeared"))?;
    Ok(s.doc.feature_index(feature.0).filter(|at| *at > sketch).map(|_| feature.0))
}

/// Redefine sketch `id` onto construction plane `plane`, which comes after it: the sketch moves to
/// just after the plane in the timeline, then goes on it. Refused, with why, when the plane uses
/// the sketch or the move breaks a feature that worked.
fn redefine_after(s: &mut Session, id: u64, plane: u64, p: &Value, cmd: &str, target: &RedefineTarget) -> Result<RedefineSketchResult> {
    let name = |s: &Session, id: u64| s.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
    let (sketch, plane_name) = (name(s, id), name(s, plane));
    let to = s.doc.feature_index(plane).ok_or_else(|| bad(cmd, "plane disappeared"))?;
    let from = s.doc.feature_index(id).ok_or_else(|| bad(cmd, "sketch disappeared"))?;
    let later = format!("{plane_name} comes after {sketch} in the timeline");
    if s.doc.marker.is_some_and(|marker| from < marker && to >= marker) {
        return Err(bad(cmd, format!("{later} and after the history marker: move the marker past {plane_name} first")));
    }
    let mut moved = s.scratch();
    super::edit::reorder(&mut moved, &json!({"feature": id, "position": to, "allow_errors": true}))
        .map_err(|error| bad(cmd, format!("{later}, and {sketch} can't move after it: {error}")))?;
    // Over the whole history: a feature behind the history marker that the move breaks counts too,
    // and one that failed before the move doesn't.
    let broken: Vec<(String, String)> = super::edit::newly_broken_in_history(&s.doc, &s.model, &moved.doc, &moved.model)
        .into_iter()
        // The sketch itself gets its new plane next.
        .filter(|(feature, _)| *feature != sketch)
        .collect();
    if broken.iter().any(|(feature, _)| *feature == plane_name) {
        return Err(bad(
            cmd,
            format!("{plane_name} uses {sketch}, directly or through a feature made from it, so {sketch} can't go on {plane_name}"),
        ));
    }
    if !broken.is_empty() {
        let list: Vec<String> = broken.iter().map(|(feature, error)| format!("{feature} ({error})")).collect();
        return Err(bad(
            cmd,
            format!(
                "{later}, so {sketch} would have to move after {plane_name}, and that breaks {}; move those features after {plane_name} first",
                list.join("; ")
            ),
        ));
    }
    let mut out = redefine_in_place(&mut moved, id, p, cmd, target)?;
    s.doc = moved.doc;
    s.pending_moves = moved.pending_moves;
    s.exploded = moved.exploded;
    let note = format!("{sketch} moved after {plane_name} in the timeline, because {later}");
    out.note = Some(match out.note.take() {
        Some(frame) => format!("{note}; {frame}"),
        None => note,
    });
    Ok(out)
}

/// Redefine sketch `id` where it is in the timeline: its new plane may only use what comes before it.
fn redefine_in_place(s: &mut Session, id: u64, p: &Value, cmd: &str, target: &RedefineTarget) -> Result<RedefineSketchResult> {
    let feature = s.doc.feature(id).ok_or_else(|| bad(cmd, "sketch disappeared"))?;
    let component = feature.component;
    let index = s.doc.feature_index(id).ok_or_else(|| bad(cmd, "sketch disappeared"))?;
    let marker = s.doc.marker;
    let worked = super::working_features(s);
    let mut baseline = s.scratch();
    baseline.doc_mut().marker = Some(index + 1);
    baseline.refresh();
    let visible_geometry = baseline.model.state().sketch(id).map(|resolved| resolved.sketch.clone());
    let evaluated_plane = baseline.model.state().sketch(id).map(|resolved| resolved.plane);
    let mut trial = s.scratch();
    trial.active_component = component;
    trial.active_occurrence_path = (!target.author_path.is_empty()).then(|| target.author_path.clone());
    // A new attachment may only depend on geometry preceding this sketch.
    trial.doc_mut().marker = Some(index);
    trial.refresh();
    let old_anchor = trial
        .doc
        .feature(id)
        .and_then(|feature| match &feature.kind {
            FeatureKind::Sketch { plane, .. } => super::sketch::face::anchor(plane),
            _ => None,
        })
        .cloned();
    let (mut plane, flipped) = if p.get("plane").is_none() {
        // Editing only the local frame must retain the exact face, offset and side.
        let FeatureKind::Sketch { plane, .. } = &feature.kind else { return Err(bad(cmd, "sketch disappeared")) };
        let support = match plane {
            PlaneRef::Attached { base, .. } => base.as_ref(),
            other => other,
        };
        (support.clone(), None)
    } else {
        let mut plane = super::sketch::plane_ref_numbers_with(&trial, p, cmd, super::sketch::face::IndexMode::MayBeStale)?;
        if super::sketch::face::is_face(p) {
            super::sketch::face::capture_positions(&mut trial, &plane)?;
        }
        // Compare the destination in the author frame that the saved sketch will use.
        solidcraft_doc::capture_sketch_plane_placement(&trial.design_document(), &mut plane, component, &trial.active_component_frame())?;
        // A plane on a face that comes after the sketch is found where the sketch's build finds it.
        let model = trial.model.state();
        let state = trial.doc.state_to_build(&model, feature);
        let flipped = match p.get("flip") {
            None | Some(Value::Null) if !super::sketch::face::is_face(p) => {
                keep_facing(&trial, &state, id, evaluated_plane, &plane, p.get("attachment").is_none())
            }
            _ => super::sketch::flip_param(&trial, &state, p, &plane, cmd)?,
        };
        if let Some(about_y) = flipped {
            plane = PlaneRef::Flipped { base: Box::new(plane), about_y };
        }
        (plane, flipped)
    };
    if p.get("attachment").is_none()
        && let FeatureKind::Sketch { plane: PlaneRef::Attached { attachment, .. }, .. } = &feature.kind
    {
        plane = PlaneRef::Attached { base: Box::new(plane), attachment: attachment.clone() };
    } else {
        super::construct::attach(&trial, p, cmd, &mut plane)?;
    }
    if let Some(anchor) = old_anchor
        && super::sketch::face::anchor(&plane)
            .is_none_or(|next| next.target != anchor.target || next.component != anchor.component || next.path != anchor.path)
    {
        // design-only: Redefine Sketch Plane edits the design's sketch feature.
        let sketch = trial.doc_mut().sketch_mut(id)?;
        if let Some(mut visible) = visible_geometry {
            let constraints: std::collections::BTreeMap<_, _> =
                sketch.constraints.iter().map(|constraint| (constraint.id.clone(), constraint.clone())).collect();
            for constraint in &mut visible.constraints {
                if let Some(original) = constraints.get(&constraint.id) {
                    if std::mem::discriminant(&constraint.kind) != std::mem::discriminant(&original.kind) {
                        return Err(bad(cmd, "a dimension role changed during border refresh; repair it explicitly before rebinding"));
                    }
                    // Keep evaluated entity indices after linked topology rebuilds.
                    constraint.param = original.param.clone();
                    constraint.driven = original.driven;
                    constraint.text = original.text;
                    if let Some(value) = original.kind.value() {
                        constraint.kind.set_value(value);
                    }
                }
            }
            *sketch = visible;
        }
        let affected: Vec<_> = sketch
            .links
            .iter()
            .filter(|link| {
                link.auto_face
                    && link.face_name.as_ref() == Some(&anchor.target.name)
                    && matches!(&link.source,solidcraft_sketch::LinkSource::Face {body,..} if *body==anchor.target.body)
            })
            .map(|link| link.id.clone())
            .collect();
        for link in affected {
            sketch.break_link(&link)?;
        }
    }
    if let Some(FeatureKind::Sketch { plane: slot, sketch }) = trial.doc_mut().feature_mut(id).map(|feature| &mut feature.kind) {
        *slot = plane;
        sketch.plane_translation = None;
        // Somebody has picked this plane: a sketch started by 3D Sketch now draws on it.
        sketch.view.no_plane_chosen = false;
    }
    // An offset is an input of the sketch, named as when the sketch is made at one.
    trial.doc_mut().name_feature_inputs(id);
    trial.doc_mut().marker = Some(index + 1);
    trial.refresh();
    if let Some(error) = trial.model.result(id).and_then(|result| result.error.as_ref())
        && !only_lost_before(&baseline.model, &trial, id)
    {
        return Err(bad(cmd, error.clone()));
    }
    trial.doc_mut().marker = marker;
    trial.refresh();
    // The session evaluates the design after the command, so the trial's model is asked (#42977).
    let failing = super::newly_failing_features(&trial, &worked);
    s.doc = trial.doc;
    s.pending_moves = trial.pending_moves;
    // The trial's joint solve moves a shown view's placements with the parts (`joints.rs`).
    s.exploded = trial.exploded;
    s.pending_move_records = trial.pending_move_records;

    let attachment = s.doc.feature(id).and_then(|feature| match &feature.kind {
        FeatureKind::Sketch { plane, .. } => {
            Some(if super::sketch::face::anchor(plane).is_some() { RedefineAttachment::ExactFace } else { RedefineAttachment::Fixed })
        }
        _ => None,
    });
    let note = target.frame.and_then(|f| super::sketch::frame_note(Some(f), &target.placement)).map(str::to_string);
    let frame = target.frame.and_then(PlaneFrame::from_name);
    let flip = flipped.map(|about_y| if about_y { FlipAxis::Y } else { FlipAxis::X });
    Ok(RedefineSketchResult { sketch: id, attachment, flip, frame, note, failing, created: None, param_warnings: Vec::new() })
}

/// Moved onto a plane whose normal points against the one it is on now, a sketch would come
/// out back to front and upside down (#11467): a sketch drawn from the front on XZ is turned to
/// face the viewer, and an offset of XZ is not. `Some(about_y)`: the half turn of the new plane
/// (as `sketch.create`'s `flip`) that keeps it facing the same way, about whichever in-plane axis
/// keeps the sketch's x and y closest to where they were. `None` when it already faces that
/// way, or when either plane cannot be placed (a lost face: nothing to keep).
///
/// `evaluated`: where the sketch is now as the model placed it (a face attachment follows its
/// face, which may have turned since it was picked); without it, its stored plane. `state`: the
/// model before the sketch.
fn keep_facing(
    s: &Session,
    state: &solidcraft_doc::ModelState,
    sketch: u64,
    evaluated: Option<cad_values::Plane>,
    next: &PlaneRef,
    retain: bool,
) -> Option<bool> {
    use solidcraft_geom::{PlaneGeom, Vec3Geom};
    let vals = s.doc.evaluation_values();
    let FeatureKind::Sketch { plane: stored, .. } = &s.doc.feature(sketch)?.kind else { return None };
    // When retaining a local frame, compare the evaluated sketch with the destination
    // carrying that same frame. A replacement rotation is an explicit change of facing,
    // so compare just the two supports before applying it.
    let (now, next) = if let PlaneRef::Attached { attachment, .. } = stored
        && retain
    {
        let candidate = PlaneRef::Attached { base: Box::new(next.clone()), attachment: attachment.clone() };
        (evaluated?, super::sketch::resolve_attached_frame(s, state, &candidate).ok()?)
    } else {
        let now = match (stored, evaluated) {
            (PlaneRef::Attached { base, .. }, _) => s.doc.resolve_attached_plane(&vals, base, s.active_component, state, state).ok()?,
            (_, Some(plane)) => plane,
            (_, None) => s.doc.resolve_plane_in(&vals, stored, 0, s.active_component, Some(state)).ok()?,
        };
        (now, s.doc.resolve_plane_in(&vals, next, 0, s.active_component, Some(state)).ok()?)
    };
    if now.normal().dot(next.normal()) >= -1e-9 {
        return None;
    }
    // A half turn about x reverses y, about y reverses x: keep the axis that agrees more.
    Some(next.y.dot(now.y) > next.x.dot(now.x))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    /// #28152: a construction plane named like a body. A body is named by text, so the name
    /// reached the plane: Isolate refused ("no body") and Hide hid the plane. The name is the
    /// body's; the plane is reached by its feature id.
    #[test]
    fn a_body_sharing_its_name_with_a_plane_is_isolated_hidden_and_shown() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"body_name": "Top Plate", "length": 10, "width": 10, "height": 10}));
        run(&mut s, "solid.box", json!({"body_name": "Base", "length": 10, "width": 10, "height": 10, "corner": [30, 0, 0]}));
        let plane = run(&mut s, "construct.plane.offset", json!({"base": {"face": [5, 5, 10]}, "offset": 2, "name": "Top Plate"}))["feature"]
            .as_u64()
            .unwrap();
        run(&mut s, "browser.visibility", json!({"items": ["Top Plate"], "visible": false}));
        assert!(!s.body_visible("Top Plate"), "Hide hides the body: {:?}", s.visibility.hidden_bodies);
        assert!(s.visibility.hidden_origin.is_empty(), "the plane stays shown: {:?}", s.visibility.hidden_origin);
        run(&mut s, "browser.visibility", json!({"items": ["Top Plate"], "visible": true}));
        assert!(s.body_visible("Top Plate") && s.visibility.hidden_bodies.is_empty());
        run(&mut s, "browser.visibility", json!({"items": ["Top Plate"], "visible": true, "isolate": true}));
        assert!(s.body_visible("Top Plate") && !s.body_visible("Base"), "{:?}", s.visibility.hidden_bodies);
        run(&mut s, "browser.unisolate", json!({}));
        run(&mut s, "browser.visibility", json!({"items": [plane], "visible": false}));
        assert!(s.body_visible("Top Plate"), "hiding the plane by id leaves the body shown");
        assert_eq!(s.visibility.hidden_origin, ["Top Plate"]);
    }

    /// Two components may each have a construction of one name, and hiding the name hides both.
    /// Renaming one keeps both hidden, through undo and redo (#4353 follows the name).
    #[test]
    fn renaming_a_hidden_construction_keeps_its_hidden_namesake_hidden() {
        for (kind, params) in [
            ("construct.plane.offset", json!({"base": "XY", "offset": 2, "name": "Mid"})),
            ("construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Mid"})),
        ] {
            let mut s = Session::default();
            run(&mut s, kind, params.clone());
            run(&mut s, "component.create", json!({"name": "Part"}));
            let other = run(&mut s, kind, params)["feature"].as_u64().unwrap();
            run(&mut s, "browser.visibility", json!({"items": ["Mid"], "visible": false}));
            run(&mut s, "timeline.rename", json!({"feature": other, "name": "Deck"}));
            assert_eq!(s.visibility.hidden_origin, ["Mid", "Deck"], "{kind}");
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.visibility.hidden_origin, ["Mid"], "{kind}");
            run(&mut s, "edit.redo", json!({}));
            assert!(!s.construction_visible("Mid") && !s.construction_visible("Deck"), "{kind}");
        }
    }

    /// A deleted construction's hide goes with it: the next one takes its default name and
    /// starts shown. Undo brings the deleted one back hidden.
    #[test]
    fn a_new_construction_does_not_take_a_deleted_constructions_hide() {
        for (kind, params) in
            [("construct.plane.offset", json!({"base": "XY", "offset": 2})), ("construct.axis.two_planes", json!({"a": "XZ", "b": "YZ"}))]
        {
            for delete in ["timeline.delete", "component.delete"] {
                let mut s = Session::default();
                let component = run(&mut s, "component.create", json!({"name": "K"}))["component"].clone();
                let old = run(&mut s, kind, params.clone())["feature"].as_u64().unwrap();
                let name = s.doc.feature(old).unwrap().name.clone();
                run(&mut s, "browser.visibility", json!({"items": [name], "visible": false}));
                match delete {
                    "component.delete" => run(&mut s, delete, json!({"component": component})),
                    _ => run(&mut s, delete, json!({"feature": old})),
                };
                run(&mut s, "component.activate", json!({"component": 0}));
                let new = run(&mut s, kind, params.clone())["feature"].as_u64().unwrap();
                assert_eq!(s.doc.feature(new).unwrap().name, name, "{kind} {delete}: the new one takes the freed name");
                assert!(s.construction_visible(&name), "{kind} {delete}: {:?}", s.visibility.hidden_origin);
                while s.doc.feature(old).is_none() {
                    run(&mut s, "edit.undo", json!({}));
                }
                assert!(!s.construction_visible(&name), "{kind} {delete}: undo gives the deleted one back hidden");
            }
        }
    }

    /// A component's origin item is hidden under its own key (`o:<placement>/origin/X`), which
    /// no delete frees: deleting a construction that was given that name leaves the hide in place.
    #[test]
    fn deleting_a_construction_named_like_an_origin_key_keeps_that_keys_hide() {
        let mut s = Session::default();
        let placed = run(&mut s, "component.create", json!({"name": "P"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component": 0}));
        let key = format!("o:{placed}/origin/X");
        let axis = run(&mut s, "construct.axis.two_planes", json!({"a": "XZ", "b": "YZ"}))["feature"].as_u64().unwrap();
        run(&mut s, "timeline.rename", json!({"feature": axis, "name": key}));
        s.visibility.hidden_origin.push(key.clone());
        run(&mut s, "timeline.delete", json!({"feature": axis}));
        assert!(s.doc.feature(axis).is_none());
        assert_eq!(s.visibility.hidden_origin, [key], "the placement's own X axis stays hidden");
    }

    fn names(s: &Session) -> Vec<String> {
        s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
    }

    /// #24208: Show Hidden Body Under Cursor shows the nearest hidden body along the ray, found
    /// on its exact faces, then the next one behind it; a shown body in front doesn't stop it,
    /// and undo hides the body again.
    #[test]
    fn show_hidden_at_shows_the_nearest_hidden_body_on_the_ray_then_the_next() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Low"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 20], "body_name": "High"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 40], "body_name": "Cover"}));
        run(&mut s, "browser.visibility", json!({"visible": false, "items": ["Low", "High"]}));
        let down = json!({"origin": [5, 5, 100], "direction": [0, 0, -1]});
        let r = run(&mut s, "browser.show_hidden_at", down.clone());
        assert_eq!(r["body"], "High", "the shown Cover is passed over: {r}");
        assert!((r["point"][2].as_f64().unwrap_or_default() - 30.0).abs() < 1e-6, "{r}");
        assert_eq!(s.visibility.hidden_bodies, ["Low"]);
        assert_eq!(run(&mut s, "browser.show_hidden_at", down.clone())["body"], "Low");
        assert!(s.visibility.hidden_bodies.is_empty());
        let e = s.execute("browser.show_hidden_at", &down).unwrap_err().to_string();
        assert!(e.contains("no body is hidden"), "{e}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility.hidden_bodies, ["Low"], "one undo step a press");
        // Off to the side, or behind the ray's start, nothing is shown.
        let e = s.execute("browser.show_hidden_at", &json!({"origin": [50, 50, 100], "direction": [0, 0, -1]})).unwrap_err().to_string();
        assert!(e.contains("no hidden body under this point"), "{e}");
        assert!(s.execute("browser.show_hidden_at", &json!({"origin": [5, 5, 100], "direction": [0, 0, 1]})).is_err());
        // Hostile rays are refused before anything changes.
        for bad in [json!({"origin": [5, 5, 100], "direction": [0, 0, 0]}), json!({"origin": [5, 5], "direction": [0, 0, -1]}), json!({})] {
            assert!(s.execute("browser.show_hidden_at", &bad).is_err(), "{bad}");
        }
        assert_eq!(s.visibility.hidden_bodies, ["Low"]);
    }

    /// #10017: a pasted placement's body is listed by its placed name (`KB (K:2)`), and Rename
    /// sends that name. It renames the body that placement shows, so both placements show the new
    /// name; a name that is neither a body's nor a placed copy's is still refused.
    #[test]
    fn a_placed_copys_body_renames_by_its_placed_name() {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "K"}));
        run(&mut s, "solid.box", json!({"body_name": "KB", "length": 10, "width": 10, "height": 10}));
        run(&mut s, "occurrence.copy", json!({"component": "K", "translate": [30, 0, 0]}));
        // The copy hidden first stays hidden under its new name, and one undo brings both names
        // back.
        run(&mut s, "browser.visibility", json!({"items": ["KB (K:2)"], "visible": false}));
        let r = run(&mut s, "body.rename", json!({"body": "KB (K:2)", "name": "Lid"}));
        assert_eq!((r["body"].as_str(), r["name"].as_str()), (Some("KB"), Some("Lid")), "{r}");
        let world = |s: &Session| s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        let renamed = world(&s);
        assert!(renamed.iter().any(|n| n == "Lid") && renamed.iter().any(|n| n == "Lid (K:2)"), "{renamed:?}");
        assert!(!renamed.iter().any(|n| n.starts_with("KB")), "{renamed:?}");
        assert!(!s.body_visible("Lid (K:2)") && s.body_visible("Lid"), "{:?}", s.visibility.hidden_bodies);
        assert!(s.execute("body.rename", &json!({"body": "Lid (K:9)", "name": "Other"})).is_err());
        run(&mut s, "edit.undo", json!({}));
        let back = world(&s);
        assert!(back.iter().any(|n| n == "KB") && back.iter().any(|n| n == "KB (K:2)"), "{back:?}");
    }

    /// Repair takes a placed copy's name (`KB (K:2)`) for the body it shows, as Rename does.
    #[test]
    fn repair_part_takes_a_placed_copys_name() {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "K"}));
        run(&mut s, "solid.box", json!({"body_name": "KB", "length": 10, "width": 10, "height": 10}));
        run(&mut s, "surface.unstitch", json!({"body": "KB", "faces": [[5, 5, 10]]}));
        run(&mut s, "occurrence.copy", json!({"component": "K", "translate": [30, 0, 0]}));
        assert!(s.model.state().body("KB").is_some_and(|b| b.body.is_surface()));
        let features = s.doc.features.len();
        run(&mut s, "body.repair", json!({"body": "KB (K:2)", "patch_holes": true}));
        assert_eq!(s.doc.features.len(), features + 1);
        assert!(s.model.state().body("KB").is_some_and(|b| !b.body.is_surface()), "the body both placements show is closed");
        let err = s.execute("body.repair", &json!({"body": "KB (K:9)"})).unwrap_err().to_string();
        assert!(err.contains("no body `KB (K:9)`"), "{err}");
    }

    #[cfg(feature = "solidcore")]
    /// #39294: a box whose lid floats 0.5 mm over it, more than the gap. Patch Holes closes the box,
    /// leaves the loose lid out and names it, instead of a second lid under it (2400 mm²). By hand:
    /// 20 x 20 x 10 mm³ and 2 (400 + 200 + 200) mm². One undo brings the lid back, and a redo, or a
    /// design opened again, gives the repaired box with what was said of it.
    #[test]
    fn repair_part_leaves_a_loose_lid_out_and_names_it() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "P"}));
        run(&mut s, "surface.unstitch", json!({"body": "P", "faces": [[10, 10, 10]]}));
        run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [0, 0, 0.5]}));
        run(&mut s, "surface.stitch", json!({"bodies": ["P", "Body1"], "tolerance": 0.001, "allow_open": true}));
        let measured = |s: &mut Session| {
            let m = run(s, "inspect.measure", json!({"bodies": ["P"]}))["bodies"][0].clone();
            (m["volume_mm3"].as_f64().unwrap_or(0.0), m["area_mm2"].as_f64().unwrap())
        };
        let part = |s: &Session| s.model.state().body("P").unwrap().body.clone();
        let faces = |b: &solidcraft_kernel::Body| b.face_count();
        let before = serde_json::to_string(&*s.doc).unwrap();
        assert_eq!(faces(&part(&s)), 6);

        let reply = run(&mut s, "body.repair", json!({"body": "P", "patch_holes": true}));
        let done = &reply["repair"];
        let [loose] = done["loose_faces"].as_array().unwrap().as_slice() else { panic!("{reply}") };
        let lid = loose["faces"][0].as_u64().unwrap();
        assert!(loose["faces"].as_array().unwrap().len() == 1 && lid < 6, "{loose}");
        let near = |v: &Value, want: f64| (v.as_f64().unwrap() - want).abs() < 1e-6;
        assert!(near(&loose["at"][0], 10.0) && near(&loose["at"][1], 10.0) && near(&loose["at"][2], 10.5), "{loose}");
        assert!(near(&loose["nearest_gap"], 0.5), "{loose}");
        let said = "1 loose face was left out. It is 0.5 mm away from the part, more than the gap of 0.2 mm.";
        assert_eq!(reply["warning"], said);
        assert_eq!((&done["closed"], &done["modelling"], &done["faces"]), (&json!(true), &json!(true), &json!([6, 6])));
        assert_eq!(done["holes"].as_array().unwrap().len(), 1, "the box's own: {done}");
        let is_the_box = |s: &mut Session| {
            let (volume, area) = measured(s);
            assert!((volume - 4000.0).abs() < 1e-6 && (area - 1600.0).abs() < 1e-6, "{volume} mm³, {area} mm²");
            let b = part(s);
            assert_eq!((faces(&b), b.shell_count(), b.is_surface()), (6, 1, false));
        };
        is_the_box(&mut s);

        run(&mut s, "edit.undo", json!({}));
        assert_eq!(serde_json::to_string(&*s.doc).unwrap(), before);
        let back = part(&s);
        assert!(faces(&back) == 6 && back.is_surface() && (back.exact_bounds().unwrap().max.z - 10.5).abs() < 1e-6, "the lid is there again");
        run(&mut s, "edit.redo", json!({}));
        is_the_box(&mut s);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Lid.scraft").to_string_lossy().to_string();
        run(&mut s, "file.save_as", json!({"path": path}));
        let mut again = Session::default();
        run(&mut again, "doc.open", json!({"path": path}));
        is_the_box(&mut again);
        let feature = reply["feature"].as_u64().unwrap();
        assert_eq!(again.model.result(feature).unwrap().warning.as_deref(), Some(said));

        // The same part from a STEP file is repaired the same.
        run(&mut s, "edit.undo", json!({}));
        let step = dir.path().join("lid.step").to_string_lossy().to_string();
        run(&mut s, "file.export", json!({"path": step}));
        let mut imported = Session::default();
        run(&mut imported, "file.insert_step", json!({"path": step}));
        let name = imported.model.state().bodies[0].name.clone();
        let reply = run(&mut imported, "body.repair", json!({"body": name, "patch_holes": true}));
        let [loose] = reply["repair"]["loose_faces"].as_array().unwrap().as_slice() else { panic!("{reply}") };
        assert!(near(&loose["nearest_gap"], 0.5) && near(&loose["at"][2], 10.5), "{loose}");
        assert_eq!(reply["warning"], said);
        let m = run(&mut imported, "inspect.measure", json!({"bodies": [name]}))["bodies"][0].clone();
        assert!((m["volume_mm3"].as_f64().unwrap() - 4000.0).abs() < 1e-6 && (m["area_mm2"].as_f64().unwrap() - 1600.0).abs() < 1e-6, "{m}");
    }

    #[cfg(feature = "solidcore")]
    /// #17689: a STEP part SMLib takes but whose check fails. The import says so, naming it; a
    /// join on it is refused saying the part already failed the check; and Repair runs the same
    /// check, saying what fails rather than that there is nothing to repair. The block's edge
    /// curve lies 2 µm off its face (tests/step-regressions/README.md).
    #[test]
    fn a_step_part_the_check_fails_is_named_at_import_at_the_join_and_by_repair() {
        let dir = std::env::temp_dir().join(format!("solidcraft-17689-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block.step");
        std::fs::write(&path, solidcraft_kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE).unwrap();
        let mut s = Session::default();
        let r = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        assert_eq!(r["created_bodies"], json!(["Bloco"]), "{r}");
        // The check runs on after the import returns (#17697): what it finds joins the import's
        // result once it ends, and a window is told of it once.
        let id = r["feature"].as_u64().unwrap_or_else(|| panic!("{r}"));
        let report = s.model.result(id).and_then(|f| f.import_report.clone()).expect("the import's check is pending or done");
        report.settled().expect("the check ends");
        // A copy of the model evaluated beside it (a scratch evaluation) takes no notice from it.
        let mut copy = s.model.clone();
        copy.settle_import_checks();
        assert_eq!(copy.take_import_notices(), [id]);
        s.model.settle_import_checks();
        let result = s.model.result(id).unwrap();
        let warning = result.warning.clone().unwrap_or_default();
        assert!(warning.contains("solid 'Bloco': needs repair before it can be modelled: SMLib's check fails it: "), "{warning}");
        let issues = &result.import_report.as_ref().unwrap().issues;
        assert!(issues.iter().any(|i| i.kind == solidcraft_kernel::IssueKind::NeedsRepair && i.part == "Bloco"), "{issues:?}");
        assert_eq!(s.model.take_import_notices(), [id], "a window is told once");
        s.model.settle_import_checks();
        assert_eq!(s.model.take_import_notices(), Vec::<u64>::new());
        // A box joined to it at its far corner: the default each_feature check refuses the result,
        // and the message says the check fails the part as it was before the join.
        let err = s
            .execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [18, 28, 8], "operation": "join", "targets": ["Bloco"]}))
            .unwrap_err()
            .to_string();
        assert!(err.contains("body `Bloco` (SMLib's check fails it as it was before this feature): "), "{err}");
        assert!(err.contains("SMLib's check refuses the result"), "{err}");
        // Repair: refused with the check's failures, nothing added.
        let n = s.doc.features.len();
        let err = s.execute("body.repair", &json!({"body": "Bloco"})).unwrap_err().to_string();
        assert!(err.contains("SMLib's check fails the part") && !err.contains("nothing to repair"), "{err}");
        assert_eq!(s.doc.features.len(), n);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "solidcore")]
    /// A script's or an agent's insert of a STEP part SMLib's check fails says so in its own
    /// reply, with the failed tests: before, the reply had only the reader's notes, and the fault
    /// showed first where the saved design was linked into an assembly. A copy of the session (a
    /// window's file loader works on one) answers at the speed of the read unless told otherwise.
    #[test]
    fn a_step_insert_names_a_part_the_check_fails_in_its_reply() {
        let dir = std::env::temp_dir().join(format!("solidcraft-insert-needs-repair-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block.step");
        std::fs::write(&path, solidcraft_kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE).unwrap();
        let needs_repair = "solid 'Bloco': needs repair before it can be modelled: SMLib's check fails it: ";
        let said = |r: &Value| r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.starts_with(needs_repair))));
        let mut s = Session::default();
        assert!(s.answers_import_checks());
        let r = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        assert!(said(&r), "{r}");
        let id = r["feature"].as_u64().unwrap_or_else(|| panic!("{r}"));
        // The import's result has it too, with no check left running.
        let result = s.model.result(id).unwrap();
        assert!(result.warning.as_deref().is_some_and(|w| w.contains(needs_repair)), "{:?}", result.warning);
        assert!(!s.model.checking_imports());
        // Said once.
        let count = r["warnings"].as_array().unwrap().iter().filter(|w| w.as_str().is_some_and(|w| w.starts_with(needs_repair))).count();
        assert_eq!(count, 1, "{r}");
        // A copy answers without waiting, and a window's own commands never wait.
        let mut copy = Session::default().scratch();
        assert!(!copy.answers_import_checks());
        copy.set_answers_import_checks(true);
        assert!(copy.answers_import_checks());
        copy.set_background_checks(true);
        assert!(!copy.answers_import_checks());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "solidcore")]
    /// #37379: opening a STEP file whose part the check refuses says so in the reply, with what to
    /// change in the file, as an insert's does: on a first read and on a reused import. The block's
    /// edge is 2e-3 mm off its face, over the 1000 / 4 x 1e-6 = 2.5e-4 mm a part accurate to 1e-6 mm
    /// may have. A session told not to wait, as a copy is, answers at the speed of the read.
    #[test]
    fn opening_a_step_file_names_a_part_the_check_refuses_in_its_reply() {
        let dir = std::env::temp_dir().join(format!("solidcraft-open-needs-repair-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block.step");
        // A name of its own, so no other test's read of the block is reused.
        std::fs::write(&path, solidcraft_kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE.replace("'Bloco'", "'BlocoNamed'")).unwrap();
        let said = |r: &Value| -> Vec<String> {
            let warnings = r["warnings"].as_array().unwrap_or_else(|| panic!("{r}"));
            warnings.iter().filter_map(Value::as_str).filter(|w| w.contains("needs repair")).map(str::to_string).collect()
        };
        for params in [json!({"path": path, "reuse_import": false}), json!({"path": path}), json!({"path": path})] {
            let mut s = Session::default();
            let r = run(&mut s, "doc.open", params);
            let said = said(&r);
            assert_eq!(said.len(), 1, "said once: {r}");
            assert!(said[0].starts_with("solid 'BlocoNamed': needs repair before it can be modelled: SMLib's check fails it: "), "{r}");
            assert!(said[0].ends_with("rebuild the faces there so that they meet, then export it again"), "{r}");
            assert_eq!(r["bodies"], json!(["BlocoNamed"]), "it is opened all the same");
            assert!(!s.model.checking_imports());
        }
        // Another name again: a read whose check is held open here.
        std::fs::write(&path, solidcraft_kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE.replace("'Bloco'", "'BlocoCopied'")).unwrap();
        let open = solidcraft_kernel::ImportChecks::hold_open_for_tests();
        let mut copy = Session::default().scratch();
        let r = run(&mut copy, "doc.open", json!({"path": path, "reuse_import": false}));
        assert!(said(&r).is_empty() && copy.model.checking_imports(), "{r}");
        drop(open);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "solidcore")]
    /// Cancelling while `file.insert_step` waits for SMLib's check returns the import with a
    /// warning that waiting was stopped and the check is still running, without cancelling a
    /// check shared with another session.
    #[test]
    fn a_step_insert_returns_when_stopped_during_a_held_check() {
        let dir = std::env::temp_dir().join(format!("solidcraft-insert-stop-wait-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block_held.step");
        // Unique solid name so this test does not reuse a settled entry from another test's cache.
        let step = solidcraft_kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE.replace("'Bloco'", "'BlocoHeld'");
        std::fs::write(&path, step).unwrap();
        let needs_repair = "solid 'BlocoHeld': needs repair before it can be modelled: SMLib's check fails it: ";
        let stopped_note = "stopped waiting for SMLib's check of the imported parts; the check is still running";

        let open = solidcraft_kernel::ImportChecks::hold_open_for_tests();
        // Another session starts the shared read and does not wait, leaving its check held open.
        let mut other = Session::default();
        other.set_answers_import_checks(false);
        let other_reply = run(&mut other, "file.insert_step", json!({"path": path.to_string_lossy()}));
        let other_id = other_reply["feature"].as_u64().unwrap_or_else(|| panic!("{other_reply}"));
        let shared_checks = other.model.result(other_id).and_then(|r| r.import_report.as_ref()).expect("shared report").checks.clone();
        assert!(shared_checks.is_running());

        // Stopping via the session's stop token while waiting on the held check interrupts the
        // wait and returns the import with the warning, leaving the shared check running.
        let mut s = Session::default();
        assert!(s.answers_import_checks());
        let session_stop = s.stop_token();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            session_stop.stop();
        });
        let r = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        stopper.join().unwrap();
        let id = r["feature"].as_u64().unwrap_or_else(|| panic!("{r}"));
        let warnings = r["warnings"].as_array().unwrap_or_else(|| panic!("{r}"));
        assert!(warnings.iter().any(|w| w.as_str() == Some(stopped_note)), "{r}");
        assert!(!warnings.iter().any(|w| w.as_str().is_some_and(|w| w.starts_with(needs_repair))), "{r}");
        let s_checks = s.model.result(id).and_then(|r| r.import_report.as_ref()).expect("session report").checks.clone();
        assert_eq!(s_checks, shared_checks, "both sessions share one check run");
        assert!(shared_checks.is_running(), "stopping the wait leaves the shared check running");
        assert!(!shared_checks.cancelling(), "stopping the wait does not cancel the shared check");

        // Cancelling via `progress::watch` once the import feature has evaluated also interrupts
        // the wait immediately (`Session::execute` rolls back a progress-cancelled command)
        // without cancelling the shared check.
        let mut s_watched = Session::default();
        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        let watcher = progress.clone();
        let canceller = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while std::time::Instant::now() < deadline {
                let (done, total) = watcher.features();
                if total > 0 && done == total {
                    watcher.cancel();
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            false
        });
        let err = solidcraft_doc::progress::watch(progress, || s_watched.execute("file.insert_step", &json!({"path": path.to_string_lossy()})))
            .unwrap_err();
        assert!(canceller.join().unwrap(), "the import's evaluation ended before cancel");
        assert!(matches!(err, crate::EngineError::Cancelled(_)), "{err}");
        assert!(shared_checks.is_running() && !shared_checks.cancelling());

        // Releasing the hold lets the shared check finish normally with its findings intact.
        drop(open);
        assert!(shared_checks.wait().is_some(), "the shared check finishes uncancelled");
        other.settle_import_checks();
        s.settle_import_checks();
        assert!(other.model.result(other_id).unwrap().warning.as_deref().is_some_and(|w| w.contains(needs_repair)));
        assert!(s.model.result(id).unwrap().warning.as_deref().is_some_and(|w| w.contains(needs_repair)));
        assert!(!s.model.checking_imports());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "solidcore")]
    /// #38276: `doc.open` answers with the parts of a STEP file as their check healed them, so a
    /// join right after the first open of a file builds as it does once the checked import is kept.
    /// So does a design holding the file, saved without its model.
    ///
    /// The part is the prism 10 high over the region between y = 0 and the wavy curve from (40, 20)
    /// to (0, 20), two cubic Béziers. With h the height over y = 20, a Bézier's area is the sum
    /// over i = 0..3, j = 0..2 of 3 h_i (x_j - x_(j+1)) C(3,i) C(2,j) / (6 C(5,i+j)):
    /// h (0, 6, 0, 1/4), x (40, 33, 26.5, 20.25) gives 4979/160, and h (1/4, 1/2, 7, 0),
    /// x (20.25, 14, 8, 0) gives 6333/160, 70.7 together. Volume 10 (40 * 20 + 70.7) = 8707 mm3.
    /// The box adds the half of it outside the part, 5 * 5 * 5 = 125 mm3. The file's wall lies
    /// within 1.24e-3 mm of the curve over less than 440 mm2, which moves either by under 0.55 mm3.
    #[test]
    fn a_join_right_after_the_first_open_of_a_step_file_works_on_the_part_its_check_healed() {
        let dir = std::env::temp_dir().join(format!("solidcraft-38276-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = include_str!("../../../../tests/step-regressions/wavy_wall_breaks_close_together.step");
        let step = dir.join("part.step");
        std::fs::write(&step, text).unwrap();
        let mut doc = solidcraft_doc::Document::new("Holder");
        doc.add_feature(solidcraft_io::step_import_feature(text.as_bytes(), "part.step").unwrap().kind, None).unwrap();
        let design = dir.join("holder.sc");
        std::fs::write(&design, solidcraft_io::write_design_container(&doc).unwrap()).unwrap();
        let volume = |s: &Session| {
            let state = s.model.state();
            assert_eq!(state.bodies.len(), 1);
            solidcraft_kernel::measure_mass(&state.bodies[0].body).unwrap().volume
        };
        for path in [&step, &design] {
            // Neither this process's last read nor a kept import: the check is this open's own.
            solidcraft_kernel::forget_recent_step_imports();
            let mut s = Session::default();
            run(&mut s, "doc.open", json!({"path": path.to_string_lossy(), "reuse_import": false}));
            assert!(!s.model.has_pending_import_checks(), "{}: the check ended and what it healed is in", path.display());
            assert!((volume(&s) - 8707.0).abs() < 0.55, "{}: {}", path.display(), volume(&s));
            let part = s.model.state().bodies[0].name.clone();
            let corner = json!({"length": 10, "width": 5, "height": 5, "corner": [-5, 5, 2], "operation": "join", "targets": [part]});
            run(&mut s, "solid.box", corner);
            assert!((volume(&s) - 8832.0).abs() < 0.55, "{}: {}", path.display(), volume(&s));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "solidcore")]
    /// `doc.open` waits for the check of the parts only where the session answers with it (a
    /// window's own open shows at the speed of the read), and a stop ends the wait: the design
    /// opens, says the check still runs, and leaves it running.
    #[test]
    fn a_step_file_opens_at_once_when_the_session_does_not_wait_or_is_stopped() {
        let dir = std::env::temp_dir().join(format!("solidcraft-open-stop-wait-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A name of its own, so no other test's ended check is taken.
        let text = solidcraft_kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE.replace("'Bloco'", "'BlocoOpened'");
        let step = dir.join("block.step");
        std::fs::write(&step, &text).unwrap();
        let mut doc = solidcraft_doc::Document::new("Holder");
        doc.add_feature(solidcraft_io::step_import_feature(text.as_bytes(), "block.step").unwrap().kind, None).unwrap();
        let design = dir.join("holder.sc");
        std::fs::write(&design, solidcraft_io::write_design_container(&doc).unwrap()).unwrap();
        let note = "stopped waiting for SMLib's check of the imported parts; the check is still running";
        let noted = |r: &Value| r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str() == Some(note)));
        let open = solidcraft_kernel::ImportChecks::hold_open_for_tests();
        for path in [&step, &design] {
            solidcraft_kernel::forget_recent_step_imports();
            let params = json!({"path": path.to_string_lossy(), "reuse_import": false});
            let mut shown = Session::default();
            shown.set_answers_import_checks(false);
            let r = run(&mut shown, "doc.open", params.clone());
            assert!(shown.model.checking_imports() && !noted(&r), "{r}");
            let mut s = Session::default();
            let stop = s.stop_token();
            let stopper = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(30));
                stop.stop();
            });
            let r = run(&mut s, "doc.open", params);
            stopper.join().unwrap();
            assert!(noted(&r), "{r}");
            assert!(s.model.checking_imports(), "the check is left running");
        }
        drop(open);
        // With the check free to end, the reply names the part it finds needs repair.
        solidcraft_kernel::forget_recent_step_imports();
        let mut s = Session::default();
        let r = run(&mut s, "doc.open", json!({"path": step.to_string_lossy(), "reuse_import": false}));
        let named = "solid 'BlocoOpened': needs repair before it can be modelled: SMLib's check fails it: ";
        assert!(r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.starts_with(named)))), "{r}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Timing out while `file.insert_step` waits for SMLib's check returns the import with a
    /// timeout warning while leaving the shared check running; an explicit stop still reports the
    /// stopped warning instead (#35921).
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_step_insert_returns_on_timeout_during_a_held_check() {
        let dir = std::env::temp_dir().join(format!("solidcraft-insert-timeout-wait-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block_timeout.step");
        // Unique solid name so this test does not reuse a settled entry from another test's cache.
        let step = solidcraft_kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE.replace("'Bloco'", "'BlocoTimeout'");
        std::fs::write(&path, step).unwrap();
        let needs_repair = "solid 'BlocoTimeout': needs repair before it can be modelled: SMLib's check fails it: ";
        let stopped_note = "stopped waiting for SMLib's check of the imported parts; the check is still running";
        let timeout_30s = crate::cmd::file::import_check_timeout_warning(std::time::Duration::from_secs(30));
        assert_eq!(
            timeout_30s,
            "SMLib's check of the imported parts did not finish within 30 s; returning the import while the check continues in the background"
        );
        let timeout = std::time::Duration::from_millis(30);
        let timeout_note = crate::cmd::file::import_check_timeout_warning(timeout);

        let open = solidcraft_kernel::ImportChecks::hold_open_for_tests();
        let mut other = Session::default();
        other.set_answers_import_checks(false);
        let other_reply = run(&mut other, "file.insert_step", json!({"path": path.to_string_lossy()}));
        let other_id = other_reply["feature"].as_u64().unwrap_or_else(|| panic!("{other_reply}"));
        let shared_checks = other.model.result(other_id).and_then(|r| r.import_report.as_ref()).expect("shared report").checks.clone();
        assert!(shared_checks.is_running());

        let mut s = Session::default();
        assert!(s.answers_import_checks());
        let r = crate::cmd::file::with_import_check_wait_timeout_for_tests(timeout, || {
            run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}))
        });
        let id = r["feature"].as_u64().unwrap_or_else(|| panic!("{r}"));
        let warnings = r["warnings"].as_array().unwrap_or_else(|| panic!("{r}"));
        assert!(warnings.iter().any(|w| w.as_str() == Some(timeout_note.as_str())), "{r}");
        assert!(!warnings.iter().any(|w| w.as_str() == Some(stopped_note)), "{r}");
        assert!(!warnings.iter().any(|w| w.as_str().is_some_and(|w| w.starts_with(needs_repair))), "{r}");
        let s_checks = s.model.result(id).and_then(|r| r.import_report.as_ref()).expect("session report").checks.clone();
        assert_eq!(s_checks, shared_checks, "both sessions share one check run");
        assert!(shared_checks.is_running(), "timing out leaves the shared check running");
        assert!(!shared_checks.cancelling(), "timing out does not cancel the shared check");

        // An explicit stop before a longer timeout still emits the stopped warning, not timeout.
        let mut s_stopped = Session::default();
        let session_stop = s_stopped.stop_token();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            session_stop.stop();
        });
        let r_stopped = crate::cmd::file::with_import_check_wait_timeout_for_tests(std::time::Duration::from_secs(5), || {
            run(&mut s_stopped, "file.insert_step", json!({"path": path.to_string_lossy()}))
        });
        stopper.join().unwrap();
        let warnings_stopped = r_stopped["warnings"].as_array().unwrap_or_else(|| panic!("{r_stopped}"));
        assert!(warnings_stopped.iter().any(|w| w.as_str() == Some(stopped_note)), "{r_stopped}");
        assert!(!warnings_stopped.iter().any(|w| w.as_str().is_some_and(|w| w.contains("did not finish within"))), "{r_stopped}");

        drop(open);
        assert!(shared_checks.wait().is_some(), "the shared check finishes uncancelled");
        other.settle_import_checks();
        s.settle_import_checks();
        assert!(other.model.result(other_id).unwrap().warning.as_deref().is_some_and(|w| w.contains(needs_repair)));
        assert!(s.model.result(id).unwrap().warning.as_deref().is_some_and(|w| w.contains(needs_repair)));
        assert!(!s.model.checking_imports());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A standalone session (the default outside window callers with a deadline) has no timeout
    /// on waiting for SMLib's import check, so scripts / CLI behave deterministically on slow runs (#35921).
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_standalone_session_waits_for_a_held_check_without_timing_out() {
        let dir = std::env::temp_dir().join(format!("solidcraft-insert-unlimited-wait-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block_unlimited.step");
        let step = solidcraft_kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE.replace("'Bloco'", "'BlocoUnlimited'");
        std::fs::write(&path, step).unwrap();

        let open = solidcraft_kernel::ImportChecks::hold_open_for_tests();
        let mut other = Session::default();
        other.set_answers_import_checks(false);
        let other_reply = run(&mut other, "file.insert_step", json!({"path": path.to_string_lossy()}));
        let other_id = other_reply["feature"].as_u64().unwrap_or_else(|| panic!("{other_reply}"));
        let shared_checks = other.model.result(other_id).and_then(|r| r.import_report.as_ref()).expect("shared report").checks.clone();
        assert!(shared_checks.is_running());

        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let path_for_thread = path.to_string_lossy().into_owned();
        let worker = std::thread::spawn(move || {
            let mut s = Session::default();
            assert!(s.import_check_wait_limit().is_none(), "default session has no deadline");
            let reply = run(&mut s, "file.insert_step", json!({"path": path_for_thread}));
            done_tx.send(reply).unwrap();
        });

        assert!(done_rx.recv_timeout(std::time::Duration::from_millis(80)).is_err(), "standalone session must keep waiting while the check is held");
        drop(open);
        let reply = done_rx.recv_timeout(std::time::Duration::from_secs(30)).expect("wait finishes once released");
        worker.join().unwrap();
        let warnings = reply["warnings"].as_array().unwrap_or_else(|| panic!("{reply}"));
        assert!(!warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("did not finish within"))), "{reply}");
        assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("needs repair"))), "{reply}");
        other.settle_import_checks();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn body_repair_covers_bad_gap_and_unlocks_boolean_join() {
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
        let dir = std::env::temp_dir().join(format!("solidcraft-badgap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block_lifted.step");
        std::fs::write(&path, step).unwrap();

        let mut s = Session::default();
        let r = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        assert_eq!(r["created_bodies"], json!(["Bloco"]), "{r}");
        let id = r["feature"].as_u64().unwrap();
        s.model.result(id).and_then(|f| f.import_report.clone()).expect("import check").settled().expect("check ends");
        s.model.settle_import_checks();
        let warning = s.model.result(id).unwrap().warning.clone().unwrap_or_default();
        assert!(warning.contains("needs repair"), "{warning}");

        let rep = run(&mut s, "body.repair", json!({"body": "Bloco"}));
        let done = &rep["repair"];
        assert!(done["gap_repaired"].as_str().is_some_and(|m| m.contains("fails 0 tests")), "{rep}");
        assert_eq!((done["closed"].clone(), done["modelling"].clone()), (json!(true), json!(true)));

        let joined =
            s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [18, 28, 8], "operation": "join", "targets": ["Bloco"]}));
        assert!(joined.is_ok(), "boolean join should succeed after gap repair: {joined:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A STEP file of 10 mm cubes, each a solid of this name whose shell has no top face, side by
    /// side along X.
    fn cubes_without_tops(names: &[&str]) -> String {
        let mut lines: Vec<String> = Vec::new();
        let mut add = |entity: String| {
            lines.push(format!("#{}={entity};\n", lines.len() + 1));
            format!("#{}", lines.len())
        };
        let solids: Vec<String> = names
            .iter()
            .enumerate()
            .map(|(n, name)| {
                let x = 20.0 * n as f64;
                let corners: Vec<[f64; 3]> =
                    [0.0, 10.0].iter().flat_map(|z| [[x, 0.0, *z], [x + 10.0, 0.0, *z], [x + 10.0, 10.0, *z], [x, 10.0, *z]]).collect();
                let point = |p: [f64; 3]| format!("CARTESIAN_POINT('',({:.1},{:.1},{:.1}))", p[0], p[1], p[2]);
                let direction = |d: [f64; 3]| format!("DIRECTION('',({:.1},{:.1},{:.1}))", d[0], d[1], d[2]);
                let points: Vec<String> = corners.iter().map(|p| add(point(*p))).collect();
                let vertices: Vec<String> = points.iter().map(|p| add(format!("VERTEX_POINT('',{p})"))).collect();
                let mut edges: std::collections::BTreeMap<(usize, usize), String> = Default::default();
                // Corners counter-clockwise about the outward normal, and that normal: the top is left out.
                let faces: [([usize; 4], [f64; 3]); 5] = [
                    ([0, 3, 2, 1], [0.0, 0.0, -1.0]),
                    ([0, 1, 5, 4], [0.0, -1.0, 0.0]),
                    ([1, 2, 6, 5], [1.0, 0.0, 0.0]),
                    ([2, 3, 7, 6], [0.0, 1.0, 0.0]),
                    ([3, 0, 4, 7], [-1.0, 0.0, 0.0]),
                ];
                let mut shell = Vec::new();
                for (at, normal) in faces {
                    let mut uses = Vec::new();
                    for k in 0..4 {
                        let (from, to) = (at[k], at[(k + 1) % 4]);
                        let (a, b) = (from.min(to), from.max(to));
                        let edge = edges.entry((a, b)).or_insert_with(|| {
                            let along = add(direction(std::array::from_fn(|i| (corners[b][i] - corners[a][i]) / 10.0)));
                            let vector = add(format!("VECTOR('',{along},1.)"));
                            let line = add(format!("LINE('',{},{vector})", points[a]));
                            add(format!("EDGE_CURVE('',{},{},{line},.T.)", vertices[a], vertices[b]))
                        });
                        uses.push(add(format!("ORIENTED_EDGE('',*,*,{edge},{})", if from < to { ".T." } else { ".F." })));
                    }
                    let edge_loop = add(format!("EDGE_LOOP('',({}))", uses.join(",")));
                    let bound = add(format!("FACE_OUTER_BOUND('',{edge_loop},.T.)"));
                    let axis = add(direction(normal));
                    let frame = add(format!("AXIS2_PLACEMENT_3D('',{},{axis},$)", points[at[0]]));
                    let plane = add(format!("PLANE('',{frame})"));
                    shell.push(add(format!("ADVANCED_FACE('',({bound}),{plane},.T.)")));
                }
                let shell = add(format!("CLOSED_SHELL('',({}))", shell.join(",")));
                add(format!("MANIFOLD_SOLID_BREP('{name}',{shell})"))
            })
            .collect();
        let mm = add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))".into());
        let radian = add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))".into());
        let accuracy = add(format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),{mm},'','')"));
        let context = add(format!(
            "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT(({accuracy}))GLOBAL_UNIT_ASSIGNED_CONTEXT(({mm},{radian}))REPRESENTATION_CONTEXT('',''))"
        ));
        add(format!("ADVANCED_BREP_SHAPE_REPRESENTATION('Cubes',({}),{context})", solids.join(",")));
        format!(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','hand','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n{}ENDSEC;\nEND-ISO-10303-21;\n",
            lines.concat()
        )
    }

    #[cfg(feature = "solidcore")]
    /// #36200: the Import step says which parts came in as surfaces until Repair Part closes them,
    /// each on its own: from the design as it is, so undoing, suppressing or rolling back the
    /// repair brings the warning back, and a design opened again says the same.
    #[test]
    fn an_imports_warning_leaves_out_the_parts_repaired_since() {
        let dir = std::env::temp_dir().join(format!("solidcraft-36200-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cubes.step");
        std::fs::write(&path, cubes_without_tops(&["Left", "Right"])).unwrap();
        let mut s = Session::default();
        let r = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        assert_eq!(r["created_bodies"], json!(["Left", "Right"]), "{r}");
        let id = r["feature"].as_u64().unwrap();
        // The parts the Import step's warning, its report and the Browser's marks name.
        let named = |s: &mut Session| {
            let seen = run(s, "document.inspect", json!({"timeline": "summary", "bodies": "names"}));
            let row = seen["timeline"].as_array().unwrap().iter().find(|row| row["id"] == id).unwrap().clone();
            let warning = row["warning"].as_str().unwrap_or_default().to_string();
            let report = s.model.result(id).and_then(|r| r.import_report.clone());
            let issues = report.map(|r| r.issues.iter().map(|i| i.detail.clone()).collect::<Vec<_>>()).unwrap_or_default();
            assert_eq!(warning, issues.join("; "), "the warning and the report say the same");
            ["Left", "Right"].into_iter().filter(|part| warning.contains(&format!("'{part}': imported as surfaces"))).collect::<Vec<_>>()
        };
        let reopen = |s: &Session| {
            let saved = s.model.saved(&s.doc).unwrap();
            let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
            let (doc, cache) = solidcraft_io::read_design_with_model(&bytes).unwrap();
            let model = solidcraft_doc::Model::adopt(&doc, &cache.expect("saved model cache")).unwrap();
            Session::with_model(std::sync::Arc::new(doc), s.visibility.clone(), model)
        };
        assert_eq!(named(&mut s), ["Left", "Right"]);

        // One of the two closed: the other still needs it.
        let repaired = run(&mut s, "body.repair", json!({"body": "Left", "patch_holes": true}));
        assert_eq!((&repaired["repair"]["closed"], &repaired["warning"]), (&json!(true), &Value::Null), "{repaired}");
        assert!((repaired["repair"]["volume"].as_f64().unwrap() - 1000.0).abs() < 1e-6, "{repaired}");
        assert_eq!(named(&mut s), ["Right"]);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(named(&mut s), ["Left", "Right"], "undone");
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(named(&mut s), ["Right"], "done again");

        // Opened again with its saved model and without: the same, and suppressing the repair
        // there brings back what the file said.
        let mut opened = reopen(&s);
        assert_eq!(named(&mut opened), ["Right"], "opened with its saved model");
        assert_eq!(opened.model.last_recomputed, 0, "nothing was evaluated again");
        run(&mut opened, "timeline.suppress", json!({"feature": repaired["feature"], "suppressed": true}));
        assert_eq!(named(&mut opened), ["Left", "Right"], "the repair suppressed");
        let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(named(&mut cold), ["Right"], "opened without a saved model");

        // Both closed: no warning is left, until the marker is put before the repairs.
        run(&mut s, "body.repair", json!({"body": "Right", "patch_holes": true}));
        assert_eq!(named(&mut s), Vec::<&str>::new());
        assert!(s.model.result(id).is_some_and(|r| r.warning.is_none() && r.import_report.is_none()));
        assert_eq!(named(&mut reopen(&s)), Vec::<&str>::new(), "opened again");
        run(&mut s, "timeline.roll_to", json!({"position": 1}));
        assert_eq!(named(&mut s), ["Left", "Right"], "rolled back before the repairs");
        run(&mut s, "timeline.roll_to", json!({"position": 3}));
        assert_eq!(named(&mut s), Vec::<&str>::new(), "rolled forward");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "solidcore")]
    /// #36200: SMLib's check of the parts can end after one was repaired. What it finds of that part
    /// as it was read is not said any more; what it finds of the others is.
    #[test]
    fn an_import_check_that_ends_after_a_repair_names_only_the_other_parts() {
        let dir = std::env::temp_dir().join(format!("solidcraft-36200-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cubes.step");
        std::fs::write(&path, cubes_without_tops(&["Left", "Right"])).unwrap();
        let mut s = Session::default();
        let id = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}))["feature"].as_u64().unwrap();
        let read = s.model.result(id).and_then(|r| r.import_report.clone()).unwrap().issues.clone();
        assert_eq!(read.len(), 2, "{read:?}");
        let end = s.model.running_import_check_for_tests(id);
        run(&mut s, "body.repair", json!({"body": "Left", "patch_holes": true}));
        assert!(s.model.checking_imports(), "the check still runs");
        end(read
            .iter()
            .map(|i| solidcraft_kernel::ImportIssue {
                kind: solidcraft_kernel::IssueKind::NeedsRepair,
                detail: i.detail.replace("imported as surfaces", "needs repair"),
                ..i.clone()
            })
            .collect());
        s.settle_import_checks();
        assert!(!s.model.checking_imports());
        let warning = s.model.result(id).and_then(|r| r.warning.clone()).unwrap_or_default();
        assert!(warning.contains("'Right': imported as surfaces") && warning.contains("'Right': needs repair"), "{warning}");
        assert!(!warning.contains("'Left'"), "{warning}");
        run(&mut s, "edit.undo", json!({}));
        let warning = s.model.result(id).and_then(|r| r.warning.clone()).unwrap_or_default();
        assert!(warning.contains("'Left': imported as surfaces") && warning.contains("'Left': needs repair"), "{warning}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn body_repair_partial_keeps_warning_and_needs_repair_until_resolved() {
        let step = include_str!("../../../../tests/step-regressions/block_edge_off_its_face.step")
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
        let dir = std::env::temp_dir().join(format!("solidcraft-partial-repair-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block_two_gaps.step");
        std::fs::write(&path, step).unwrap();

        let mut s = Session::default();
        let r = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        let import_id = r["feature"].as_u64().unwrap();
        s.model.result(import_id).and_then(|f| f.import_report.clone()).expect("import check").settled().expect("check ends");
        s.model.settle_import_checks();

        let before_inspect = run(&mut s, "document.inspect", json!({"timeline": false, "bodies": "names"}));
        let before_defects = before_inspect["defects"].as_array().cloned().unwrap_or_default();
        assert!(before_defects.iter().any(|d| d["body"] == "Bloco" && d["kind"] == "needs_repair"), "{before_defects:#?}");

        // Partial repair: 0.002 mm fixes the 4e-4 mm vertex gap while leaving the 8e-3 mm corner gap failing.
        let partial = run(&mut s, "body.repair", json!({"body": "Bloco", "gap": "0.002 mm"}));
        assert!(
            partial["repair"]["gap_repaired"].as_str().is_some_and(|m| !m.contains("fails 0 tests")),
            "expected partial repair to leave check failures: {partial}"
        );
        let partial_warning = partial["warning"].as_str().expect("partial repair feature warning");
        assert!(partial_warning.contains("SMLib's check still fails it:"), "{partial_warning}");

        let partial_inspect = run(&mut s, "document.inspect", json!({"timeline": "summary", "bodies": "names"}));
        let partial_defects = partial_inspect["defects"].as_array().cloned().unwrap_or_default();
        assert!(
            partial_defects
                .iter()
                .any(|d| d["body"] == "Bloco" && d["kind"] == "needs_repair" && d["detail"].as_str().is_some_and(|t| t.contains("failed test"))),
            "expected needs_repair defect after partial repair: {partial_defects:#?}"
        );
        let repair1_id = partial["feature"].as_u64().unwrap();
        let repair1_row = partial_inspect["timeline"].as_array().unwrap().iter().find(|row| row["id"] == repair1_id).unwrap();
        assert_eq!(repair1_row["warning"], json!(partial_warning));

        // Saving and reopening preserves both the Repair1 warning and the body's needs_repair defect.
        let saved = s.model.saved(&s.doc).unwrap();
        let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
        let (reopened_doc, reopened_cache) = solidcraft_io::read_design_with_model(&bytes).unwrap();
        let reopened_model = solidcraft_doc::Model::adopt(&reopened_doc, &reopened_cache.expect("saved model cache")).unwrap();
        let mut reopened = Session::with_model(std::sync::Arc::new(reopened_doc), s.visibility.clone(), reopened_model);
        let reopened_inspect = run(&mut reopened, "document.inspect", json!({"timeline": "summary", "bodies": "names"}));
        let reopened_defects = reopened_inspect["defects"].as_array().cloned().unwrap_or_default();
        assert!(reopened_defects.iter().any(|d| d["body"] == "Bloco" && d["kind"] == "needs_repair"), "{reopened_defects:#?}");
        let reopened_row = reopened_inspect["timeline"].as_array().unwrap().iter().find(|row| row["id"] == repair1_id).unwrap();
        assert_eq!(reopened_row["warning"], json!(partial_warning));

        // The part still fails its check, so the import still says that it needs repair, here and
        // as opened again.
        let import_warning = |s: &Session| s.model.result(import_id).and_then(|r| r.warning.clone()).unwrap_or_default();
        assert!(import_warning(&s).contains("needs repair"), "{}", import_warning(&s));
        assert!(import_warning(&reopened).contains("needs repair"), "{}", import_warning(&reopened));

        // Full repair: 0.2 mm covers the remaining 8e-3 mm gap to 0 failures and clears both.
        let full = run(&mut s, "body.repair", json!({"body": "Bloco", "gap": "0.2 mm"}));
        assert!(full["repair"]["gap_repaired"].as_str().is_some_and(|m| m.contains("fails 0 tests")), "{full}");
        assert!(full["warning"].is_null(), "expected no warning after full repair: {full}");

        let full_inspect = run(&mut s, "document.inspect", json!({"timeline": "summary", "bodies": "names"}));
        let full_defects = full_inspect["defects"].as_array().cloned().unwrap_or_default();
        assert!(!full_defects.iter().any(|d| d["body"] == "Bloco"), "expected defects cleared after full repair: {full_defects:#?}");
        let repair2_id = full["feature"].as_u64().unwrap();
        let repair2_row = full_inspect["timeline"].as_array().unwrap().iter().find(|row| row["id"] == repair2_id).unwrap();
        assert!(repair2_row["warning"].is_null(), "{repair2_row}");
        assert!(!import_warning(&s).contains("needs repair"), "{}", import_warning(&s));

        let joined =
            s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [18, 28, 8], "operation": "join", "targets": ["Bloco"]}));
        assert!(joined.is_ok(), "boolean join should succeed after full repair: {joined:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "solidcore")]
    /// In a window, a feature's result shows before SMLib's check of it ends
    /// ([`Session::set_background_checks`]). The join on the block (refused by the check, as in
    /// the test above) can show at once; a command that reads the model next reads it checked: the
    /// join failed with the check's error, and no check left running, also for the evaluation the
    /// refusal needed before it.
    #[test]
    fn a_command_that_reads_the_model_reads_it_checked_in_a_window() {
        let dir = std::env::temp_dir().join(format!("solidcraft-bg-checks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block.step");
        std::fs::write(&path, solidcraft_kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE).unwrap();
        let mut s = Session::default();
        let r = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        let id = r["feature"].as_u64().unwrap_or_else(|| panic!("{r}"));
        s.model.result(id).and_then(|f| f.import_report.clone()).expect("the import's check").settled().expect("the check ends");
        s.set_background_checks(true);
        let joined =
            s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [18, 28, 8], "operation": "join", "targets": ["Bloco"]}));
        let measured = s.execute("inspect.measure", &json!({}));
        assert!(measured.is_ok(), "{measured:?}");
        assert!(!s.model.checking_features(), "the command read the model with no check left running");
        // Refused at once (the check ended in time) or once settled: the same error either way.
        let error = match joined {
            Err(e) => e.to_string(),
            Ok(_) => s.model.results.last().and_then(|r| r.error.clone()).expect("the join fails once its check is settled"),
        };
        assert!(error.contains("SMLib's check refuses the result"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "solidcore")]
    /// A window's cut that the check refuses is tried again beside the window, not by the frame
    /// that settles the check: that frame evaluates nothing, and a later one takes what was made.
    #[test]
    fn a_windows_refused_cut_is_tried_again_beside_the_session() {
        let dir = std::env::temp_dir().join(format!("solidcraft-retry-beside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block.step");
        std::fs::write(&path, solidcraft_kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE).unwrap();
        solidcraft_kernel::rigor::following_designs(|| {
            let mut s = Session::default();
            assert!(!s.doc.certify_geometry);
            let r = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
            let id = r["feature"].as_u64().unwrap_or_else(|| panic!("{r}"));
            s.model.result(id).and_then(|f| f.import_report.clone()).expect("the import's check").settled().expect("the check ends");
            s.set_background_checks(true);
            run(
                &mut s,
                "solid.box",
                json!({"length": 10, "width": 10, "height": 10, "corner": [15, 25, 5], "operation": "cut", "targets": ["Bloco"]}),
            );
            if std::thread::available_parallelism().is_ok_and(|n| n.get() < 2) {
                return; // One core: the checks run in line.
            }
            assert!(s.model.checking_features(), "the cut's check runs beside the window");
            assert!(s.model.settle_feature_checks(true), "it refuses the cut");
            let before = s.evaluations;
            assert!(!s.settle_feature_checks(false), "this frame only starts the second try");
            let began = std::time::Instant::now();
            loop {
                assert!(s.evaluations == before && s.model.checking_features(), "nothing is evaluated here while it runs");
                if s.settle_feature_checks(false) {
                    break;
                }
                assert!(began.elapsed().as_secs() < 300);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert!(!s.model.checking_features() && !s.settle_feature_checks(false), "it is not tried without end");
            let error = s.model.results.last().and_then(|r| r.error.clone()).expect("the certified try is refused too");
            assert!(error.contains("SMLib's check refuses the result"), "{error}");
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn repair_part_patches_a_missing_face_as_one_undoable_feature() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
        run(&mut s, "surface.unstitch", json!({"body": "Box", "faces": [[5, 5, 10]]}));
        let open = |s: &Session| s.model.state().body("Box").is_some_and(|b| b.body.is_surface());
        assert!(open(&s));
        // A hole alone: nothing is sewn, and the reason names the hole.
        let err = s.execute("body.repair", &json!({"body": "Box"})).unwrap_err().to_string();
        assert!(err.contains("a loop of 4 edges"), "{err}");
        let features = s.doc.features.len();
        let v = run(&mut s, "body.repair", json!({"body": "Box", "patch_holes": true}));
        assert_eq!(s.doc.features.len(), features + 1);
        let done = &v["repair"];
        assert_eq!(done["holes"][0]["patched"], json!(true), "{v}");
        assert_eq!(done["holes"][0]["continuity"], json!("g0"), "{v}");
        assert_eq!(done["holes"][0]["patch"]["command"], json!("surface.patch"), "{v}");
        assert_eq!(done["faces"], json!([5, 6]));
        assert_eq!((done["closed"].clone(), done["modelling"].clone()), (json!(true), json!(true)));
        assert!((done["volume"].as_f64().unwrap() - 1000.0).abs() < 1e-6, "{v}");
        assert_eq!(v["changed_bodies"], json!(["Box"]));
        assert!(!open(&s));
        // Saved and opened again, the feature repairs the part again.
        let cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(cold.model.state().body("Box").is_some_and(|b| !b.body.is_surface()));
        run(&mut s, "edit.undo", json!({}));
        assert!(open(&s));
        // A solid with nothing to repair, an unknown body, a gap out of range: refused, nothing added.
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Solid"}));
        for p in
            [json!({"body": "Solid"}), json!({"body": "Nope"}), json!({}), json!({"body": "Box", "gap": "5 mm"}), json!({"body": "Box", "gap": "-1"})]
        {
            let n = s.doc.features.len();
            assert!(s.execute("body.repair", &p).is_err(), "{p}");
            assert_eq!(s.doc.features.len(), n, "{p}");
        }
    }

    /// #40418: Repair Part with `patch_holes` on a 40 × 20 × 10 mm block whose missing top rises
    /// slightly in the middle (`0.000015`, `0.001`, `0.01 mm`) closes smoothly at G0 near the rim
    /// instead of building a 17 mm G1 dome (+46% volume).
    #[test]
    fn repair_part_closes_slightly_arched_top_on_planar_walls_without_dome() {
        // Expected volumes derived from 8000 + 20 * (r^2 * asin(20 / r) - 20 * (r - rise)),
        // r = (20^2 + rise^2) / (2 * rise).
        let cases: [(f64, f64); 3] = [(0.000_015, 8_000.008_000_731_468), (0.001, 8_000.533_333_327_621), (0.01, 8_005.333_333_599_847)];
        for (rise, want) in cases {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "P"}));
            run(&mut s, "sketch.line", json!({"points": [[0, 10], [0, 0], [40, 0], [40, 10]], "infer": false}));
            run(&mut s, "sketch.arc.three_point", json!({"start": [0, 10], "end": [40, 10], "through": [20, 10.0 + rise]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "P", "distance": -20, "operation": "new", "body_name": "B"}));
            run(&mut s, "surface.unstitch", json!({"body": "B", "faces": [[20, 10, 10.0 + rise]]}));
            run(&mut s, "solid.remove", json!({"bodies": ["Body1"]}));
            let v = run(&mut s, "body.repair", json!({"body": "B", "patch_holes": true}));
            let done = &v["repair"];
            assert_eq!(done["closed"], json!(true), "rise={rise}: {v}");
            assert_eq!(done["modelling"], json!(true), "rise={rise}: {v}");
            assert_eq!(done["holes"][0]["continuity"], json!("g0"), "rise={rise}: {v}");
            assert_eq!(done["holes"][0]["patched"], json!(true), "rise={rise}: {v}");
            let got = done["volume"].as_f64().unwrap();
            assert!((got - want).abs() < 1e-3 * want, "rise={rise}: got {got:.6}, want {want:.6}");
        }
    }

    /// A bowl as STEP: the paraboloid z = (x² + y²)/40 up to a flat lid at z = 10 (a disc of radius
    /// 20), with a hole in the paraboloid whose six sides stand over a regular hexagon 10 from the axis
    /// to its corners. Each side is a quadratic B-spline on the paraboloid with a knot at its
    /// middle, on `[0.1, 0.7]` and `[1.1, 3.7]` in turn.
    #[cfg(feature = "solidcore")]
    fn bowl_with_a_six_sided_hole_step() -> String {
        use cad_geom::det::DetMath;
        struct Out(String, usize);
        impl Out {
            fn add(&mut self, entity: String) -> usize {
                self.1 += 1;
                self.0 += &format!("#{}={entity};\n", self.1);
                self.1
            }
            fn point(&mut self, [x, y, z]: [f64; 3]) -> usize {
                self.add(format!("CARTESIAN_POINT('',({x:?},{y:?},{z:?}))"))
            }
            fn vertex(&mut self, p: [f64; 3]) -> usize {
                let p = self.point(p);
                self.add(format!("VERTEX_POINT('',#{p})"))
            }
            fn edges(&mut self, edges: &[usize], forward: bool) -> usize {
                let way = if forward { ".T." } else { ".F." };
                let uses: Vec<String> = edges.iter().map(|e| format!("#{}", self.add(format!("ORIENTED_EDGE('',*,*,#{e},{way})")))).collect();
                self.add(format!("EDGE_LOOP('',({}))", uses.join(",")))
            }
        }
        let mut out = Out(String::new(), 0);
        let hexagon: Vec<[f64; 2]> = (0..6)
            .map(|k| {
                let a = 0.3 + k as f64 * std::f64::consts::TAU / 6.0;
                [10.0 * a.det_cos(), 10.0 * a.det_sin()]
            })
            .collect();
        let corners: Vec<usize> = hexagon.iter().map(|[x, y]| out.vertex([*x, *y, (x * x + y * y) / 40.0])).collect();
        let sides: Vec<usize> = (0..6)
            .map(|k| {
                // Over the straight side L(s) the height is quadratic: its control points are its
                // polar form's values L(s)·L(t)/40 at successive knots s, t.
                let on = |s: f64| [0, 1].map(|i| hexagon[k][i] + (hexagon[(k + 1) % 6][i] - hexagon[k][i]) * s);
                let points: Vec<String> = [(0.0, 0.0), (0.0, 0.5), (0.5, 1.0), (1.0, 1.0)]
                    .into_iter()
                    .map(|(s, t)| {
                        let ([x, y], [a, b], [c, d]) = (on(0.5 * (s + t)), on(s), on(t));
                        format!("#{}", out.point([x, y, (a * c + b * d) / 40.0]))
                    })
                    .collect();
                let knots = if k % 2 == 0 { "0.1,0.4,0.7" } else { "1.1,2.4,3.7" };
                let curve =
                    out.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',2,({}),.UNSPECIFIED.,.F.,.F.,(3,1,3),({knots}),.UNSPECIFIED.)", points.join(",")));
                out.add(format!("EDGE_CURVE('',#{},#{},#{curve},.T.)", corners[k], corners[(k + 1) % 6]))
            })
            .collect();
        // The lid: its plane and its circle about the same axes.
        let (centre, start) = (out.point([0.0, 0.0, 10.0]), out.vertex([20.0, 0.0, 10.0]));
        let (up, x) = (out.add("DIRECTION('',(0.,0.,1.))".into()), out.add("DIRECTION('',(1.,0.,0.))".into()));
        let axes = out.add(format!("AXIS2_PLACEMENT_3D('',#{centre},#{up},#{x})"));
        let plane = out.add(format!("PLANE('',#{axes})"));
        let circle = out.add(format!("CIRCLE('',#{axes},20.)"));
        let rim = out.add(format!("EDGE_CURVE('',#{start},#{start},#{circle},.T.)"));
        let around = out.edges(&[rim], true);
        let bound = out.add(format!("FACE_OUTER_BOUND('',#{around},.T.)"));
        let lid = out.add(format!("ADVANCED_FACE('',(#{bound}),#{plane},.T.)"));
        // The paraboloid over the square of half-width 24: x² there has the control values 576, −576,
        // 576. Its u × v normal is up, into the bowl, so the face runs against it, with the
        // lid's rim backwards and the hole (seen from below) forwards.
        let (at, square) = ([-24.0, 0.0, 24.0], [576.0, -576.0, 576.0]);
        let net: Vec<String> = (0..3)
            .map(|i| {
                let row: Vec<String> = (0..3).map(|j| format!("#{}", out.point([at[i], at[j], (square[i] + square[j]) / 40.0]))).collect();
                format!("({})", row.join(","))
            })
            .collect();
        let paraboloid = out.add(format!(
            "B_SPLINE_SURFACE_WITH_KNOTS('',2,2,({}),.UNSPECIFIED.,.F.,.F.,.F.,(3,3),(3,3),(0.,1.),(0.,1.),.UNSPECIFIED.)",
            net.join(",")
        ));
        let (outside, hole) = (out.edges(&[rim], false), out.edges(&sides, true));
        let (outside, hole) = (out.add(format!("FACE_OUTER_BOUND('',#{outside},.T.)")), out.add(format!("FACE_BOUND('',#{hole},.T.)")));
        let bowl = out.add(format!("ADVANCED_FACE('',(#{outside},#{hole}),#{paraboloid},.F.)"));
        let shell = out.add(format!("OPEN_SHELL('',(#{bowl},#{lid}))"));
        let model = out.add(format!("SHELL_BASED_SURFACE_MODEL('Bowl',(#{shell}))"));
        let mm = out.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))".into());
        let radian = out.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))".into());
        let steradian = out.add("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())".into());
        let accuracy = out.add(format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-06),#{mm},'distance_accuracy_value','')"));
        let context = out.add(format!(
            "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{accuracy}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{mm},#{radian},#{steradian}))REPRESENTATION_CONTEXT('',''))"
        ));
        out.add(format!("MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#{model}),#{context})"));
        format!(
            "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('bowl','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;\nDATA;\n{}ENDSEC;\nEND-ISO-10303-21;\n",
            out.0
        )
    }

    /// Repair closes a six-sided hole whose edges are splines with a knot at their middle, on
    /// intervals that halve to a rounding error beside it: refused before as "the knot spaces are
    /// invalid or incompatible". A paraboloid of radius R filled to the height h holds πR²h/2, here
    /// 2000π mm³. A lid across the hole that ignored the bowl's slope would lose what is between
    /// it and the paraboloid: at the hole's lowest rim, z = 75/40 (the middles of its sides), the
    /// circle inside the hexagon (radius² 75) alone holds π·75·1.875/2 ≈ 221 mm³ below that
    /// level. The patch is tangent to the bowl all round, so it follows the paraboloid across: it
    /// is asked to be within a quarter of that.
    #[cfg(feature = "solidcore")]
    #[test]
    fn repair_part_patches_a_six_sided_hole_of_spline_edges() {
        let dir = std::env::temp_dir().join(format!("solidcraft-six-sided-hole-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bowl.step");
        std::fs::write(&path, bowl_with_a_six_sided_hole_step()).unwrap();
        let mut s = Session::default();
        let imported = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        let _ = std::fs::remove_dir_all(&dir);
        let name = imported["created_bodies"][0].as_str().unwrap_or_else(|| panic!("{imported}")).to_string();
        assert!(s.model.state().body(&name).is_some_and(|b| b.body.is_surface()));
        let v = run(&mut s, "body.repair", json!({"body": name, "patch_holes": true}));
        let done = &v["repair"];
        assert_eq!(done["holes"].as_array().map(Vec::len), Some(1), "{v}");
        assert_eq!(done["holes"][0]["patched"], json!(true), "{v}");
        assert_eq!(done["holes"][0]["continuity"], json!("g1"), "{v}");
        // The bowl and its lid, and a patch to each corner of the hole.
        assert_eq!(done["faces"], json!([2, 8]), "{v}");
        assert_eq!((done["closed"].clone(), done["modelling"].clone()), (json!(true), json!(true)), "{v}");
        let (volume, whole) = (done["volume"].as_f64().unwrap(), 2000.0 * std::f64::consts::PI);
        assert!((volume - whole).abs() < 55.0, "{volume} against {whole}");
    }

    #[test]
    fn body_rename_preserves_plastic_rules_and_current_visibility_through_history() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"}));
        run(&mut s, "plastic.manage_rules", json!({"name": "Housing", "draft": "3 deg"}));
        run(&mut s, "plastic.assign_rule", json!({"bodies": ["Plate"], "rule": "Housing"}));
        run(&mut s, "browser.visibility", json!({"items": ["Plate"], "visible": false}));
        run(&mut s, "body.rename", json!({"body": "Plate", "name": "Base"}));
        assert_eq!(run(&mut s, "plastic.rules", json!({}))["assigned"], json!({"Base": "Housing"}));
        assert!(!s.body_visible("Base"));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(run(&mut s, "plastic.rules", json!({}))["assigned"], json!({"Plate": "Housing"}));
        assert!(!s.body_visible("Plate"), "undo must keep the body hidden");
        run(&mut s, "edit.redo", json!({}));
        assert!(!s.body_visible("Base"));
        // Showing a body is its own undo step; the rename keeps the correct hidden name on
        // either side of that step, and neither operation loses the assigned rule.
        run(&mut s, "browser.visibility", json!({"items": ["Base"], "visible": true}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(names(&s), ["Base"]);
        assert!(!s.body_visible("Base"));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(names(&s), ["Plate"]);
        assert!(!s.body_visible("Plate"));
        run(&mut s, "edit.redo", json!({}));
        assert!(!s.body_visible("Base"));
        run(&mut s, "edit.redo", json!({}));
        assert!(s.body_visible("Base"));
        run(&mut s, "browser.visibility", json!({"items": ["Base"], "visible": false}));
        let mut saved = (*s.doc).clone();
        saved.visibility = s.visibility.clone();
        let reopened = Session::new(serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap());
        assert_eq!(reopened.doc.plastic.assigned.get("Base").map(String::as_str), Some("Housing"));
        assert!(!reopened.body_visible("Base"));
    }

    #[test]
    fn body_rename_undo_keeps_hidden_bodies_with_downstream_users_hidden() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Peg"}));
        run(&mut s, "solid.move", json!({"bodies": ["Peg"], "translate": [0, 0, 5]}));
        run(&mut s, "browser.visibility", json!({"items": ["Peg"], "visible": false}));
        run(&mut s, "body.rename", json!({"body": "Peg", "name": "Stud"}));
        run(&mut s, "edit.undo", json!({}));
        assert!(!s.body_visible("Peg"));
        assert_eq!(s.visibility.hidden_bodies, ["Peg"]);
        run(&mut s, "edit.redo", json!({}));
        assert!(!s.body_visible("Stud"));
    }

    /// The first edit after an undo raises the design's id counter past every id the session gave
    /// out, so the rename it makes is no longer the only difference from the design before it.
    /// What follows a body through a rename (hidden, see-through, locked) must still find it.
    #[test]
    fn the_first_body_rename_after_an_undo_keeps_the_body_hidden_and_see_through() {
        let after_undo = || {
            let mut s = Session::default();
            two_boxes(&mut s);
            run(&mut s, "browser.visibility", json!({"items": ["A"], "visible": false}));
            run(&mut s, "browser.opacity", json!({"percent": 40, "bodies": ["B"]}));
            s.visibility.locked_bodies.push("B".into());
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "body_name": "C"}));
            run(&mut s, "edit.undo", json!({}));
            s
        };
        let mut s = after_undo();
        run(&mut s, "body.rename", json!({"body": "A", "name": "Z"}));
        assert_eq!(s.visibility.hidden_bodies, ["Z"]);
        assert!(!s.body_visible("Z"), "the renamed body is still hidden");
        let mut s = after_undo();
        run(&mut s, "body.rename", json!({"body": "B", "name": "Y"}));
        assert_eq!(s.display_opacity("Y"), 0.4, "the renamed body is still see-through");
        assert_eq!(s.visibility.locked_bodies, ["Y"], "and still locked");
    }

    /// Two 5 mm boxes, `A` and `B`, as the #9737 repro script makes them.
    /// A body's hide and see-through go with it when it is deleted: the next body, which takes
    /// its name, starts shown and opaque. Undo brings them back with the body.
    #[test]
    fn a_new_body_does_not_take_a_deleted_bodys_hide_or_opacity() {
        for command in ["timeline.delete", "component.delete"] {
            let mut s = Session::default();
            let component = (command == "component.delete").then(|| run(&mut s, "component.create", json!({"name": "K"}))["component"].clone());
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "name": "Old"}));
            let shown = names(&s);
            let body = s.world_state().unwrap().bodies[0].name.clone();
            run(&mut s, "browser.opacity", json!({"percent": 30, "bodies": [body]}));
            run(&mut s, "browser.visibility", json!({"items": [body], "visible": false}));
            let before = s.visibility.clone();
            match &component {
                Some(id) => run(&mut s, command, json!({"component": id})),
                None => run(&mut s, command, json!({"feature": "Old"})),
            };
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "solid.box", json!({"length": 3, "width": 3, "height": 3, "corner": [20, 0, 0]}));
            assert_eq!(names(&s), shown, "{command}: the new body takes the freed name");
            assert!(s.body_visible(&body), "{command}: {:?}", s.visibility.hidden_bodies);
            assert!(s.visibility.opacity.bodies().is_empty(), "{command}: {:?}", s.visibility.opacity);
            while s.doc.features.iter().all(|f| f.name != "Old") {
                run(&mut s, "edit.undo", json!({}));
            }
            assert_eq!(s.visibility, before, "{command}: undo gives the deleted body its hide back");
        }
    }

    /// The same for a body whose feature is suppressed at the delete, and for a body built
    /// outside a deleted component from a sketch inside it.
    #[test]
    fn a_delete_forgets_the_hide_of_a_suppressed_or_cascaded_body() {
        for (command, suppressed) in [("timeline.delete", true), ("component.delete", true), ("component.delete", false)] {
            let mut s = Session::default();
            let component = run(&mut s, "component.create", json!({"name": "K"}))["component"].clone();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
            run(&mut s, "sketch.finish", json!({}));
            // Outside the component when it is not suppressed: deleted only for its sketch.
            if !suppressed {
                run(&mut s, "component.activate", json!({"component": 0}));
            }
            run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 5, "name": "Old"}));
            let body = s.world_state().unwrap().bodies[0].name.clone();
            run(&mut s, "browser.visibility", json!({"items": [body], "visible": false}));
            if suppressed {
                run(&mut s, "timeline.suppress", json!({"feature": "Old"}));
            }
            match command {
                "component.delete" => run(&mut s, command, json!({"component": component})),
                _ => run(&mut s, command, json!({"feature": "Old"})),
            };
            assert!(s.visibility.hidden_bodies.is_empty(), "{command} suppressed={suppressed}: {:?}", s.visibility.hidden_bodies);
        }
    }

    /// The same in a part's other placements for a body whose feature is suppressed at the delete:
    /// no placement shows the body then, and its name in each is still forgotten. Undo gives the
    /// hide back.
    #[test]
    fn a_delete_forgets_the_hide_of_a_suppressed_body_in_every_placement() {
        for command in ["timeline.delete", "component.delete"] {
            let mut s = Session::default();
            let component = run(&mut s, "component.create", json!({"name": "K"}))["component"].clone();
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "name": "Old", "body_name": "Lid"}));
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "occurrence.copy", json!({"component": "K", "translate": [20, 0, 0]}));
            run(&mut s, "browser.visibility", json!({"items": ["Lid (K:2)"], "visible": false}));
            run(&mut s, "timeline.suppress", json!({"feature": "Old"}));
            assert_eq!(s.visibility.hidden_bodies, ["Lid (K:2)"], "{command}: a suppressed body keeps its hide");
            match command {
                "component.delete" => run(&mut s, command, json!({"component": component})),
                _ => run(&mut s, command, json!({"feature": "Old"})),
            };
            assert!(s.visibility.hidden_bodies.is_empty(), "{command}: {:?}", s.visibility.hidden_bodies);
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.visibility.hidden_bodies, ["Lid (K:2)"], "{command}: undo gives the hide back");
        }
    }

    /// Delete takes several components in one change: each one's body loses its hide, lock and
    /// see-through with it, and Undo brings them all back.
    #[test]
    fn deleting_two_components_together_forgets_both_bodies_hides() {
        let mut s = Session::default();
        let components: Vec<Value> = ["K", "L"]
            .iter()
            .enumerate()
            .map(|(i, name)| {
                run(&mut s, "component.activate", json!({"component": 0}));
                let component = run(&mut s, "component.create", json!({"name": name}))["component"].clone();
                run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [10 * i, 0, 0]}));
                component
            })
            .collect();
        run(&mut s, "component.activate", json!({"component": 0}));
        let shown = names(&s);
        let bodies: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(bodies.len(), 2);
        run(&mut s, "browser.opacity", json!({"percent": 30, "bodies": bodies}));
        run(&mut s, "browser.visibility", json!({"items": bodies, "visible": false}));
        s.visibility.locked_bodies.extend(bodies.iter().cloned());
        let before = s.visibility.clone();
        run(&mut s, "selection.delete", json!({"components": components}));
        assert!(s.visibility.hidden_bodies.is_empty(), "{:?}", s.visibility.hidden_bodies);
        assert!(s.visibility.locked_bodies.is_empty(), "{:?}", s.visibility.locked_bodies);
        assert!(s.visibility.opacity.bodies().is_empty(), "{:?}", s.visibility.opacity);
        for i in 0..2 {
            run(&mut s, "solid.box", json!({"length": 3, "width": 3, "height": 3, "corner": [10 * i, 20, 0]}));
        }
        assert_eq!(names(&s), shown, "the new bodies take the freed names");
        assert!(bodies.iter().all(|b| s.body_visible(b)), "{:?}", s.visibility.hidden_bodies);
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility, before, "undo gives the deleted bodies their hide back");
    }

    #[test]
    fn a_world_state_that_fails_forgets_no_hide() {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "K"}));
        s.visibility.hidden_bodies.push("Gone".to_string());
        s.world_state().unwrap();
        // The placed model this session holds, now one that could not be placed.
        s.world_cache.lock().unwrap().as_mut().unwrap().world = Err("cannot place".into());
        assert!(s.world_state().is_err());
        s.forget_deleted_bodies(["Gone".to_string()].into());
        assert_eq!(s.visibility.hidden_bodies, ["Gone"]);
    }

    /// A body folder forgets a deleted body, so a new body given its name does not join the folder.
    #[test]
    fn a_new_body_does_not_join_the_folder_of_a_deleted_body_of_its_name() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "name": "FA", "body_name": "A"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [10, 0, 0], "name": "FB", "body_name": "B"}));
        run(&mut s, "browser.group", json!({"folder": "bodies", "items": ["A", "B"], "name": "G"}));
        run(&mut s, "timeline.delete", json!({"features": ["FA"]}));
        run(&mut s, "solid.box", json!({"length": 3, "width": 3, "height": 3, "corner": [0, 20, 0], "name": "FN", "body_name": "A"}));
        let items: Vec<_> = s.doc.browser_groups.iter().flat_map(|g| g.items.iter().filter_map(|e| e.as_item())).collect();
        assert_eq!(items, ["B"]);
    }

    fn two_boxes(s: &mut Session) {
        run(s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "A"}));
        run(s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [10, 0, 0], "body_name": "B"}));
    }

    fn delete_selection(s: &mut Session) -> Value {
        let items: Vec<Value> = s.selection.iter().map(|x| serde_json::to_value(x).unwrap()).collect();
        match s.execute("selection.delete", &json!({"items": items})) {
            Ok(v) => v,
            Err(e) => panic!("selection.delete: {e}"),
        }
    }

    /// #3504: Ctrl+I isolates the selection (a face names its body) and Ctrl+Shift+I puts back what
    /// it hid; with nothing selected Isolate refuses rather than hiding everything.
    #[test]
    fn the_isolate_keys_act_on_the_selection() {
        let mut s = Session::default();
        two_boxes(&mut s);
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "body_name": "C"}));
        let spec = |id: &str| crate::find_command(id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!((spec("browser.isolate").shortcut, spec("browser.unisolate").shortcut), (Some("Ctrl+I"), Some("Ctrl+Shift+I")));
        s.clear_selection();
        assert!(s.execute("browser.isolate", &json!({})).is_err(), "nothing selected");
        // Select All's whole-body scope isolates its bodies: nothing to hide, nothing refused.
        s.selection_all_bodies = true;
        run(&mut s, "browser.isolate", json!({}));
        assert!(s.visibility.hidden_bodies.is_empty() && s.visibility.before_isolate.is_some());
        run(&mut s, "browser.unisolate", json!({}));
        s.clear_selection();
        assert!(s.visibility.hidden_bodies.is_empty() && s.visibility.before_isolate.is_none());
        s.selection = vec![crate::Sel::Face { body: "B".into(), index: 0, point: Default::default() }];
        run(&mut s, "browser.isolate", json!({}));
        assert_eq!(s.visibility.hidden_bodies, ["A", "C"]);
        // The bodies on screen when it began, for drawing what it hid see-through or as edges.
        let shown: Vec<&str> = s.visibility.before_isolate.as_ref().unwrap().shown_bodies.iter().map(String::as_str).collect();
        assert_eq!(shown, ["A", "B", "C"]);
        // #8120: the Isolate is a viewport status, ended by its own command, as Zebra is.
        let status = s.status_items().into_iter().find(|item| item.id == crate::status_items::StatusId::Isolate).expect("an Isolate status");
        assert_eq!(status.setting, crate::status_items::StatusSetting::Isolate { hidden: 2 });
        assert_eq!((status.clear.command.as_str(), status.clear.params.clear), ("browser.isolate", true));
        run(&mut s, &status.clear.command, json!({"clear": true}));
        assert!(s.status_items().iter().all(|item| item.id != crate::status_items::StatusId::Isolate), "ended");
        run(&mut s, "browser.isolate", json!({}));
        run(&mut s, "browser.unisolate", json!({}));
        assert!(s.visibility.hidden_bodies.is_empty() && s.visibility.before_isolate.is_none());
        // With nothing isolated, Ctrl+Shift+I leaves what the user hid alone.
        run(&mut s, "browser.visibility", json!({"items": ["C"], "visible": false}));
        assert!(s.execute("browser.unisolate", &json!({})).is_err(), "nothing is isolated");
        assert_eq!(s.visibility.hidden_bodies, ["C"], "and nothing is shown");
    }

    /// #36130: Show/Hide All Bodies hides what shows and brings back exactly that, with nothing
    /// selected: a body hidden before stays hidden, one made or renamed in between is followed.
    #[test]
    fn toggle_bodies_brings_back_the_bodies_it_hid() {
        let mut s = Session::default();
        assert!(s.execute("browser.toggle_bodies", &json!({})).is_err(), "no bodies");
        two_boxes(&mut s);
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "body_name": "C"}));
        run(&mut s, "browser.visibility", json!({"items": ["B"], "visible": false}));
        s.clear_selection();
        let r = run(&mut s, "browser.toggle_bodies", json!({}));
        assert_eq!((&r["visible"], &r["changed"]), (&json!(false), &json!(2)));
        assert!(shown_bodies(&s).is_empty());
        let r = run(&mut s, "browser.toggle_bodies", json!({}));
        assert_eq!((&r["visible"], &r["changed"]), (&json!(true), &json!(2)));
        assert_eq!(shown_bodies(&s), ["A", "C"]);

        // Work done in the empty view: a new body shows, and stays; a rename is followed.
        run(&mut s, "browser.toggle_bodies", json!({}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [40, 0, 0], "body_name": "D"}));
        run(&mut s, "body.rename", json!({"body": "A", "name": "Lid"}));
        assert_eq!(shown_bodies(&s), ["D"]);
        run(&mut s, "browser.toggle_bodies", json!({}));
        assert_eq!(shown_bodies(&s), ["C", "D", "Lid"]);

        // One step to undo each time, and an undone hide is not still waiting to be put back.
        run(&mut s, "browser.toggle_bodies", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(shown_bodies(&s), ["C", "D", "Lid"]);
        run(&mut s, "browser.toggle_bodies", json!({}));
        assert!(shown_bodies(&s).is_empty());

        // Once one of them is shown another way, the next run hides what shows then.
        run(&mut s, "browser.visibility", json!({"items": ["C"], "visible": true}));
        run(&mut s, "browser.toggle_bodies", json!({}));
        assert!(shown_bodies(&s).is_empty());
        run(&mut s, "browser.toggle_bodies", json!({}));
        assert_eq!(shown_bodies(&s), ["C"]);

        // An undo of that hides them again, and the next run brings the same ones back; so does a
        // hide that was undone and redone.
        run(&mut s, "edit.undo", json!({}));
        assert!(shown_bodies(&s).is_empty());
        run(&mut s, "browser.toggle_bodies", json!({}));
        assert_eq!(shown_bodies(&s), ["C"]);
        run(&mut s, "browser.toggle_bodies", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(shown_bodies(&s), ["C"]);
        run(&mut s, "edit.redo", json!({}));
        run(&mut s, "browser.toggle_bodies", json!({}));
        assert_eq!(shown_bodies(&s), ["C"]);

        // With every body hidden by hand there is nothing it knows to show.
        run(&mut s, "browser.visibility", json!({"folder": "bodies", "visible": false}));
        let hidden = s.visibility.clone();
        assert!(s.execute("browser.toggle_bodies", &json!({})).unwrap_err().to_string().contains("Show All"));
        assert!(s.visibility == hidden, "a refusal changes nothing");
    }

    /// #36130: the placed copies of a part are bodies of their own: a hidden copy stays hidden.
    #[test]
    fn toggle_bodies_keeps_hidden_placements_hidden() {
        let mut s = Session::default();
        let first = run(&mut s, "component.create", json!({"name": "Part"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "A"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let mut copy = |x: i32| run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [x, 0, 0]}))["occurrence"].as_u64().unwrap();
        let (second, _third) = (copy(20), copy(40));
        run(&mut s, "browser.visibility", json!({"paths": [[second]], "visible": false}));
        let shown = shown_bodies(&s);
        assert_eq!(shown.len(), 2, "{shown:?}");
        assert_eq!(run(&mut s, "browser.toggle_bodies", json!({}))["changed"], 2);
        assert!(shown_bodies(&s).is_empty());
        run(&mut s, "browser.toggle_bodies", json!({}));
        assert_eq!(shown_bodies(&s), shown);
        assert_eq!(s.visibility.hidden_occurrences, [vec![second]]);

        // A placement hidden while all bodies are hidden stays so.
        run(&mut s, "browser.toggle_bodies", json!({}));
        run(&mut s, "browser.visibility", json!({"paths": [[first]], "visible": false}));
        run(&mut s, "browser.toggle_bodies", json!({}));
        assert_eq!(shown_bodies(&s).len(), 1);
    }

    /// An `isolate`, `unisolate` or `clear` that is not true or false is refused with its name. It
    /// used to be read as off, so `isolate: "true"` showed the body without hiding the rest, and
    /// `clear: 1` on `browser.isolate` isolated the selection instead of ending the Isolate.
    #[test]
    fn an_isolate_flag_that_is_not_true_or_false_is_refused_not_read_as_off() {
        let mut s = Session::default();
        two_boxes(&mut s);
        s.selection = vec![crate::Sel::Face { body: "B".into(), index: 0, point: Default::default() }];
        for clear in [json!("true"), json!(1), json!([true])] {
            let error = s.execute("browser.isolate", &json!({"clear": clear})).unwrap_err().to_string();
            assert!(error.contains("`clear` must be true or false"), "{error}");
            assert!(s.visibility.hidden_bodies.is_empty() && s.visibility.before_isolate.is_none(), "nothing was isolated");
        }
        for isolate in [json!("true"), json!(1), json!({})] {
            let error = s.execute("browser.visibility", &json!({"items": ["B"], "visible": true, "isolate": isolate})).unwrap_err().to_string();
            assert!(error.contains("`isolate` must be true or false"), "{error}");
            assert!(s.visibility.hidden_bodies.is_empty() && s.visibility.before_isolate.is_none(), "nothing was isolated");
        }
        run(&mut s, "browser.visibility", json!({"items": ["B"], "visible": true, "isolate": true}));
        assert_eq!(s.visibility.hidden_bodies, ["A"]);
        for unisolate in [json!("true"), json!(1)] {
            let error = s.execute("browser.visibility", &json!({"visible": true, "unisolate": unisolate})).unwrap_err().to_string();
            assert!(error.contains("`unisolate` must be true or false"), "{error}");
            assert_eq!(s.visibility.hidden_bodies, ["A"], "the Isolate is still in effect");
        }
        // A flag left out, null or false is a plain show, as before.
        for isolate in [json!(null), json!(false)] {
            run(&mut s, "browser.visibility", json!({"items": ["A"], "visible": true, "isolate": isolate}));
            assert!(s.visibility.hidden_bodies.is_empty(), "shown, nothing else hidden");
            run(&mut s, "browser.visibility", json!({"items": ["A"], "visible": false}));
        }
        run(&mut s, "browser.visibility", json!({"visible": true, "unisolate": true}));
        assert!(s.visibility.hidden_bodies.is_empty());
    }

    /// #8120: a body hidden before the Isolate and renamed during it stays hidden after Unisolate,
    /// and a folder hidden during it stays hidden.
    #[test]
    fn unisolate_follows_renames_and_keeps_later_folder_hides() {
        let mut s = Session::default();
        two_boxes(&mut s);
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "body_name": "C"}));
        run(&mut s, "browser.visibility", json!({"items": ["C"], "visible": false}));
        run(&mut s, "browser.visibility", json!({"items": ["A"], "visible": true, "isolate": true}));
        run(&mut s, "body.rename", json!({"body": "C", "name": "D"}));
        assert!(!s.visibility.before_isolate.as_ref().unwrap().shown_bodies.contains("C"), "C was hidden before the Isolate");
        run(&mut s, "body.rename", json!({"body": "B", "name": "E"}));
        assert!(s.visibility.before_isolate.as_ref().unwrap().shown_bodies.contains("E"), "a rename follows into what was on screen");
        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/sketches"], "visible": false}));
        run(&mut s, "browser.unisolate", json!({}));
        assert_eq!(s.visibility.hidden_bodies, ["D"], "the renamed body stays hidden");
        assert!(s.visibility.hidden_folders.iter().any(|k| k == "c0/sketches"), "the folder hidden while isolating stays hidden");
    }

    /// #8120: Unisolate puts back what the Isolates hid, as it was before the first one, is one
    /// undo step, and is never saved with the design.
    #[test]
    fn unisolate_restores_what_isolate_hid() {
        let mut s = Session::default();
        two_boxes(&mut s);
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "body_name": "C"}));
        let hidden = |s: &Session| s.visibility.hidden_bodies.clone();
        run(&mut s, "browser.visibility", json!({"items": ["C"], "visible": false}));
        run(&mut s, "browser.visibility", json!({"items": ["A"], "visible": true, "isolate": true}));
        run(&mut s, "browser.visibility", json!({"items": ["B"], "visible": true, "isolate": true}));
        assert_eq!(hidden(&s).len(), 2, "only B is shown");
        assert!(!serde_json::to_string(&s.visibility).unwrap().contains("isolate"), "the snapshot is not saved");
        let undo = s.undo.len();
        run(&mut s, "browser.visibility", json!({"visible": true, "unisolate": true}));
        assert_eq!(hidden(&s), ["C"], "back to before the first Isolate, C still hidden by hand");
        assert!(s.visibility.before_isolate.is_none());
        assert_eq!(s.undo.len(), undo + 1);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(hidden(&s).len(), 2, "undo brings the isolation back");
        assert!(s.visibility.before_isolate.is_some(), "and Unisolate with it");
        run(&mut s, "edit.redo", json!({}));
        // With no Isolate in effect, Unisolate shows every body, and nothing else (#22707).
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Spare"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "browser.visibility", json!({"folder": "sketches", "visible": false}));
        run(&mut s, "browser.visibility", json!({"folder": "origin", "visible": false}));
        let (sketches, origin) = (s.visibility.hidden_sketches.clone(), s.visibility.hidden_origin.clone());
        assert!(!sketches.is_empty() && !origin.is_empty());
        run(&mut s, "browser.visibility", json!({"visible": true, "unisolate": true}));
        assert!(hidden(&s).is_empty());
        assert_eq!(s.visibility.hidden_sketches, sketches, "the hidden sketches stay hidden");
        assert!(s.visibility.shown_sketches.is_empty(), "and none is marked shown");
        assert_eq!(s.visibility.hidden_origin, origin, "the origin too");
        assert!(s.execute("browser.visibility", &json!({"visible": false, "unisolate": true})).is_err());
        assert!(s.execute("browser.visibility", &json!({"visible": true, "unisolate": true, "items": ["A"]})).is_err());
    }

    #[test]
    fn selection_follows_body_rename_and_delete_hits_the_renamed_body() {
        // #9737: after renaming a selected body the selection is the new name, and Delete
        // deletes it — the "nothing to delete" and the wrong-body delete are both gone.
        let mut s = Session::default();
        two_boxes(&mut s);
        run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "A"}]}));
        run(&mut s, "body.rename", json!({"body": "A", "name": "Renamed"}));
        assert_eq!(s.selection, vec![crate::Sel::Body { name: "Renamed".into() }]);
        delete_selection(&mut s);
        assert_eq!(names(&s), ["B"]);
        // The old name is free; B takes it, and Delete finds nothing — B is never deleted.
        run(&mut s, "body.rename", json!({"body": "B", "name": "A"}));
        assert!(s.execute("selection.delete", &json!({"items": []})).is_err());
        assert_eq!(names(&s), ["A"]);
    }

    #[test]
    fn renaming_the_selection_leaves_the_old_name_for_another_body_to_take() {
        // The wrong-body delete, head on: B takes A's name before Delete is pressed. The
        // selection followed the rename, so Delete takes `Renamed` and B (now `A`) survives.
        let mut s = Session::default();
        two_boxes(&mut s);
        run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "A"}]}));
        run(&mut s, "body.rename", json!({"body": "A", "name": "Renamed"}));
        run(&mut s, "body.rename", json!({"body": "B", "name": "A"}));
        assert_eq!(s.selection, vec![crate::Sel::Body { name: "Renamed".into() }]);
        delete_selection(&mut s);
        assert_eq!(names(&s), ["A"]);
    }

    #[test]
    fn face_selection_follows_the_body_rename() {
        let mut s = Session::default();
        two_boxes(&mut s);
        let face = json!({"type": "face", "body": "A", "index": 0, "point": [2.5, 2.5, 0]});
        run(&mut s, "select.set", json!({"items": [face]}));
        run(&mut s, "body.rename", json!({"body": "A", "name": "Renamed"}));
        assert_eq!(s.selection, vec![crate::Sel::Face { body: "Renamed".into(), index: 0, point: [2.5, 2.5, 0.0].into() }]);
    }

    #[test]
    fn a_selected_body_that_goes_away_leaves_the_selection() {
        // A stale selection is how a later body taking the name gets deleted: once the body
        // is gone the selection drops it, at the refresh that removed the body.
        let mut s = Session::default();
        two_boxes(&mut s);
        run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "A"}]}));
        run(&mut s, "solid.remove", json!({"bodies": ["A"]}));
        assert!(s.selection.is_empty(), "the gone body must not stay selected: {:?}", s.selection);
    }

    #[test]
    fn select_set_refuses_a_body_name_that_is_not_there() {
        let mut s = Session::default();
        two_boxes(&mut s);
        assert!(s.execute("select.set", &json!({"items": [{"type": "body", "name": "NoSuchBody"}]})).is_err());
        assert!(s.selection.is_empty());
        run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "A"}, {"type": "body", "name": "B"}]}));
        assert_eq!(s.selection.len(), 2);
    }

    /// The viewport asks whether each body is shown several times a frame: a lookup reads the
    /// set of hidden bodies, not the list, and follows every change of the list, one written in
    /// place included.
    #[test]
    fn hidden_body_lookups_do_not_walk_the_hidden_body_list() {
        use crate::occurrences::visibility_work;

        let mut s = Session::default();
        let hide_many = |s: &mut Session, n: usize| {
            s.visibility.hidden_bodies.clear();
            s.visibility.hidden_bodies.extend((0..n).map(|i| format!("Hidden{i}")));
        };
        let walked_by = |s: &Session, name: &str| {
            visibility_work::take();
            let visible = s.body_visible(name);
            (visible, visibility_work::take())
        };
        hide_many(&mut s, 10);
        let (_, few) = walked_by(&s, "Shown");
        hide_many(&mut s, 10_000);
        visibility_work::built_take();
        let (visible, many) = walked_by(&s, "Shown");
        assert!(visible);
        assert!(many <= few, "a lookup walked {many} entries of 10,000 hidden bodies and {few} of 10");
        assert_eq!(visibility_work::built_take(), 10_000, "the hidden bodies are read into the set once");
        for i in 0..300 {
            assert!(walked_by(&s, &format!("Body{i}")) == (true, 0));
        }
        assert_eq!(visibility_work::built_take(), 0, "and not again for the next lookups");
        assert!(!s.body_visible("Hidden5000") && !s.body_visible("Hidden9999"));
        s.visibility.hidden_bodies.retain(|name| name != "Hidden5000");
        assert!(s.body_visible("Hidden5000"), "shown again in place");
        s.visibility.hidden_bodies.push("Shown".into());
        assert!(!s.body_visible("Shown"), "hidden in place");
        s.visibility.hidden_bodies.clear();
        assert!(s.body_visible("Shown") && s.body_visible("Hidden0"), "all shown");
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Peg"}));
        run(&mut s, "browser.visibility", json!({"items": ["Peg"], "visible": false}));
        assert!(!s.body_visible("Peg"));
        run(&mut s, "edit.undo", json!({}));
        assert!(s.body_visible("Peg"), "undo shows it again");
        run(&mut s, "edit.redo", json!({}));
        assert!(!s.body_visible("Peg"), "redo hides it again");
    }

    #[test]
    fn show_all_bodies_clears_stale_hidden_names() {
        for folder in ["bodies", "all"] {
            let mut s = Session::default();
            s.visibility.hidden_bodies.push("Old body name".into());
            run(&mut s, "browser.visibility", json!({"folder": folder, "visible": true}));
            assert!(s.visibility.hidden_bodies.is_empty(), "{folder}");
        }
    }

    #[test]
    fn computed_body_rename_keeps_the_latest_visibility_and_undo_mapping() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Peg"}));
        run(&mut s, "solid.move", json!({"bodies": ["Peg"], "translate": [0, 0, 5]}));
        let mut computed = s.scratch();
        run(&mut computed, "body.rename", json!({"body": "Peg", "name": "Stud"}));
        // The user hides the body while the rename is being evaluated.
        run(&mut s, "browser.visibility", json!({"items": ["Peg"], "visible": false}));
        s.accept_computed(computed).unwrap();
        assert!(!s.body_visible("Stud"));
        assert_eq!(s.visibility.hidden_bodies, ["Stud"]);
        run(&mut s, "edit.undo", json!({}));
        assert!(!s.body_visible("Peg"));
        run(&mut s, "edit.undo", json!({}));
        assert!(s.body_visible("Peg"), "the concurrent hide remains its own undo step");
        run(&mut s, "edit.redo", json!({}));
        assert!(!s.body_visible("Peg"));
        run(&mut s, "edit.redo", json!({}));
        assert!(!s.body_visible("Stud"));
    }

    #[test]
    fn computed_hides_are_kept_through_a_rename_and_in_every_undo_step() {
        // #22153: what a computation hid stays hidden beside what was hidden meanwhile, also
        // when it renamed a body, and undoing any of its steps keeps the hide made meanwhile.
        let boxes = |s: &mut Session| {
            for name in ["Peg", "Master", "Door", "Cabinet"] {
                run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": name}));
            }
        };
        let mut s = Session::default();
        boxes(&mut s);
        run(&mut s, "browser.visibility", json!({"items": ["Peg"], "visible": false}));
        let mut computed = s.scratch();
        run(&mut computed, "body.rename", json!({"body": "Peg", "name": "Stud"}));
        run(&mut computed, "browser.visibility", json!({"items": ["Master"], "visible": false}));
        run(&mut s, "browser.visibility", json!({"items": ["Cabinet"], "visible": false}));
        s.accept_computed(computed).unwrap();
        let shown = |s: &Session, names: &[&str]| names.iter().map(|name| s.body_visible(name)).collect::<Vec<_>>();
        assert_eq!(shown(&s, &["Stud", "Master", "Door", "Cabinet"]), [false, false, true, false], "rename, run hide and hide meanwhile");

        let mut s = Session::default();
        boxes(&mut s);
        let mut computed = s.scratch();
        run(&mut computed, "browser.visibility", json!({"items": ["Master"], "visible": false}));
        run(&mut computed, "browser.visibility", json!({"items": ["Door"], "visible": false}));
        run(&mut s, "browser.visibility", json!({"items": ["Cabinet"], "visible": false}));
        s.accept_computed(computed).unwrap();
        let all = ["Master", "Door", "Cabinet"];
        assert_eq!(shown(&s, &all), [false, false, false]);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(shown(&s, &all), [false, true, false], "undoing the second step keeps the first and the hide meanwhile");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(shown(&s, &all), [true, true, false], "undoing the first step keeps the hide meanwhile");
        run(&mut s, "edit.redo", json!({}));
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(shown(&s, &all), [false, false, false]);
    }

    #[test]
    fn computed_visibility_merges_large_hidden_sets_by_membership() {
        // Ten thousand hidden bodies, a few changed: the result is the live list with them.
        let start: Vec<String> = (0..10_000).map(|i| format!("B{i}")).collect();
        let mut ran = start.clone();
        ran.retain(|b| b != "B5");
        ran.push("New".into());
        let mut live = start.clone();
        live.push("Meanwhile".into());
        crate::merge_hidden(&mut live, &start, &ran);
        assert_eq!(live.len(), 10_001);
        assert!(!live.contains(&"B5".to_string()) && live.contains(&"New".to_string()) && live.contains(&"Meanwhile".to_string()));
        let mut unchanged = live.clone();
        crate::merge_hidden(&mut unchanged, &ran, &ran);
        assert_eq!(unchanged, live, "a computation that hid and showed nothing leaves the list as it is");
    }

    #[test]
    fn body_rename_reusing_a_hidden_name_preserves_visibility_and_history() {
        for computed in [false, true] {
            for hidden in [false, true] {
                let mut s = Session::default();
                two_boxes(&mut s);
                let retired = s.doc.features[0].id;
                run(&mut s, "browser.visibility", json!({"items": ["A"], "visible": false}));
                run(&mut s, "timeline.delete", json!({"feature": retired}));
                if hidden {
                    run(&mut s, "browser.visibility", json!({"items": ["B"], "visible": false}));
                }
                let before = s.visibility.clone();
                assert_eq!(s.body_visible("B"), !hidden);
                if computed {
                    let mut scratch = s.scratch();
                    run(&mut scratch, "body.rename", json!({"body": "B", "name": "A"}));
                    s.accept_computed(scratch).unwrap();
                } else {
                    run(&mut s, "body.rename", json!({"body": "B", "name": "A"}));
                }
                assert_eq!(names(&s), ["A"]);
                assert_eq!(s.body_visible("A"), !hidden, "computed={computed}, hidden={hidden}: rename preserves visibility");
                assert_eq!(s.visibility.hidden_bodies, if hidden { vec!["A"] } else { vec![] });
                run(&mut s, "edit.undo", json!({}));
                assert_eq!(names(&s), ["B"]);
                assert_eq!(s.visibility, before, "undo restores the original hidden names, including the deleted body's");
                assert_eq!(s.body_visible("B"), !hidden, "undo must not transfer the stale hide to B");
                if !hidden {
                    run(&mut s, "edit.undo", json!({}));
                    assert_eq!(names(&s), ["A", "B"]);
                    assert!(!s.body_visible("A") && s.body_visible("B"), "restoring the deleted body restores its own visibility");
                    run(&mut s, "edit.redo", json!({}));
                }
                run(&mut s, "edit.redo", json!({}));
                assert_eq!(s.body_visible("A"), !hidden, "redo preserves visibility");
                let mut saved = (*s.doc).clone();
                saved.visibility = s.visibility.clone();
                let reopened = Session::new(serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap());
                assert_eq!(names(&reopened), ["A"]);
                assert_eq!(reopened.body_visible("A"), !hidden, "reopening preserves visibility");
            }
        }
    }

    #[test]
    fn renamed_body_keeps_its_users() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]}));
        let [a, b] = [names(&s)[0].clone(), names(&s)[1].clone()];
        run(&mut s, "solid.move", json!({"bodies": [b.clone()], "translate": [0, 0, 5]}));
        run(&mut s, "body.rename", json!({"body": b, "name": "Lid"}));
        assert_eq!(names(&s), vec![a.clone(), "Lid".to_string()]);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "the move still finds its body");
        // Duplicate names and unknown bodies are refused; undo restores the old name.
        assert!(s.execute("body.rename", &json!({"body": "Lid", "name": a})).is_err());
        assert!(s.execute("body.rename", &json!({"body": "Nope", "name": "X"})).is_err());
        assert!(s.execute("body.rename", &json!({"body": "Lid", "name": " "})).is_err());
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(names(&s)[1], b);
    }

    /// #31602: a body renamed in the window of the feature that makes it (its redefinition)
    /// keeps the sketch drawn on its face, as `body.rename` does, and the undo is one step.
    #[test]
    fn a_body_renamed_in_its_feature_keeps_the_sketch_on_its_face() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 5, "name": "Pad"}));
        assert_eq!(names(&s), ["Body1"]);
        run(&mut s, "sketch.create", json!({"plane": {"face": [10, 5, 5]}, "name": "Top"}));
        run(&mut s, "sketch.line", json!({"points": [[2, 2], [8, 2]]}));
        run(&mut s, "sketch.finish", json!({}));
        let undo = s.undo.len();
        let params = json!({"sketch": "Base", "distance": 5, "body_name": "Plate"});
        run(&mut s, "timeline.redefine", json!({"feature": "Pad", "command": "solid.extrude", "params": params}));
        assert_eq!(names(&s), ["Plate"]);
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(names(&s), ["Body1"]);
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        // A long name of four-byte characters renames the body and the sketch's face as well.
        let long = "\u{1F600}".repeat(126);
        let params = json!({"sketch": "Base", "distance": 5, "body_name": long});
        run(&mut s, "timeline.redefine", json!({"feature": "Pad", "command": "solid.extrude", "params": params}));
        assert_eq!(names(&s), [long]);
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
    }

    /// #12341: `bodies` renames a selection with one name, numbering the bodies after the first
    /// as the app numbers a STEP file's same-named solids. A numbered name another body has is
    /// skipped, the bodies' users follow them, and it is one undo step.
    #[test]
    fn several_bodies_rename_to_one_name_numbered_after_the_first() {
        let mut s = Session::default();
        for (i, n) in ["A", "B", "C", "Red (2)"].iter().enumerate() {
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [10 * i, 0, 0], "body_name": n}));
        }
        run(&mut s, "solid.move", json!({"bodies": ["C"], "translate": [0, 0, 5]}));
        let undo = s.undo.len();
        let r = run(&mut s, "body.rename", json!({"bodies": ["A", "B", "C"], "name": " Red "}));
        // `Red (2)` belongs to the fourth body, so B takes `Red (3)` and C `Red (4)`.
        assert_eq!(names(&s), ["Red", "Red (3)", "Red (4)", "Red (2)"]);
        assert_eq!(r["body"], "A");
        assert_eq!(r["name"], "Red");
        assert_eq!(r["renamed"], json!([{"body": "A", "name": "Red"}, {"body": "B", "name": "Red (3)"}, {"body": "C", "name": "Red (4)"}]), "{r}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "the move still finds its body");
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(names(&s), ["A", "B", "C", "Red (2)"]);

        // A body keeps its own name when that is the one it would get, and a body listed twice is
        // renamed once. The listed bodies' current names are free to take: `B` names C below.
        run(&mut s, "body.rename", json!({"bodies": ["A", "A", "B"], "name": "A"}));
        assert_eq!(names(&s), ["A", "A (2)", "C", "Red (2)"]);
        run(&mut s, "body.rename", json!({"bodies": ["C", "A (2)"], "name": "B"}));
        assert_eq!(names(&s), ["A", "B (2)", "B", "Red (2)"]);

        // Refused, with every body left as it was: an unknown body, both `body` and `bodies`, an
        // empty list, a list with a number in it, and a name too long once numbered.
        let before = names(&s);
        for p in [
            json!({"bodies": ["A", "Nope"], "name": "X"}),
            json!({"body": "A", "bodies": ["B"], "name": "X"}),
            json!({"bodies": [], "name": "X"}),
            json!({"bodies": ["A", 5], "name": "X"}),
            json!({"bodies": ["A", "B"], "name": "x".repeat(126)}),
        ] {
            assert!(s.execute("body.rename", &p).is_err(), "{p}");
            assert_eq!(names(&s), before, "{p} changed nothing");
        }
    }

    /// #12341, as reported: one extrude of three circles makes three bodies of one feature. All
    /// three take the new name, numbered, and the selection and a hidden body follow them, as
    /// they follow one renamed body (#9737). A refused rename leaves the selection as it was.
    #[test]
    fn the_bodies_of_one_feature_rename_together_and_the_selection_follows() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        for x in [0, 30, 60] {
            run(&mut s, "sketch.circle.center", json!({"center": [x, 0], "radius": 5}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new_body"}));
        let made = names(&s);
        assert_eq!(made.len(), 3, "{made:?}");
        let items: Vec<Value> = made.iter().map(|n| json!({"type": "body", "name": n})).collect();
        run(&mut s, "select.set", json!({"items": items}));
        run(&mut s, "browser.visibility", json!({"items": [made[1].clone()], "visible": false}));
        assert_eq!(s.visibility.hidden_bodies, [made[1].clone()]);
        run(&mut s, "body.rename", json!({"bodies": made, "name": "Test"}));
        assert_eq!(names(&s), ["Test", "Test (2)", "Test (3)"]);
        let selected: Vec<_> = s.selection.iter().filter_map(|x| x.body_name()).collect();
        assert_eq!(selected, ["Test", "Test (2)", "Test (3)"], "the selection follows every renamed body");
        assert_eq!(s.visibility.hidden_bodies, ["Test (2)"], "the hidden body stays hidden under its new name");
        // Undo and redo evaluate the design again: the names are the feature's stored names, and
        // the hide follows them both ways.
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(names(&s), made);
        assert_eq!(s.visibility.hidden_bodies, [made[1].clone()]);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(names(&s), ["Test", "Test (2)", "Test (3)"]);
        assert_eq!(s.visibility.hidden_bodies, ["Test (2)"]);
        let items: Vec<Value> = names(&s).iter().map(|n| json!({"type": "body", "name": n})).collect();
        run(&mut s, "select.set", json!({"items": items}));
        // A refusal after the first rename leaves names and selection as they were.
        let selection = s.selection.clone();
        assert!(s.execute("body.rename", &json!({"bodies": ["Test", "Test (2)"], "name": "y".repeat(126)})).is_err());
        assert_eq!(names(&s), ["Test", "Test (2)", "Test (3)"]);
        assert_eq!(s.selection, selection);
    }

    /// #10123: renaming a piece cut off a frame member must land on that piece after a rebuild,
    /// not on the first line's member. The repro is the issue's, verbatim.
    #[test]
    fn renaming_a_cut_off_frame_piece_lands_on_that_piece_after_rebuild() {
        let dir = std::env::temp_dir().join(format!("sc-10123-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let saved = dir.join("rename_repro.sc");
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "in"}));
        run(
            &mut s,
            "timeline.add",
            json!({"feature": {
                "id": 1, "name": "Lines", "type": "sketch", "suppressed": false,
                "plane": {"name": "XY", "type": "origin"},
                "sketch": {
                    "constraints": [{"id": "k1", "p": 0, "q": 1, "type": "coincident"}],
                    "counters": {"k": 1, "l": 2},
                    "curves": [
                        {"a": 1, "b": 2, "construction": false, "id": "l1", "type": "line"},
                        {"a": 3, "b": 4, "construction": false, "id": "l2", "type": "line"}
                    ],
                    "points": [
                        {"fixed": true, "id": "origin", "pos": [0.0, 0.0]},
                        {"fixed": false, "id": "l1.start", "pos": [0.0, 0.0]},
                        {"fixed": false, "id": "l1.end", "pos": [100.0, 0.0]},
                        {"fixed": false, "id": "l2.start", "pos": [0.0, 50.0]},
                        {"fixed": false, "id": "l2.end", "pos": [100.0, 50.0]}
                    ]
                }
            }}),
        );
        run(
            &mut s,
            "timeline.add",
            json!({"feature": {
                "id": 2, "name": "Members", "type": "frame_member", "suppressed": false,
                "body_names": ["A", "B"], "names": {"l1": "A", "l2": "B"}, "param_names": ["d1"],
                "path_sketch": 1,
                "profile": {"profile": {"diameter": "10 mm", "kind": "round_bar"}, "source": "library"}
            }}),
        );
        run(
            &mut s,
            "timeline.add",
            json!({"feature": {
                "id": 3, "name": "Cutter", "type": "box", "suppressed": false,
                "body_names": ["Cutter"], "corner": [45.0, 40.0, -10.0],
                "height": "20 mm", "length": "10 mm", "width": "20 mm",
                "operation": "new_body", "param_names": ["d2", "d3", "d4"]
            }}),
        );
        run(
            &mut s,
            "timeline.add",
            json!({"feature": {
                "id": 4, "name": "Cut B", "type": "combine", "suppressed": false,
                "operation": "cut", "target": "B", "tools": ["Cutter"], "keep_tools": true
            }}),
        );
        let sorted = |v: Vec<String>| {
            let mut v = v;
            v.sort();
            v
        };
        assert_eq!(sorted(names(&s)), ["A", "B", "B (1)", "Cutter"]);
        run(&mut s, "body.rename", json!({"body": "B (1)", "name": "B2"}));
        assert_eq!(sorted(names(&s)), ["A", "B", "B2", "Cutter"]);
        // The new name is the cut's second piece's, stored by the cut, not in the members' slots.
        let stored = |id: u64| s.doc.features.iter().find(|f| f.id == id).map(|f| f.body_names.clone()).unwrap_or_default();
        assert!(!stored(2).contains(&"B2".to_string()), "members: {:?}", stored(2));
        assert_eq!(stored(4), ["B2"], "the cut stores its piece's name");
        run(&mut s, "file.save_as", json!({"path": saved.to_string_lossy()}));
        let mut reopened = Session::default();
        run(&mut reopened, "doc.open", json!({"path": saved.to_string_lossy()}));
        assert_eq!(sorted(names(&reopened)), ["A", "B", "B2", "Cutter"], "the rename must not move to member A on rebuild");
        // `solidcraft-cli eval` of the saved file rebuilds it from its features alone, with no
        // saved model to take the names from (#10438).
        let rebuilt = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(sorted(names(&rebuilt)), ["A", "B", "B2", "Cutter"], "a rebuild from the features alone keeps the rename too");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The bodies Remove feature `remove` removes.
    fn removed_by(s: &Session, remove: &str) -> Vec<String> {
        match &s.doc.find_feature(remove).unwrap().kind {
            solidcraft_doc::FeatureKind::Remove { bodies, .. } => bodies.iter().map(|b| b.0.clone()).collect(),
            other => panic!("{remove} is not a Remove feature: {other:?}"),
        }
    }

    #[test]
    fn rename_body_cannot_turn_a_combine_tool_into_its_target() {
        let mut s = Session::default();
        for x in [0, 5] {
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new"}));
        }
        run(&mut s, "solid.combine", json!({"target": "Body1", "tools": ["Body2"], "operation": "join", "name": "JoinBoxes"}));
        assert_eq!(names(&s), ["Body1"]);
        let before = serde_json::to_value(&*s.doc).unwrap();
        for params in [json!({"body": "Body1", "name": "Body2"}), json!({"bodies": ["Body1"], "name": "Body2"})] {
            let error = s.execute("body.rename", &params).unwrap_err().to_string();
            assert!(error.contains("JoinBoxes") && error.contains("Body2"), "{error}");
            assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
            assert_eq!(names(&s), ["Body1"]);
        }
        run(&mut s, "body.rename", json!({"body": "Body1", "name": "Joined"}));
        assert_eq!(names(&s), ["Joined"]);
    }

    /// The same Combine with one more tool, picked by its feature, and after a sketch that projects
    /// target and tool: the tool was built and used up, not left out of the model, so the Combine
    /// still says why, in both forms (#41557).
    #[test]
    fn rename_body_to_a_used_up_tool_names_the_combine_also_beside_other_uses() {
        for sketched in [false, true] {
            let mut s = Session::default();
            for (name, x) in [("One", 0), ("Two", 5), ("Three", 10)] {
                run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new", "name": name}));
            }
            let mut combine = json!({"target": "Body1", "tools": ["Body2"], "operation": "join", "name": "JoinBoxes"});
            if sketched {
                run(&mut s, "sketch.create", json!({"plane": "XY"}));
                run(&mut s, "sketch.project", json!({"refs": [{"body": "Body1"}, {"body": "Body2"}]}));
                run(&mut s, "sketch.finish", json!({}));
            } else {
                combine["tool_features"] = json!(["Three"]);
            }
            run(&mut s, "solid.combine", combine);
            let before = serde_json::to_value(&*s.doc).unwrap();
            for params in [json!({"body": "Body1", "name": "Body2"}), json!({"bodies": ["Body1"], "name": "Body2"})] {
                let error = s.execute("body.rename", &params).unwrap_err().to_string();
                assert!(error.contains("would be both target and tool of Combine feature `JoinBoxes`"), "{error}");
                assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
            }
        }
    }

    /// A body takes the name of a body a Remove feature removed (#28147): the removed body moves
    /// to a free numbered name and the Remove follows it, so it still removes that body and not
    /// the renamed one (#6042), now and after a rebuild from the saved design.
    #[test]
    fn renaming_a_body_to_a_removed_name_moves_the_removed_body_aside() {
        for removed_name in ["Base", "Body1"] {
            for remove_first in [false, true] {
                let mut s = Session::default();
                let plate = json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"});
                if !remove_first {
                    run(&mut s, "solid.box", plate.clone());
                }
                let mut cube = json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "operation": "new"});
                if removed_name == "Base" {
                    cube["body_name"] = json!(removed_name);
                }
                run(&mut s, "solid.box", cube);
                run(&mut s, "solid.remove", json!({"bodies": [removed_name], "name": "RemoveCube"}));
                if remove_first {
                    run(&mut s, "solid.box", plate);
                }
                assert_eq!(names(&s), ["Plate"]);
                let before = serde_json::to_value(&*s.doc).unwrap();

                let renamed = run(&mut s, "body.rename", json!({"body": "Plate", "name": removed_name}));
                assert_eq!(renamed["name"], removed_name, "{renamed}");
                assert_eq!(names(&s), [removed_name]);
                assert_eq!(removed_by(&s, "RemoveCube"), [format!("{removed_name} (2)")]);
                assert!(s.model.results.iter().all(|r| r.error.is_none()));
                let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
                assert!((volume - 12000.0).abs() < 1e-6, "the plate stays and the cube is still removed: {volume}");

                // One undo step puts both names back.
                run(&mut s, "edit.undo", json!({}));
                assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
                assert_eq!(names(&s), ["Plate"]);
                run(&mut s, "edit.redo", json!({}));
                assert_eq!(names(&s), [removed_name]);

                let mut fresh = Session::new(serde_json::from_value(serde_json::to_value(&*s.doc).unwrap()).unwrap());
                fresh.refresh();
                assert_eq!(names(&fresh), [removed_name]);
                assert!(fresh.model.results.iter().all(|r| r.error.is_none()));
                let volume = run(&mut fresh, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
                assert!((volume - 12000.0).abs() < 1e-6, "after a rebuild too: {volume}");
            }
        }
    }

    /// Bodies A, B and D as separate boxes, D made last or before the others; A and B overlap and
    /// the Combine `JoinB` joins B into A, which leaves A (1,530 mm³) and D (1,000 mm³).
    fn joined_with_a_body_beside(d_first: bool) -> Session {
        let mut s = Session::default();
        let d = json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "operation": "new", "body_name": "D", "name": "BoxD"});
        if d_first {
            run(&mut s, "solid.box", d.clone());
        }
        for (name, x) in [("A", 0.0), ("B", 5.3)] {
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new", "body_name": name}));
        }
        if !d_first {
            run(&mut s, "solid.box", d);
        }
        run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join", "name": "JoinB"}));
        s
    }

    fn volume_of(s: &mut Session, body: &str) -> f64 {
        run(s, "inspect.measure", json!({"bodies": [body]}))["total"]["volume_mm3"].as_f64().unwrap()
    }

    /// The target and tools of Combine feature `combine`.
    fn combined_by(s: &Session, combine: &str) -> (String, Vec<String>) {
        match &s.doc.find_feature(combine).unwrap().kind {
            solidcraft_doc::FeatureKind::Combine { target, tools, .. } => (target.0.clone(), tools.iter().map(|b| b.0.clone()).collect()),
            other => panic!("{combine} is not a Combine feature: {other:?}"),
        }
    }

    /// A body takes the name of a body a Combine used up (#40532): it came out as `Body1`, since
    /// the used-up body still had the name where both are built. That body moves to a free numbered
    /// name and the Combine follows it, now and after a rebuild from the saved design.
    #[test]
    fn renaming_a_body_to_a_used_up_name_moves_the_used_up_body_aside() {
        for d_first in [false, true] {
            for params in [json!({"body": "D", "name": "B"}), json!({"bodies": ["D"], "name": "B"})] {
                let mut s = joined_with_a_body_beside(d_first);
                let before = serde_json::to_value(&*s.doc).unwrap();
                run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "D"}]}));

                let renamed = run(&mut s, "body.rename", params);
                assert_eq!(renamed["name"], "B", "{renamed}");
                assert_eq!(s.selection, vec![crate::Sel::Body { name: "B".into() }]);
                let check = |s: &mut Session| {
                    let mut found = names(s);
                    found.sort();
                    assert_eq!(found, ["A", "B"]);
                    assert_eq!(combined_by(s, "JoinB"), ("A".to_string(), vec!["B (2)".to_string()]));
                    assert!(s.model.results.iter().all(|r| r.error.is_none()));
                    // 10 x 10 x 15.3 for the joined pair, 10 x 10 x 10 for the box.
                    for (body, expected) in [("A", 1530.0), ("B", 1000.0)] {
                        let volume = volume_of(s, body);
                        assert!((volume - expected).abs() < 1e-6, "{body}: {volume} against {expected}");
                    }
                };
                check(&mut s);

                // One undo step puts both names back.
                run(&mut s, "edit.undo", json!({}));
                assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
                run(&mut s, "edit.redo", json!({}));
                check(&mut s);

                let mut fresh = Session::new(serde_json::from_value(serde_json::to_value(&*s.doc).unwrap()).unwrap());
                fresh.refresh();
                check(&mut fresh);
            }
        }
    }

    /// A body made after the Combine never meets the used-up body, so it takes the name and
    /// nothing moves.
    #[test]
    fn renaming_a_later_body_to_a_used_up_name_leaves_the_used_up_body() {
        let mut s = joined_with_a_body_beside(false);
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [80, 0, 0], "operation": "new", "body_name": "Late"}));
        run(&mut s, "body.rename", json!({"body": "Late", "name": "B"}));
        assert_eq!(names(&s), ["A", "D", "B"]);
        assert_eq!(combined_by(&s, "JoinB").1, ["B"]);
        s.refresh();
        assert_eq!(names(&s), ["A", "D", "B"]);
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        assert!((volume_of(&mut s, "A") - 1530.0).abs() < 1e-6);
    }

    /// The Combine's own target and another body renamed together: the used-up body moves aside for
    /// the other one, and neither takes the name it moved to, so the Combine keeps two bodies.
    #[test]
    fn renaming_the_joined_body_and_another_to_a_used_up_name_keeps_the_combine() {
        for (bodies, joined, other) in [(["D", "A"], "B (3)", "B"), (["A", "D"], "B", "B (3)")] {
            let mut s = joined_with_a_body_beside(false);
            run(&mut s, "body.rename", json!({"bodies": bodies, "name": "B"}));
            assert_eq!(names(&s), [joined, other]);
            assert_eq!(combined_by(&s, "JoinB"), (joined.to_string(), vec!["B (2)".to_string()]));
            assert!(s.model.results.iter().all(|r| r.error.is_none()));
            assert!((volume_of(&mut s, joined) - 1530.0).abs() < 1e-6);
            assert!((volume_of(&mut s, other) - 1000.0).abs() < 1e-6);
        }
    }

    /// With the history marker before the bodies of the Combine, the used-up body moves aside too,
    /// and the marker, the selection and the later features stay as they were.
    #[test]
    fn renaming_a_body_to_a_name_used_up_past_the_marker_moves_the_used_up_body_aside() {
        for params in [json!({"body": "D", "name": "B"}), json!({"bodies": ["D"], "name": "B"})] {
            let mut s = joined_with_a_body_beside(true);
            run(&mut s, "timeline.rollback", json!({"position": 1}));
            assert_eq!(names(&s), ["D"]);
            run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "D"}]}));
            run(&mut s, "body.rename", params);
            assert_eq!(s.doc.marker, Some(1));
            assert_eq!(names(&s), ["B"]);
            assert_eq!(s.selection, vec![crate::Sel::Body { name: "B".into() }]);
            run(&mut s, "timeline.rollback", json!({"position": "end"}));
            assert_eq!(names(&s), ["B", "A"]);
            assert_eq!(combined_by(&s, "JoinB").1, ["B (2)"]);
            assert!(s.model.results.iter().all(|r| r.error.is_none()));
            assert!((volume_of(&mut s, "A") - 1530.0).abs() < 1e-6);
            assert!((volume_of(&mut s, "B") - 1000.0).abs() < 1e-6);
        }
    }

    /// With a suppressed feature the used-up body can't move aside: another body could have either
    /// name where no result shows it. The rename says so and changes nothing; a list takes the next
    /// free number.
    #[test]
    fn renaming_a_body_to_a_used_up_name_that_cannot_move_is_refused() {
        let mut s = joined_with_a_body_beside(false);
        run(
            &mut s,
            "solid.box",
            json!({"length": 5, "width": 5, "height": 5, "corner": [80, 0, 0], "operation": "new", "body_name": "Off", "name": "BoxOff"}),
        );
        run(&mut s, "timeline.suppress", json!({"features": ["BoxOff"], "suppressed": true}));
        let before = serde_json::to_value(&*s.doc).unwrap();
        let error = s.execute("body.rename", &json!({"body": "D", "name": "B"})).unwrap_err().to_string();
        assert!(error.contains("`B`") && error.contains("JoinB"), "{error}");
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
        assert_eq!(names(&s), ["A", "D"]);

        run(&mut s, "body.rename", json!({"bodies": ["D"], "name": "B"}));
        assert_eq!(names(&s), ["A", "B (2)"]);
        assert_eq!(combined_by(&s, "JoinB").1, ["B"]);
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
    }

    /// Boxes `A` and `peg`, 20 x 12 x 8 each, that overlap by 8, made in the order `made`.
    fn overlapping_a_and_peg(made: [&str; 2]) -> Session {
        let mut s = Session::default();
        for name in made {
            let x = if name == "A" { 0 } else { 12 };
            run(
                &mut s,
                "solid.box",
                json!({"length": 20, "width": 12, "height": 8, "corner": [x, 0, 0], "operation": "new", "body_name": name, "name": format!("Box{name}")}),
            );
        }
        s
    }

    fn suppress_peg(s: &mut Session, suppressed: bool) {
        run(s, "timeline.suppress", json!({"features": ["Boxpeg"], "suppressed": suppressed}));
    }

    fn sorted_volumes(s: &mut Session) -> Vec<f64> {
        let measured = run(s, "inspect.measure", json!({}));
        let mut volumes: Vec<f64> = measured["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
        volumes.sort_by(f64::total_cmp);
        volumes
    }

    /// One feature uses `A` and `peg`, whose box is suppressed (#41557). With A renamed to `peg` it used
    /// one name twice: a join left no body at all, a cut with both as tools lost one cut, each without a
    /// message. The rename names the feature and changes nothing; a list takes the next free number.
    /// Either way the design is whole once `peg` is back. So it is where the name is given: the body made
    /// first keeps it then, and the other is picked by the feature that makes it.
    #[test]
    fn renaming_a_body_to_the_name_of_a_suppressed_body_used_with_it_is_refused() {
        let join = json!({"length": 8, "width": 6, "height": 8, "corner": [10, 3, 6], "operation": "join", "name": "Both"});
        let with = |more: Value| {
            let mut p = join.clone();
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            p
        };
        // 2 x 1,920, less the 768 both hold, and 6 of the third box's 8 above them: 3,360.
        // With each: the body that, made first, lets A have the name.
        for (command, params, given, expected) in [
            ("solid.box", with(json!({"targets": ["A", "peg"]})), vec![], vec![3360.0]),
            ("solid.box", with(json!({"targets": ["peg"], "target_features": ["BoxA"]})), vec!["peg"], vec![3360.0]),
            ("solid.box", with(json!({"targets": ["A"], "target_features": ["Boxpeg"]})), vec!["A"], vec![3360.0]),
            ("solid.box", with(json!({"target_features": ["BoxA", "Boxpeg"]})), vec!["A", "peg"], vec![3360.0]),
            // Picked by the feature that makes A 2 longer, inside `peg`, and finds it by its name.
            ("solid.box", with(json!({"targets": ["peg"], "target_features": ["GrowA"]})), vec![], vec![3360.0]),
            ("solid.box", with(json!({"target_features": ["GrowA", "Boxpeg"]})), vec!["A"], vec![3360.0]),
            // One less the 768 both hold.
            (
                "solid.combine",
                json!({"target": "peg", "tool_features": ["BoxA"], "operation": "cut", "keep_tools": true, "name": "Both"}),
                vec!["peg"],
                vec![1152.0, 1920.0],
            ),
            (
                "solid.combine",
                json!({"target": "A", "tool_features": ["Boxpeg"], "operation": "cut", "keep_tools": true, "name": "Both"}),
                vec!["A"],
                vec![1152.0, 1920.0],
            ),
            // The upper 4 of both, 32 x 12 x 4, cut from a 40 x 12 x 8 block: 3,840 - 1,536.
            (
                "solid.combine",
                json!({"target": "Block", "tools": ["A", "peg"], "operation": "cut", "keep_tools": true, "name": "Both"}),
                vec![],
                vec![1920.0, 1920.0, 2304.0],
            ),
        ] {
            for (list, made) in [(false, ["A", "peg"]), (true, ["A", "peg"]), (false, ["peg", "A"]), (true, ["peg", "A"])] {
                let mut s = overlapping_a_and_peg(made);
                if params["target_features"][0] == "GrowA" {
                    run(
                        &mut s,
                        "solid.box",
                        json!({"length": 4, "width": 12, "height": 8, "corner": [18, 0, 0], "operation": "join", "targets": ["A"], "name": "GrowA"}),
                    );
                }
                if params["target"] == "Block" {
                    run(
                        &mut s,
                        "solid.box",
                        json!({"length": 40, "width": 12, "height": 8, "corner": [0, 0, 4], "operation": "new", "body_name": "Block"}),
                    );
                }
                run(&mut s, command, params.clone());
                let whole = |s: &mut Session| {
                    let volumes = sorted_volumes(s);
                    assert_eq!(volumes.len(), expected.len(), "{params}: {volumes:?}");
                    assert!(volumes.iter().zip(&expected).all(|(a, b)| (a - b).abs() < 1e-6), "{params}: {volumes:?}");
                };
                whole(&mut s);
                suppress_peg(&mut s, true);
                let before = serde_json::to_value(&*s.doc).unwrap();
                let rename = if list { json!({"bodies": ["A"], "name": "peg"}) } else { json!({"body": "A", "name": "peg"}) };
                let is_given = given.contains(&made[0]);
                if list || is_given {
                    let renamed = run(&mut s, "body.rename", rename);
                    let name = if is_given { "peg" } else { "peg (2)" };
                    assert_eq!(renamed["name"], name, "{params} {made:?}: {renamed}");
                    assert!(names(&s).iter().any(|n| n == name), "{params} {made:?}: {:?}", names(&s));
                } else {
                    let error = s.execute("body.rename", &rename).unwrap_err().to_string();
                    assert!(error.contains("`Both`") && error.contains("`A`") && error.contains("`peg`"), "{params} {made:?}: {error}");
                    assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
                }
                suppress_peg(&mut s, false);
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{params} {made:?}");
                whole(&mut s);
            }
        }
    }

    /// The same for a sketch that projects both bodies, by name or by the feature that makes one: each
    /// keeps its own outline, A from x = 0 to 20 and `peg` from 12 to 32, also once `peg` is back. A has
    /// the name where the body made later is picked by its feature.
    #[test]
    fn renaming_a_body_to_the_name_of_a_suppressed_body_projected_with_it_is_refused() {
        use std::collections::BTreeSet;
        for (refs, named, made, given) in [
            (json!([{"body": "A"}, {"body": "peg"}]), vec!["peg", "peg (2)"], ["A", "peg"], false),
            (json!([{"feature": "BoxA"}, {"body": "peg"}]), vec!["peg"], ["A", "peg"], false),
            (json!([{"feature": "BoxA"}, {"body": "peg"}]), vec!["peg"], ["peg", "A"], true),
            (json!([{"body": "A"}, {"feature": "Boxpeg"}]), vec!["peg (2)"], ["peg", "A"], false),
            (json!([{"body": "A"}, {"feature": "Boxpeg"}]), vec!["peg"], ["A", "peg"], true),
        ] {
            let mut s = overlapping_a_and_peg(made);
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outlines"}));
            run(&mut s, "sketch.project", json!({"refs": refs}));
            run(&mut s, "sketch.finish", json!({}));
            let sides = |s: &Session| -> Vec<BTreeSet<i64>> {
                let state = s.model.state();
                let sketch = &state.sketch(s.doc.find_feature("Outlines").unwrap().id).unwrap().sketch;
                let xs = |link: &solidcraft_sketch::Link| {
                    assert!(!link.lost, "{refs}: {link:?}");
                    sketch.link_points(&link.id).into_iter().map(|i| sketch.points[i].pos.x.round() as i64).collect()
                };
                sketch.links.iter().map(xs).collect()
            };
            let both = [BTreeSet::from([0, 20]), BTreeSet::from([12, 32])];
            assert_eq!(sides(&s), both, "{refs}");
            suppress_peg(&mut s, true);
            let before = serde_json::to_value(&*s.doc).unwrap();
            if !given {
                let error = s.execute("body.rename", &json!({"body": "A", "name": "peg"})).unwrap_err().to_string();
                assert!(error.contains("`Outlines`"), "{refs}: {error}");
                assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before, "{refs}");
            }
            let renamed = run(&mut s, "body.rename", json!({"bodies": ["A"], "name": "peg"}));
            assert_eq!(renamed["name"], if given { "peg" } else { "peg (2)" }, "{refs}: {renamed}");
            let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &s.doc.find_feature("Outlines").unwrap().kind else { panic!("a sketch") };
            assert_eq!(sketch.linked_bodies().into_iter().collect::<BTreeSet<_>>(), named.into_iter().collect(), "{refs}");
            suppress_peg(&mut s, false);
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{refs}");
            assert_eq!(sides(&s), both, "{refs}");
        }
    }

    /// The name of a suppressed body stays free for a body that no feature uses together with it, alone
    /// and in a list, where only the joined body takes the next number.
    #[test]
    fn renaming_a_body_to_the_name_of_a_suppressed_body_nothing_uses_with_it_is_accepted() {
        for (params, expected) in [
            (json!({"body": "D", "name": "peg"}), ["A", "peg"]),
            (json!({"bodies": ["D"], "name": "peg"}), ["A", "peg"]),
            (json!({"bodies": ["A", "D"], "name": "peg"}), ["peg (2)", "peg"]),
        ] {
            let mut s = overlapping_a_and_peg(["A", "peg"]);
            run(
                &mut s,
                "solid.box",
                json!({"length": 8, "width": 6, "height": 8, "corner": [10, 3, 6], "operation": "join", "targets": ["A", "peg"], "name": "Both"}),
            );
            suppress_peg(&mut s, true);
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "operation": "new", "body_name": "D"}));
            run(&mut s, "body.rename", params);
            assert_eq!(names(&s), expected);
            assert!((volume_of(&mut s, "peg") - 1000.0).abs() < 1e-6);
        }
    }

    /// A body picked by a feature the history marker leaves out: `ChangeA`, which makes A 2 longer,
    /// moves it by nothing, or moves by nothing what another such Move moved, is picked by the join,
    /// whose other target `peg` isn't built yet either (#41557). The two are 32 x 12 x 8 and the join's
    /// own box adds 8 x 12 x 6 on top: 3,648.
    #[test]
    fn renaming_a_body_to_the_name_of_a_body_past_the_marker_used_with_it_is_refused() {
        let grow = json!({"length": 4, "width": 12, "height": 8, "corner": [18, 0, 0], "operation": "join", "targets": ["A"], "name": "ChangeA"});
        let still = json!({"bodies": ["A"], "translate": [0, 0, 0], "name": "ChangeA"});
        let again = json!({"body_features": ["StillA"], "translate": [0, 0, 0], "name": "ChangeA"});
        for (command, change) in [("solid.box", grow), ("solid.move", still), ("solid.move", again)] {
            let mut s = overlapping_a_and_peg(["A", "peg"]);
            if change["body_features"].is_array() {
                run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [0, 0, 0], "name": "StillA"}));
            }
            run(&mut s, command, change);
            run(
                &mut s,
                "solid.box",
                json!({"length": 8, "width": 12, "height": 8, "corner": [10, 0, 6], "operation": "join", "targets": ["peg"], "target_features": ["ChangeA"], "name": "Both"}),
            );
            let whole = |s: &mut Session| {
                let volumes = sorted_volumes(s);
                assert!(volumes.len() == 1 && (volumes[0] - 3648.0).abs() < 1e-6, "{command}: {volumes:?}");
            };
            whole(&mut s);
            run(&mut s, "timeline.rollback", json!({"position": 1}));
            assert_eq!(names(&s), ["A"]);
            let error = s.execute("body.rename", &json!({"body": "A", "name": "peg"})).unwrap_err().to_string();
            assert!(error.contains("`Both`"), "{command}: {error}");
            run(&mut s, "body.rename", json!({"bodies": ["A"], "name": "peg"}));
            assert_eq!(names(&s), ["peg (2)"], "{command}");
            run(&mut s, "timeline.rollback", json!({"position": "end"}));
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{command}");
            whole(&mut s);
        }
    }

    /// `D` is made after a Combine joined `peg` to A and used it up, and one sketch projects D and what
    /// that Combine made. The two were never there together, so D can have the name (#41557).
    #[test]
    fn renaming_a_body_to_a_name_used_up_before_it_was_made_is_accepted() {
        for tools in [json!({"tools": ["peg"]}), json!({"tool_features": ["Boxpeg"]})] {
            for rename in [json!({"body": "D", "name": "peg"}), json!({"bodies": ["D"], "name": "peg"})] {
                let mut s = overlapping_a_and_peg(["A", "peg"]);
                let mut combine = json!({"target": "A", "operation": "join", "name": "Joined"});
                combine.as_object_mut().unwrap().extend(tools.as_object().unwrap().clone());
                run(&mut s, "solid.combine", combine);
                run(
                    &mut s,
                    "solid.box",
                    json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "operation": "new", "body_name": "D"}),
                );
                run(&mut s, "sketch.create", json!({"plane": "XY"}));
                run(&mut s, "sketch.project", json!({"refs": [{"body": "D"}, {"feature": "Joined"}]}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "body.rename", rename);
                assert_eq!(names(&s), ["A", "peg"], "{tools}");
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{tools}");
                assert!((volume_of(&mut s, "peg") - 1000.0).abs() < 1e-6, "{tools}");
            }
        }
    }

    /// A Combine joined `peg`, picked by its feature, to A and used it up. Made before A, `peg` would keep
    /// the name and be target and tool: refused, or the next number in a list. Made after, A can have it.
    #[test]
    fn renaming_a_combine_target_to_a_used_up_tool_picked_by_feature_keeps_both() {
        for made in [["peg", "A"], ["A", "peg"]] {
            for list in [false, true] {
                let mut s = overlapping_a_and_peg(made);
                run(&mut s, "solid.combine", json!({"target": "A", "tool_features": ["Boxpeg"], "operation": "join", "name": "Both"}));
                assert_eq!(names(&s), ["A"]);
                let rename = if list { json!({"bodies": ["A"], "name": "peg"}) } else { json!({"body": "A", "name": "peg"}) };
                if made[0] == "peg" && !list {
                    let error = s.execute("body.rename", &rename).unwrap_err().to_string();
                    assert!(error.contains("`Both`") && error.contains("used up"), "{error}");
                } else {
                    let renamed = run(&mut s, "body.rename", rename);
                    assert_eq!(renamed["name"], if made[0] == "A" { "peg" } else { "peg (2)" }, "{made:?}: {renamed}");
                }
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{made:?} {list}");
                let volumes = sorted_volumes(&mut s);
                assert!(volumes.len() == 1 && (volumes[0] - 3072.0).abs() < 1e-6, "{made:?} {list}: {volumes:?}");
            }
        }
    }

    /// #28147 as users meet it: a body is split, one piece removed, and the kept piece takes the
    /// removed piece's name, the body's own.
    #[test]
    fn the_kept_piece_of_a_split_takes_the_removed_pieces_name() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 20, "corner": [0, 0, -5], "body_name": "Shaft"}));
        run(&mut s, "solid.split_body", json!({"body": "Shaft", "plane": "XY"}));
        assert_eq!(names(&s), ["Shaft", "Shaft (1)"]);
        let kept = run(&mut s, "inspect.measure", json!({"bodies": ["Shaft (1)"]}))["total"]["volume_mm3"].as_f64().unwrap();
        run(&mut s, "solid.remove", json!({"bodies": ["Shaft"], "name": "RemoveShaft"}));

        run(&mut s, "body.rename", json!({"body": "Shaft (1)", "name": "Shaft"}));
        assert_eq!(names(&s), ["Shaft"]);
        assert_eq!(removed_by(&s, "RemoveShaft"), ["Shaft (2)"]);
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - kept).abs() < 1e-6, "the kept piece stays: {volume} against {kept}");

        let mut fresh = Session::new(serde_json::from_value(serde_json::to_value(&*s.doc).unwrap()).unwrap());
        fresh.refresh();
        assert_eq!(names(&fresh), ["Shaft"]);
        assert!(fresh.model.results.iter().all(|r| r.error.is_none()));
        let volume = run(&mut fresh, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - kept).abs() < 1e-6, "after a rebuild too: {volume} against {kept}");
    }

    /// A Remove past the history marker keeps its body as well: the body moves aside and the
    /// marker stays where it was. A suppressed body can't be renamed where it is not built, so
    /// its name stays refused.
    #[test]
    fn renaming_a_body_to_an_inactive_removals_name() {
        for rollback in [false, true] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
            run(
                &mut s,
                "solid.box",
                json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "operation": "new", "body_name": "Base", "name": "Cube"}),
            );
            run(&mut s, "solid.remove", json!({"bodies": ["Base"], "name": "RemoveCube"}));
            if rollback {
                run(&mut s, "timeline.rollback", json!({"position": 1}));
            } else {
                run(&mut s, "timeline.suppress", json!({"features": ["Cube", "RemoveCube"], "suppressed": true}));
            }
            assert_eq!(names(&s), ["Plate"]);
            let before = serde_json::to_value(&*s.doc).unwrap();
            let result = s.execute("body.rename", &json!({"body": "Plate", "name": "Base"}));
            if rollback {
                assert!(result.is_ok(), "{result:?}");
                assert_eq!(s.doc.marker, Some(1), "the marker stays where it was");
                assert_eq!(names(&s), ["Base"]);
                assert_eq!(removed_by(&s, "RemoveCube"), ["Base (2)"]);
                run(&mut s, "timeline.rollback", json!({"position": "end"}));
                assert_eq!(names(&s), ["Base"]);
            } else {
                let error = result.unwrap_err().to_string();
                assert!(error.contains("RemoveCube"), "{error}");
                assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
                run(&mut s, "timeline.suppress", json!({"features": ["Cube", "RemoveCube"], "suppressed": false}));
                assert_eq!(names(&s), ["Plate"]);
            }
            assert!(s.model.results.iter().all(|r| r.error.is_none()));
        }
    }

    /// The name of a body that is not built now is not given to another one where a feature would take
    /// one for the other (#40709): when that body came back, a Combine cut it in place of the renamed one. `body` refuses the name and says
    /// which feature has it, `bodies` takes the next free one, with a name stored in the feature,
    /// a counted one (`Body1`) and a pattern copy's, whose `P (2)` is no free number either,
    /// or one from a names template, and whether its feature is suppressed, after the history
    /// marker or failing. Every body has its own volume afterwards.
    #[test]
    fn renaming_a_body_to_the_name_of_one_that_is_not_built_is_refused() {
        let volumes = |s: &mut Session| -> std::collections::BTreeMap<String, f64> {
            let measured = run(s, "inspect.measure", json!({}));
            measured["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap().into(), b["volume_mm3"].as_f64().unwrap())).collect()
        };
        for (case, taken, next) in [
            ("stored", "P", "P (2)"),
            ("counted", "Body1", "Body1 (2)"),
            ("copy", "P (2)", "P (2) (2)"),
            ("numbered", "P", "P (3)"),
            ("template", "Wall 7", "Wall 7 (2)"),
            ("marker", "P", "P (2)"),
            ("failing", "P", "P (2)"),
        ] {
            let mut s = Session::default();
            let block = |feature: &str, at: [i32; 3], size: [i32; 3]| json!({"length": size[0], "width": size[1], "height": size[2], "corner": at, "operation": "new", "name": feature});
            // P is 3600 mm³ and stands apart; Q is 6000 mm³, and T cuts 2000 mm³ off it.
            let mut p = block("BoxP", [0, 0, 0], [18, 20, 10]);
            let mut q = block("BoxQ", [100, 0, 0], [30, 20, 10]);
            q["body_name"] = json!("Q");
            if case != "counted" {
                p["body_name"] = json!("P");
            }
            if case == "failing" {
                run(&mut s, "parameters.add", json!({"name": "long", "expression": "18 mm"}));
                p["length"] = json!("long");
            }
            if case != "marker" {
                run(&mut s, "solid.box", p.clone());
            }
            if ["copy", "numbered", "template"].contains(&case) {
                let mut pattern = json!({"bodies": ["P"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 50});
                if case == "template" {
                    pattern["body_name_template"] = json!("Wall {i}");
                    pattern["body_name_start"] = json!(7);
                }
                run(&mut s, "solid.pattern.rectangular", pattern);
            }
            run(&mut s, "solid.box", q);
            let mut t = block("BoxT", [120, 0, 0], [30, 20, 10]);
            t["body_name"] = json!("T");
            run(&mut s, "solid.box", t);
            run(&mut s, "solid.combine", json!({"target": "Q", "tools": ["T"], "operation": "cut"}));
            let at = s.doc.features.len();
            if case == "marker" {
                // Made after Q, it is the one a later feature would mistake.
                run(&mut s, "solid.box", p);
                run(&mut s, "solid.move", json!({"bodies": ["P"], "translate": [0, 0, 0]}));
            }
            let whole = volumes(&mut s);
            assert!((whole["Q"] - 4000.0).abs() < 1e-6 && (whole[taken] - 3600.0).abs() < 1e-6, "{case}: {whole:?}");
            let show = |s: &mut Session, shown: bool| match (case, shown) {
                ("marker", true) => run(s, "timeline.rollback", json!({"position": "end"})),
                ("marker", false) => run(s, "timeline.rollback", json!({"position": at})),
                // A box of no length fails.
                ("failing", _) => run(s, "parameters.change", json!({"name": "long", "expression": if shown { "18 mm" } else { "0 mm" }})),
                _ => run(s, "timeline.suppress", json!({"features": ["BoxP"], "suppressed": !shown})),
            };

            show(&mut s, false);
            assert!(!names(&s).contains(&taken.to_string()), "{case}: {:?}", names(&s));
            let before = serde_json::to_value(&*s.doc).unwrap();
            let error = s.execute("body.rename", &json!({"body": "Q", "name": taken})).unwrap_err().to_string();
            assert!(error.contains(taken) && error.contains("suppressed, after the history marker"), "{case}: {error}");
            assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before, "{case}: a refused rename changes nothing");
            let renamed = run(&mut s, "body.rename", json!({"bodies": ["Q"], "name": taken}));
            assert_eq!(renamed["name"], next, "{case}");
            show(&mut s, true);
            let mut want = whole;
            let q = want.remove("Q").unwrap();
            want.insert(next.into(), q);
            let got = volumes(&mut s);
            assert!(got.keys().eq(want.keys()) && got.iter().all(|(n, v)| (v - want[n]).abs() < 1e-6), "{case}: {got:?}, want {want:?}");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{case}");

            // Another name is free as before.
            show(&mut s, false);
            run(&mut s, "body.rename", json!({"body": next, "name": "Lid"}));
        }
    }

    /// Which of the two bodies a feature uses by its name, and which was made first, decides (#40709):
    /// the one made first keeps the name. P is 20 x 20 x 10 = 4000 mm³, Q 30 x 20 x 10 = 6000 mm³, and the
    /// cut takes 10 x 20 x 10 = 2000 mm³ off one of them. Where Q can have the name, P comes back beside it.
    #[test]
    fn the_name_of_a_suppressed_body_is_free_where_no_feature_takes_one_for_the_other() {
        for (made, cut, free) in [(["P", "Q"], "Q", false), (["P", "Q"], "P", true), (["Q", "P"], "Q", true), (["Q", "P"], "P", false)] {
            for list in [false, true] {
                let mut s = Session::default();
                let block = |x: i32, length: i32, name: &str| json!({"length": length, "width": 20, "height": 10, "corner": [x, 0, 0], "operation": "new", "body_name": name, "name": format!("Box{name}")});
                for name in made {
                    run(&mut s, "solid.box", if name == "P" { block(0, 20, "P") } else { block(100, 30, "Q") });
                }
                let x = if cut == "P" { 10 } else { 120 };
                let tool = json!({"length": 10, "width": 20, "height": 10, "corner": [x, 0, 0], "operation": "cut", "targets": [cut], "name": "Cut"});
                run(&mut s, "solid.box", tool);
                let expected = if cut == "P" { [2000.0, 6000.0] } else { [4000.0, 4000.0] };
                run(&mut s, "timeline.suppress", json!({"features": ["BoxP"], "suppressed": true}));
                let case = format!("{made:?} {cut} {list}");
                if list || free {
                    let params = if list { json!({"bodies": ["Q"], "name": "P"}) } else { json!({"body": "Q", "name": "P"}) };
                    assert_eq!(run(&mut s, "body.rename", params)["name"], if free { "P" } else { "P (2)" }, "{case}");
                } else {
                    let error = s.execute("body.rename", &json!({"body": "Q", "name": "P"})).unwrap_err().to_string();
                    assert!(error.contains("`BoxP`") && error.contains("`Cut`"), "{case}: {error}");
                }
                run(&mut s, "timeline.suppress", json!({"features": ["BoxP"], "suppressed": false}));
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{case}");
                let volumes = sorted_volumes(&mut s);
                assert!(volumes.len() == 2 && volumes.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6), "{case}: {volumes:?}");
            }
        }
    }

    /// A Combine used up P before D was made, and a Move uses D by its name. With P suppressed the Combine
    /// fails, but the two are never there together: D can have the name (#40709).
    #[test]
    fn a_suppressed_body_used_up_before_the_renamed_one_was_made_leaves_its_name_free() {
        for tools in [json!({"tools": ["peg"]}), json!({"tool_features": ["Boxpeg"]})] {
            for rename in [json!({"body": "D", "name": "peg"}), json!({"bodies": ["D"], "name": "peg"})] {
                let mut s = overlapping_a_and_peg(["A", "peg"]);
                let mut combine = json!({"target": "A", "operation": "join", "name": "Joined"});
                combine.as_object_mut().unwrap().extend(tools.as_object().unwrap().clone());
                run(&mut s, "solid.combine", combine);
                let d = json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "operation": "new", "body_name": "D"});
                run(&mut s, "solid.box", d);
                run(&mut s, "solid.move", json!({"bodies": ["D"], "translate": [0, 0, 0]}));
                suppress_peg(&mut s, true);
                assert_eq!(run(&mut s, "body.rename", rename)["name"], "peg", "{tools}");
                suppress_peg(&mut s, false);
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{tools}");
                assert_eq!(names(&s), ["A", "peg"], "{tools}");
                assert!((volume_of(&mut s, "peg") - 1000.0).abs() < 1e-6, "{tools}");
            }
        }
    }

    /// Bodies that no row of the configuration table has together share a name on purpose: the Bore then
    /// cuts the one each row has (#40709). First is 10 x 10 x 10, Second 10 x 10 x 20, the Bore has a radius of 1.
    #[test]
    fn alternatives_of_a_configuration_table_can_be_renamed_to_one_name() {
        for list in [false, true] {
            let mut s = Session::default();
            for (name, body, height) in [("First", "Nut", 10), ("Second", "Tall", 20)] {
                run(&mut s, "solid.box", json!({"name": name, "body_name": body, "length": 10, "width": 10, "height": height, "operation": "new"}));
                if name == "First" {
                    run(&mut s, "timeline.suppress", json!({"feature": "First", "suppressed": true}));
                }
            }
            let bore = json!({"name": "Bore", "diameter": 2, "height": 30, "base": [5, 5, -1], "axis": "Z", "operation": "cut", "targets": ["Tall"]});
            run(&mut s, "solid.cylinder", bore);
            run(&mut s, "config.configure", json!({"params": [], "features": ["First", "Second"]}));
            run(&mut s, "config.row", json!({"name": "Low", "values": {"suppress:First": false, "suppress:Second": true}}));
            run(&mut s, "config.row", json!({"name": "High", "values": {"suppress:First": true, "suppress:Second": false}}));
            run(&mut s, "config.activate", json!({"row": "High"}));
            let params = if list { json!({"bodies": ["Tall"], "name": "Nut"}) } else { json!({"body": "Tall", "name": "Nut"}) };
            assert_eq!(run(&mut s, "body.rename", params)["name"], "Nut");
            for (row, height) in [("Low", 10.0), ("High", 20.0)] {
                run(&mut s, "config.activate", json!({"row": row}));
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{row}");
                assert_eq!(names(&s), ["Nut"], "{row}");
                let volume = volume_of(&mut s, "Nut");
                assert!((volume - (100.0 - std::f64::consts::PI) * height).abs() < 1e-5, "{row}: {volume}");
            }
        }
    }

    /// The same for the renamed piece a suppressed join split off, whose name the join keeps in a
    /// list of its own (#30840, #40709).
    #[test]
    fn renaming_a_body_to_the_name_of_a_suppressed_joins_piece_is_refused() {
        let mut s = Session::default();
        let block = |at: [i32; 3], operation: &str| json!({"length": 10, "width": 10, "height": 10, "corner": at, "operation": operation});
        let mut a = block([0, 0, 0], "new");
        a["body_name"] = json!("A");
        run(&mut s, "solid.box", a);
        // It touches A along one edge alone, so it stays a piece of its own.
        let mut join = block([10, 10, 0], "join");
        join["targets"] = json!(["A"]);
        join["name"] = json!("Join");
        run(&mut s, "solid.box", join);
        run(&mut s, "body.rename", json!({"body": "A (1)", "name": "Lid"}));
        let mut q = block([50, 0, 0], "new");
        q["body_name"] = json!("Q");
        run(&mut s, "solid.box", q);
        run(&mut s, "solid.move", json!({"bodies": ["Q"], "translate": [0, 0, 0]}));
        run(&mut s, "timeline.suppress", json!({"features": ["Join"], "suppressed": true}));
        assert_eq!(names(&s), ["A", "Q"]);
        let error = s.execute("body.rename", &json!({"body": "Q", "name": "Lid"})).unwrap_err().to_string();
        assert!(error.contains("`Lid`") && error.contains("`Join`"), "{error}");
        run(&mut s, "body.rename", json!({"bodies": ["Q"], "name": "Lid"}));
        run(&mut s, "timeline.suppress", json!({"features": ["Join"], "suppressed": false}));
        assert_eq!(names(&s), ["A", "Lid", "Lid (2)"]);
    }

    /// A join may store a name for a body of its own that it does not make: while the join is
    /// suppressed, that name is free (#40709).
    #[test]
    fn renaming_a_body_to_a_name_a_suppressed_join_stores_but_does_not_use_works() {
        for list in [false, true] {
            let mut s = Session::default();
            let block = |x: i32, operation: &str| json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": operation});
            let mut a = block(0, "new");
            a["body_name"] = json!("A");
            run(&mut s, "solid.box", a);
            let mut join = block(5, "join");
            join["targets"] = json!(["A"]);
            join["name"] = json!("Join");
            run(&mut s, "solid.box", join);
            let mut q = block(50, "new");
            q["body_name"] = json!("Q");
            run(&mut s, "solid.box", q);
            run(&mut s, "solid.move", json!({"bodies": ["Q"], "translate": [0, 0, 0]}));
            let mut doc = (*s.doc).clone();
            doc.features[1].body_names = vec!["Tool".to_string()];
            let mut s = Session::new(doc);
            s.refresh();
            assert_eq!(names(&s), ["A", "Q"]);
            run(&mut s, "timeline.suppress", json!({"features": ["Join"], "suppressed": true}));
            let params = if list { json!({"bodies": ["Q"], "name": "Tool"}) } else { json!({"body": "Q", "name": "Tool"}) };
            assert_eq!(run(&mut s, "body.rename", params)["name"], "Tool", "list {list}");
            run(&mut s, "timeline.suppress", json!({"features": ["Join"], "suppressed": false}));
            assert_eq!(names(&s), ["A", "Tool"], "list {list}");
        }
    }

    /// The Rename in the browser sends a list of one (`bodies`): it takes the removed body's name
    /// too, not `name (2)`. The renamed body stays selected, hidden and locked.
    #[test]
    fn a_renamed_body_keeps_its_selection_and_visibility_when_a_removed_body_moves_aside() {
        for list in [false, true] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "operation": "new", "body_name": "Base"}));
            run(&mut s, "solid.remove", json!({"bodies": ["Base"], "name": "RemoveCube"}));
            run(&mut s, "browser.visibility", json!({"items": ["Plate"], "visible": false}));
            s.visibility.locked_bodies.push("Plate".into());
            run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "Plate"}]}));
            let params = if list { json!({"bodies": ["Plate"], "name": "Base"}) } else { json!({"body": "Plate", "name": "Base"}) };
            run(&mut s, "body.rename", params);
            assert_eq!(names(&s), ["Base"]);
            assert_eq!(removed_by(&s, "RemoveCube"), ["Base (2)"]);
            assert_eq!(s.selection, vec![crate::Sel::Body { name: "Base".into() }]);
            assert_eq!(s.visibility.hidden_bodies, ["Base"]);
            assert_eq!(s.visibility.locked_bodies, ["Base"]);
            assert!(s.model.results.iter().all(|r| r.error.is_none()));
        }
    }

    /// An earlier body had the name too and a Join used it up, also while the two are suppressed.
    /// A rename finds references by name, so moving the removed body aside would move the Join's
    /// tool as well: the name stays refused and the design is unchanged.
    #[test]
    fn renaming_a_body_to_a_removed_name_an_earlier_body_had_is_refused() {
        for suppress in [false, true] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Keep"}));
            run(
                &mut s,
                "solid.box",
                json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "operation": "new", "body_name": "Base", "name": "First"}),
            );
            run(&mut s, "solid.combine", json!({"target": "Keep", "tools": ["Base"], "operation": "join", "name": "JoinFirst"}));
            run(
                &mut s,
                "solid.box",
                json!({"length": 10, "width": 10, "height": 10, "corner": [0, 60, 0], "operation": "new", "body_name": "Plate"}),
            );
            run(
                &mut s,
                "solid.box",
                json!({"length": 10, "width": 10, "height": 10, "corner": [60, 60, 0], "operation": "new", "body_name": "Base"}),
            );
            run(&mut s, "solid.remove", json!({"bodies": ["Base"], "name": "RemoveCube"}));
            if suppress {
                run(&mut s, "timeline.suppress", json!({"features": ["First", "JoinFirst"], "suppressed": true}));
            }
            assert_eq!(names(&s), ["Keep", "Plate"]);
            let before = serde_json::to_value(&*s.doc).unwrap();
            for params in [json!({"body": "Plate", "name": "Base"}), json!({"bodies": ["Plate"], "name": "Base"})] {
                let result = s.execute("body.rename", &params);
                if params.get("body").is_some() {
                    let error = result.unwrap_err().to_string();
                    assert!(error.contains("RemoveCube"), "{error}");
                    assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
                } else {
                    assert!(result.is_ok(), "{result:?}");
                    assert_eq!(names(&s), ["Keep", "Base (2)"], "a list of one takes the next free number, as before");
                    assert_eq!(removed_by(&s, "RemoveCube"), ["Base"]);
                }
                assert!(s.model.results.iter().all(|r| r.error.is_none()));
            }
            if suppress {
                run(&mut s, "timeline.suppress", json!({"features": ["First", "JoinFirst"], "suppressed": false}));
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "the Join still finds its tool");
            }
        }
    }

    /// The body being renamed shares its name with an earlier body a Join used up. The rename
    /// moves every reference to its old name, the Join's tool too, so with the removed body moved
    /// aside the Join would look for a body that is not there yet: the name stays refused and the
    /// design is unchanged.
    #[test]
    fn renaming_a_body_whose_name_an_earlier_body_had_to_a_removed_name_is_refused() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Keep"}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "operation": "new", "body_name": "Plate", "name": "First"}),
        );
        run(&mut s, "solid.combine", json!({"target": "Keep", "tools": ["Plate"], "operation": "join", "name": "JoinFirst"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 60, 0], "operation": "new", "body_name": "Base"}));
        run(&mut s, "solid.remove", json!({"bodies": ["Base"], "name": "RemoveCube"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 60, 0], "operation": "new", "body_name": "Plate"}));
        assert_eq!(names(&s), ["Keep", "Plate"]);
        let before = serde_json::to_value(&*s.doc).unwrap();
        let error = s.execute("body.rename", &json!({"body": "Plate", "name": "Base"})).unwrap_err().to_string();
        assert!(error.contains("RemoveCube"), "{error}");
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "the Join still finds its tool");
        // A list of one keeps the removed body where it is.
        run(&mut s, "body.rename", json!({"bodies": ["Plate"], "name": "Base"}));
        assert_eq!(removed_by(&s, "RemoveCube"), ["Base"]);
    }

    /// A rename the user did not ask for, such as Relink's name sync, doesn't move a removed body
    /// aside: the name stays refused and the design is unchanged.
    #[test]
    fn a_rename_without_moving_removed_bodies_refuses_a_removed_name() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "operation": "new", "body_name": "Base"}));
        run(&mut s, "solid.remove", json!({"bodies": ["Base"], "name": "RemoveCube"}));
        let before = serde_json::to_value(&*s.doc).unwrap();
        let error = super::rename_one(&mut s, "component.relink", "Plate", "Base", false).unwrap_err().to_string();
        assert!(error.contains("RemoveCube"), "{error}");
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
        assert_eq!(removed_by(&s, "RemoveCube"), ["Base"]);
    }

    /// The removed body's opacity and what an Isolate will put back follow it to its new name, so
    /// they still apply to it when the history is rolled back before its Remove.
    #[test]
    fn a_removed_body_keeps_its_opacity_and_isolate_state_when_it_moves_aside() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "operation": "new", "body_name": "Base"}));
        run(&mut s, "browser.opacity", json!({"percent": 30, "bodies": ["Base"]}));
        s.selection = vec![crate::Sel::Body { name: "Plate".into() }];
        run(&mut s, "browser.isolate", json!({}));
        assert_eq!(s.visibility.hidden_bodies, ["Base"]);
        run(&mut s, "solid.remove", json!({"bodies": ["Base"], "name": "RemoveCube"}));
        run(&mut s, "body.rename", json!({"body": "Plate", "name": "Base"}));
        assert_eq!(removed_by(&s, "RemoveCube"), ["Base (2)"]);
        assert_eq!(s.visibility.opacity.bodies(), &std::collections::BTreeMap::from([("Base (2)".to_string(), 30)]));
        assert_eq!(s.visibility.hidden_bodies, ["Base (2)"]);
        let shown: Vec<&str> = s.visibility.before_isolate.as_ref().unwrap().shown_bodies.iter().map(String::as_str).collect();
        assert_eq!(shown, ["Base", "Base (2)"]);
    }

    /// What is hidden, locked or see-through at a further placement only follows the removed body too,
    /// the last one of two, and not the body given the name. A body that is itself called like that
    /// placement's keeps its own.
    #[test]
    fn a_removed_body_keeps_its_display_state_at_a_further_placement() {
        let placed = "Bit (Drill:2)";
        for same_name in [false, true] {
            let mut s = Session::default();
            run(&mut s, "component.create", json!({"name": "Drill", "grounded": false}));
            run(&mut s, "solid.box", json!({"length": 7, "width": 7, "height": 7, "body_name": "Plate"}));
            run(&mut s, "occurrence.copy", json!({"component": "Drill", "translate": [70, 0, 0]}));
            for (x, remove) in [(20, "RemoveFirst"), (40, "RemoveSecond")] {
                run(&mut s, "component.activate", json!({"component": "Drill"}));
                run(
                    &mut s,
                    "solid.box",
                    json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new", "body_name": "Bit"}),
                );
                run(&mut s, "component.activate", json!({"component": "root"}));
                if x == 40 && !same_name {
                    s.visibility.locked_bodies.push(placed.into());
                    run(&mut s, "browser.opacity", json!({"percent": 30, "bodies": [placed]}));
                    run(&mut s, "browser.visibility", json!({"items": [placed], "visible": false}));
                }
                run(&mut s, "solid.remove", json!({"bodies": ["Bit"], "name": remove}));
            }
            if same_name {
                run(
                    &mut s,
                    "solid.box",
                    json!({"length": 5, "width": 5, "height": 5, "corner": [0, 50, 0], "operation": "new", "body_name": placed}),
                );
                run(&mut s, "browser.visibility", json!({"items": [placed], "visible": false}));
            }
            run(&mut s, "body.rename", json!({"body": "Plate", "name": "Bit"}));
            if same_name {
                assert_eq!(s.visibility.hidden_bodies, [placed]);
                continue;
            }
            let moved = "Bit (3) (Drill:2)".to_string();
            assert!(s.placed_body_names().into_values().any(|name| name == placed), "the body given the name has this one there");
            assert_eq!(s.visibility.opacity.bodies(), &std::collections::BTreeMap::from([(moved.clone(), 30)]));
            assert_eq!((&s.visibility.hidden_bodies, &s.visibility.locked_bodies), (&vec![moved.clone()], &vec![moved.clone()]));
            run(&mut s, "timeline.rollback", json!({"position": 4}));
            assert!(s.placed_body_names().into_values().any(|name| name == moved), "the name the removed body has there");
        }
    }

    /// Two Remove features keep one name, for two bodies made one after the other: both bodies take
    /// a number and each Remove follows its own, so the name is free, also with the second pair past
    /// the history marker (#46224). After a rebuild each step of the history has its bodies as before.
    #[test]
    fn renaming_a_body_to_a_name_two_removals_keep_moves_both_bodies_aside() {
        for (list, past) in [(false, false), (true, false), (false, true), (true, true)] {
            let case = format!("list {list}, past the marker {past}");
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
            for (x, length, remove) in [(60, 10, "RemoveFirst"), (90, 20, "RemoveSecond")] {
                let cube = json!({"length": length, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new", "body_name": "Base"});
                run(&mut s, "solid.box", cube);
                run(&mut s, "solid.remove", json!({"bodies": ["Base"], "name": remove}));
            }
            if past {
                run(&mut s, "timeline.rollback", json!({"position": 3}));
            }
            assert_eq!(names(&s), ["Plate"]);
            let (before, undo) = (s.doc.clone(), s.undo.len());
            run(&mut s, "body.rename", if list { json!({"bodies": ["Plate"], "name": "Base"}) } else { json!({"body": "Plate", "name": "Base"}) });
            assert_eq!(names(&s), ["Base"], "{case}");
            assert_eq!((removed_by(&s, "RemoveFirst"), removed_by(&s, "RemoveSecond")), (vec!["Base (2)".into()], vec!["Base (3)".into()]), "{case}");
            assert_eq!((s.doc.marker, s.undo.len()), (before.marker, undo + 1), "{case}");

            let mut fresh = Session::new(serde_json::from_value(serde_json::to_value(&*s.doc).unwrap()).unwrap());
            for (position, other) in [(1, None), (2, Some(("Base (2)", 1000.0))), (3, None), (4, Some(("Base (3)", 2000.0))), (5, None)] {
                run(&mut fresh, "timeline.rollback", json!({"position": position}));
                let made = ["Base"].into_iter().chain(other.map(|(name, _)| name)).collect::<Vec<_>>();
                assert_eq!(names(&fresh), made, "{case}, position {position}");
                for (name, volume) in [("Base", 12000.0)].into_iter().chain(other) {
                    assert!((volume_of(&mut fresh, name) - volume).abs() < 1e-6, "{case}, position {position}: {name}");
                }
                assert!(fresh.model.results.iter().all(|r| r.error.is_none()), "{case}, position {position}");
            }
        }
    }

    /// The steps of the report: a body mirrored as `Wing` and the copy removed, twice. A third copy
    /// takes the name, and each copy is still the source's mirror image.
    #[test]
    fn a_mirrored_copy_takes_the_name_two_removed_copies_had() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 22, "width": 14, "height": 8, "corner": [5, 0, 0], "body_name": "Arm"}));
        for remove in ["RemoveFirst", "RemoveSecond"] {
            run(&mut s, "solid.mirror", json!({"bodies": ["Arm"], "plane": "YZ", "body_name": "Wing"}));
            run(&mut s, "solid.remove", json!({"bodies": ["Wing"], "name": remove}));
        }
        run(&mut s, "solid.mirror", json!({"bodies": ["Arm"], "plane": "YZ", "body_name": "New"}));
        run(&mut s, "body.rename", json!({"bodies": ["New"], "name": "Wing"}));
        assert_eq!(names(&s), ["Arm", "Wing"]);
        assert_eq!((removed_by(&s, "RemoveFirst"), removed_by(&s, "RemoveSecond")), (vec!["Wing (2)".into()], vec!["Wing (3)".into()]));
        for (position, copy) in [(2, "Wing (2)"), (4, "Wing (3)"), (6, "Wing")] {
            run(&mut s, "timeline.rollback", json!({"position": position}));
            assert_eq!(names(&s), ["Arm", copy]);
            assert!((volume_of(&mut s, copy) - 2464.0).abs() < 1e-6, "{copy}");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{copy}");
        }
    }

    /// The name has a material: both bodies keep it under their new names, as both showed it, and the
    /// body that takes the name starts without it.
    #[test]
    fn a_material_goes_with_both_removed_bodies() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        for (x, remove) in [(60, "RemoveFirst"), (80, "RemoveSecond")] {
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new", "body_name": "Base"}));
            if remove == "RemoveSecond" {
                run(&mut s, "material.assign", json!({"bodies": ["Base"], "material": "Steel"}));
            }
            run(&mut s, "solid.remove", json!({"bodies": ["Base"], "name": remove}));
        }
        run(&mut s, "body.rename", json!({"bodies": ["Plate"], "name": "Base"}));
        assert_eq!(names(&s), ["Base"]);
        assert_eq!((removed_by(&s, "RemoveFirst"), removed_by(&s, "RemoveSecond")), (vec!["Base (old)".into()], vec!["Base (old 2)".into()]));
        let steel = ["Base (old)", "Base (old 2)"].map(|body| (body.to_string(), "Steel".to_string()));
        assert_eq!(s.doc.materials, std::collections::BTreeMap::from(steel));
    }

    /// `Copy` is a mirrored copy of the first of two removed bodies called `Base` and has its material
    /// from there, by its source's name. It is as heavy as before once `Plate` has that name.
    #[test]
    fn a_copy_of_a_removed_body_keeps_its_material_when_two_of_the_name_move_aside() {
        let mut s = Session::default();
        let base = json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "operation": "new", "body_name": "Base"});
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.box", base.clone());
        run(&mut s, "solid.mirror", json!({"bodies": ["Base"], "plane": "YZ", "body_name": "Copy"}));
        run(&mut s, "solid.remove", json!({"bodies": ["Base"], "name": "RemoveFirst"}));
        run(&mut s, "solid.box", base);
        run(&mut s, "solid.remove", json!({"bodies": ["Base"], "name": "RemoveSecond"}));
        run(&mut s, "timeline.rollback", json!({"position": 3}));
        run(&mut s, "material.assign", json!({"bodies": ["Base"], "material": "Steel"}));
        run(&mut s, "timeline.rollback", json!({"position": 6}));
        assert_eq!(s.doc.resolved_body_material("Copy"), Some("Steel"));
        run(&mut s, "body.rename", json!({"bodies": ["Plate"], "name": "Base"}));
        assert_eq!(names(&s), ["Base", "Copy"]);
        assert_eq!((s.doc.resolved_body_material("Copy"), s.doc.resolved_body_material("Base")), (Some("Steel"), None));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!((names(&s), s.doc.resolved_body_material("Copy")), (vec!["Plate".into(), "Copy".into()], Some("Steel")));
    }

    /// Three bodies called `Bit`, one after the other, each cut a longer pocket in a board before they
    /// are removed: in the component they are made in, and at a further placement of it, where the
    /// cut names them `Bit (Drill:2)`. Once `Plate` has the name, every cut still has its own tool.
    #[test]
    fn what_names_each_removed_body_follows_it() {
        for placed in [false, true] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "body_name": "Board"}));
            run(&mut s, "solid.box", json!({"length": 7, "width": 7, "height": 7, "corner": [200, 0, 0], "operation": "new", "body_name": "Plate"}));
            if placed {
                run(&mut s, "component.create", json!({"name": "Drill", "grounded": false}));
            }
            let (x, tool) = if placed { (-50, "Bit (Drill:2)") } else { (20, "Bit") };
            for (y, length, remove) in [(10, 10, "RemoveFirst"), (40, 20, "RemoveSecond"), (70, 30, "RemoveThird")] {
                if placed {
                    run(&mut s, "component.activate", json!({"component": "Drill"}));
                }
                let bit = json!({"length": length, "width": 10, "height": 5, "corner": [x, y, 5], "operation": "new", "body_name": "Bit"});
                run(&mut s, "solid.box", bit);
                if placed {
                    run(&mut s, "component.activate", json!({"component": "root"}));
                    if length == 10 {
                        run(&mut s, "occurrence.copy", json!({"component": "Drill", "translate": [70, 0, 0]}));
                    }
                }
                run(&mut s, "solid.combine", json!({"target": "Board", "tools": [tool], "operation": "cut", "keep_tools": true}));
                run(&mut s, "solid.remove", json!({"bodies": ["Bit"], "name": remove}));
            }
            let board = 100_000.0 - 500.0 - 1000.0 - 1500.0;
            assert!((volume_of(&mut s, "Board") - board).abs() < 1e-6, "placed {placed}: {}", volume_of(&mut s, "Board"));
            run(&mut s, "body.rename", json!({"bodies": ["Plate"], "name": "Bit"}));
            let mut fresh = Session::new(serde_json::from_value(serde_json::to_value(&*s.doc).unwrap()).unwrap());
            fresh.refresh();
            for s in [&mut s, &mut fresh] {
                assert_eq!(names(s), ["Board", "Bit"], "placed {placed}");
                let removed = ["RemoveFirst", "RemoveSecond", "RemoveThird"].map(|remove| removed_by(s, remove).join(", "));
                assert_eq!(removed, ["Bit (2)", "Bit (3)", "Bit (4)"], "placed {placed}");
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "placed {placed}");
                let (cut, bit) = (volume_of(s, "Board"), volume_of(s, "Bit"));
                assert!((cut - board).abs() < 1e-6 && (bit - 343.0).abs() < 1e-6, "placed {placed}: {cut}, {bit}");
            }
        }
    }

    /// A component or an offset the design keeps under the name places both removed bodies, and a
    /// configuration table's material column gives both their material: neither can move, so the name
    /// stays refused and the design is unchanged.
    #[test]
    fn two_removed_bodies_that_share_a_place_or_a_material_column_stay() {
        for shared in ["component", "offset", "material column"] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
            for (x, remove) in [(60, "RemoveFirst"), (80, "RemoveSecond")] {
                run(
                    &mut s,
                    "solid.box",
                    json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new", "body_name": "Base"}),
                );
                run(&mut s, "solid.remove", json!({"bodies": ["Base"], "name": remove}));
            }
            let doc = s.doc_mut();
            match shared {
                "component" => drop(doc.body_components.insert("Base".into(), 0)),
                "offset" => drop(doc.body_offsets.insert("Base".into(), solidcraft_doc::IDENTITY)),
                _ => doc.configs.columns.push(solidcraft_doc::config::Column::Material("Base".into())),
            }
            s.refresh();
            let before = serde_json::to_value(&*s.doc).unwrap();
            let error = s.execute("body.rename", &json!({"body": "Plate", "name": "Base"})).unwrap_err().to_string();
            assert!(error.contains("RemoveFirst"), "{shared}: {error}");
            assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before, "{shared}");
        }
    }

    #[test]
    fn renaming_a_body_keeps_a_later_sibling_removal() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        for x in [0, 20, 40] {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 10, 10]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new", "name": "Extrude1"}));
        assert_eq!(names(&s), ["Body1", "Body2", "Body3"]);
        run(&mut s, "solid.remove", json!({"bodies": ["Body3"]}));
        assert_eq!(names(&s), ["Body1", "Body2"]);

        run(&mut s, "body.rename", json!({"body": "Body1", "name": "Ext"}));
        assert_eq!(s.doc.find_feature("Extrude1").unwrap().body_names, ["Ext", "Body2", "Body3"]);
        assert_eq!(names(&s), ["Ext", "Body2"]);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "the remove still finds Body3");

        let mut fresh = Session::new((*s.doc).clone());
        fresh.refresh();
        assert_eq!(names(&fresh), ["Ext", "Body2"]);
        assert!(fresh.model.results.iter().all(|r| r.error.is_none()), "the remove also works after a full evaluation");
    }

    /// #3510: each piece of a split is renamed on its own. Renaming the split body leaves the
    /// other piece, and the features that use it, as they were.
    #[test]
    fn split_pieces_are_renamed_on_their_own() {
        let ok = |s: &Session| s.model.results.iter().all(|r| r.error.is_none());
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, -5], "body_name": "Top"}));
        run(&mut s, "solid.split_body", json!({"body": "Top", "plane": "XY"}));
        assert_eq!(names(&s), vec!["Top", "Top (1)"]);
        run(&mut s, "solid.move", json!({"bodies": ["Top (1)"], "translate": [0, 0, -5]}));
        run(&mut s, "body.rename", json!({"body": "Top", "name": "Upper"}));
        assert_eq!(names(&s), vec!["Upper", "Top (1)"]);
        assert!(ok(&s), "the move still finds the other piece");
        run(&mut s, "body.rename", json!({"body": "Top (1)", "name": "Lower"}));
        assert_eq!(names(&s), vec!["Upper", "Lower"]);
        assert!(ok(&s), "the move follows the renamed piece");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(names(&s), vec!["Upper", "Top (1)"]);
    }

    /// Renaming one half of a split leaves the other half's name, also once a later feature
    /// joins that other half away.
    #[test]
    fn renaming_one_half_of_a_split_leaves_the_other() {
        let ok = |s: &Session| s.model.results.iter().all(|r| r.error.is_none());
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, -5]}));
        run(&mut s, "solid.split_body", json!({"body": "Body1", "plane": "XY"}));
        assert_eq!(names(&s), ["Body1", "Body1 (1)"]);
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [10, 0, -5], "operation": "new", "body_name": "Tab"}));
        run(&mut s, "solid.combine", json!({"target": "Tab", "tools": ["Body1 (1)"], "operation": "join"}));
        assert_eq!(names(&s), ["Body1", "Tab"]);

        run(&mut s, "body.rename", json!({"body": "Body1", "name": "Upper"}));
        assert_eq!(names(&s), ["Upper", "Tab"]);
        assert!(ok(&s), "the join still finds the other half");
        let mut fresh = Session::new((*s.doc).clone());
        fresh.refresh();
        assert_eq!(names(&fresh), ["Upper", "Tab"]);
        assert!(ok(&fresh), "the join also works after a full evaluation");
    }

    /// #30840: a join that leaves its target in two pieces names the second piece after the
    /// first (`A (1)`). Renaming that piece renames it alone: the first piece keeps its name, the
    /// join still finds its target, and both pieces stay. The same holds when the join is a
    /// separate Combine, and through undo and a full evaluation.
    #[test]
    fn renaming_a_piece_a_join_split_off_renames_that_piece_alone() {
        use solidcraft_geom::MeshGeom as _;
        let ok = |s: &Session| s.model.results.iter().all(|r| r.error.is_none());
        let volume = |s: &mut Session, name: &str| run(s, "inspect.measure", json!({"bodies": [name]}))["total"]["volume_mm3"].as_f64().unwrap();
        let corner_x =
            |s: &Session, name: &str| s.model.state().body(name).unwrap_or_else(|| panic!("no {name}: {:?}", names(s))).mesh().bounds().min.x;
        let join = |s: &mut Session| {
            run(s, "solid.box", json!({"corner": [10, 10, 0], "length": 10, "width": 10, "height": 10, "operation": "join", "targets": ["A"]}));
        };
        let combine = |s: &mut Session| {
            run(s, "solid.box", json!({"corner": [10, 10, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "B"}));
            run(s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
        };
        for (how, make) in [("join", &join as &dyn Fn(&mut Session)), ("combine", &combine)] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "A"}));
            // The second box touches the first along one edge alone: the join leaves two pieces.
            make(&mut s);
            assert_eq!(names(&s), ["A", "A (1)"], "{how}");
            run(&mut s, "body.rename", json!({"body": "A (1)", "name": "Stopper"}));
            assert!(ok(&s), "{how}: {:?}", s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>());
            assert_eq!(names(&s), ["A", "Stopper"], "{how}");
            assert_eq!((corner_x(&s, "A"), corner_x(&s, "Stopper")), (0.0, 10.0), "{how}");
            assert!((volume(&mut s, "A") - 1_000.0).abs() < 1e-6, "{how}");
            assert!((volume(&mut s, "Stopper") - 1_000.0).abs() < 1e-6, "{how}");
            let mut fresh = Session::new((*s.doc).clone());
            fresh.refresh();
            assert_eq!(names(&fresh), ["A", "Stopper"], "{how}: after a full evaluation");
            assert!(ok(&fresh), "{how}: after a full evaluation");
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(names(&s), ["A", "A (1)"], "{how}: undone");
        }
    }

    /// #30840: a piece's new name is the join's own, apart from the names a feature keeps for its
    /// own bodies: a primitive that made a body named `Tool` before it became a join keeps that
    /// name for when it makes one again, and its pieces are still named after their targets. A
    /// design opened with its saved model renames a piece as one evaluated afresh does, also with
    /// a model cache saved by 0.62.0, which records no join's pieces, and a
    /// piece renamed to the name of a target the join used up is renamed again on the join.
    #[test]
    fn a_piece_a_join_split_off_keeps_its_name_on_the_join() {
        let ok = |s: &Session| s.model.results.iter().all(|r| r.error.is_none());
        let errors = |s: &Session| s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>();
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"corner": [10, 10, 0], "length": 10, "width": 10, "height": 10, "operation": "join", "targets": ["A"]}));
        assert_eq!(names(&s), ["A", "A (1)"]);

        // A name the feature keeps for a body of its own is not a piece's.
        let mut doc = (*s.doc).clone();
        doc.features[1].body_names = vec!["Tool".to_string()];
        let mut kept = Session::new(doc);
        kept.refresh();
        assert!(ok(&kept), "{:?}", errors(&kept));
        assert_eq!(names(&kept), ["A", "A (1)"]);

        // Opened with its saved model, without evaluating the timeline again.
        let doc = (*s.doc).clone();
        let saved = s.model.saved(&s.doc).unwrap();
        let mut opened = Session::new(doc);
        opened.model = solidcraft_doc::Model::adopt(&opened.doc, &saved).unwrap();
        run(&mut opened, "body.rename", json!({"body": "A (1)", "name": "Stopper"}));
        assert!(ok(&opened), "{:?}", errors(&opened));
        assert_eq!(names(&opened), ["A", "Stopper"]);
        assert_eq!(opened.doc.features[1].split_names, ["Stopper"]);
        assert!(opened.doc.features[0].body_names.iter().all(|n| n != "Stopper"), "{:?}", opened.doc.features[0].body_names);

        // A model cache saved by 0.62.0 records no join's pieces (`split_off`): the rename reads
        // them from the results, and still renames the piece on the join, not the target.
        let doc = (*s.doc).clone();
        let mut saved = s.model.saved(&s.doc).unwrap();
        fn strip(v: &mut Value) -> usize {
            match v {
                Value::Object(o) => o.remove("split_off").map_or(0, |_| 1) + o.values_mut().map(strip).sum::<usize>(),
                Value::Array(a) => a.iter_mut().map(strip).sum(),
                _ => 0,
            }
        }
        assert!(strip(&mut saved.records) > 0, "the saved model records the join's pieces");
        let mut old = Session::new(doc);
        old.model = solidcraft_doc::Model::adopt(&old.doc, &saved).unwrap();
        run(&mut old, "body.rename", json!({"body": "A (1)", "name": "Stopper"}));
        assert!(ok(&old), "{:?}", errors(&old));
        assert_eq!(names(&old), ["A", "Stopper"]);
        assert_eq!(old.doc.features[1].split_names, ["Stopper"]);
        assert!(old.doc.features[0].body_names.iter().all(|n| n != "Stopper"), "{:?}", old.doc.features[0].body_names);

        // A Combine's piece is the Combine's whatever name it has: renamed twice, it takes the
        // second name on the Combine too, and no body of the features before it is renamed.
        let mut t = Session::default();
        run(&mut t, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "A"}));
        run(&mut t, "solid.box", json!({"corner": [5, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "B"}));
        run(&mut t, "solid.box", json!({"corner": [15, 10, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "C"}));
        // B overlaps A; C touches B along an edge alone, so it is split off again.
        run(&mut t, "solid.combine", json!({"target": "A", "tools": ["B", "C"], "operation": "join"}));
        assert_eq!(names(&t), ["A", "A (1)"]);
        run(&mut t, "body.rename", json!({"body": "A (1)", "name": "Lug"}));
        run(&mut t, "body.rename", json!({"body": "Lug", "name": "Stopper"}));
        assert!(ok(&t), "{:?}", errors(&t));
        assert_eq!(names(&t), ["A", "Stopper"]);
        assert_eq!(t.doc.features[3].split_names, ["Stopper"]);
        assert_eq!(t.doc.features.iter().take(3).map(|f| f.body_names.clone()).collect::<Vec<_>>(), [["A"], ["B"], ["C"]]);
    }

    /// #30840: release 0.62.0 saved a join's renamed piece in the join's `body_names`. A design
    /// it saved opens with the piece's name, and a feature after it that cuts the piece by that
    /// name builds.
    #[test]
    fn a_piece_renamed_in_a_design_saved_by_0_62_0_keeps_its_name() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"corner": [10, 10, 0], "length": 10, "width": 10, "height": 10, "operation": "join", "targets": ["A"]}));
        run(&mut s, "body.rename", json!({"body": "A (1)", "name": "Stopper"}));
        run(&mut s, "solid.box", json!({"corner": [14, 14, 8], "length": 2, "width": 2, "height": 4, "operation": "cut", "targets": ["Stopper"]}));
        assert_eq!(names(&s), ["A", "Stopper"]);
        // The design as 0.62.0 wrote it: format 89, the piece's name in the join's `body_names`.
        let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        file["format"] = json!("solidcraft/89");
        file.as_object_mut().unwrap().remove("format_pending");
        let join = &mut file["features"][1];
        assert_eq!(join["split_names"], json!(["Stopper"]));
        join["body_names"] = join["split_names"].take();
        join.as_object_mut().unwrap().remove("split_names");
        let doc = solidcraft_doc::Document::from_json(&file.to_string()).unwrap();
        assert_eq!(doc.features[1].split_names, ["Stopper"]);
        let mut opened = Session::new(doc);
        opened.refresh();
        let errors: Vec<_> = opened.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(names(&opened), ["A", "Stopper"]);
        let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume(&mut opened) - (2000.0 - 8.0)).abs() < 1e-6);
    }

    /// #1108: a primitive's `targets` are its participants, kept beside its kind; a rename
    /// follows them, as it follows the names inside the kind (a combine's target and tools).
    #[test]
    fn renamed_body_keeps_the_primitives_that_target_it() {
        let mut s = Session::default();
        let total = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "name": "Block", "body_name": "A"}));
        run(&mut s, "solid.cylinder", json!({"diameter": 5, "height": 12, "base": [5, 5, -1], "operation": "cut", "targets": ["A"], "name": "Hole"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "operation": "new", "body_name": "Tab"}));
        run(&mut s, "solid.combine", json!({"target": "A", "tools": ["Tab"], "operation": "join", "name": "Joined"}));
        let want = total(&mut s);
        s.evaluations = 0;
        run(&mut s, "body.rename", json!({"body": "A", "name": "B"}));
        assert_eq!(s.evaluations, 0, "renaming primitive participants changes no geometry");
        assert!(
            s.model.results.iter().all(|r| r.error.is_none()),
            "{:?}",
            s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>()
        );
        assert_eq!(s.doc.find_feature("Hole").unwrap().participants, vec!["B".to_string()]);
        assert!((total(&mut s) - want).abs() < 1e-6);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.find_feature("Hole").unwrap().participants, vec!["A".to_string()]);
        assert_eq!(s.evaluations, 0);
    }

    /// #1109: renaming counted bodies (`Body1`, `Body2` of one pattern) leaves the counted bodies
    /// of later features as they were (`Body3`, `Body6`), and what names them keeps working.
    #[test]
    fn renaming_counted_bodies_keeps_later_counted_names() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "center": [0, 0, 2.5], "name": "B1"}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["B1"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10, "name": "P1"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "center": [0, 20, 2.5], "name": "B2"}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["B2"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10, "name": "P2"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "center": [10, 25, 2.5], "operation": "new", "name": "Bar"}));
        let before = names(&s);
        assert!(["Body1", "Body2", "Body3", "Body4", "Body5", "Body6", "Body7"].iter().all(|n| before.contains(&n.to_string())), "{before:?}");
        run(&mut s, "solid.combine", json!({"target": "Body3", "tools": ["Body5"], "operation": "join", "name": "Joined"}));
        // Renaming a counted body that seeds a pattern stores nothing on that pattern.
        let stored = s.doc.find_feature("P2").unwrap().body_names.clone();
        run(&mut s, "body.rename", json!({"body": "Body4", "name": "Row"}));
        assert_eq!(s.doc.find_feature("P2").unwrap().body_names, stored);
        run(&mut s, "body.rename", json!({"body": "Body1", "name": "FirstCopyA"}));
        run(&mut s, "body.rename", json!({"body": "Body2", "name": "FirstCopyB"}));
        assert!(
            s.model.results.iter().all(|r| r.error.is_none()),
            "{:?}",
            s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>()
        );
        let after = names(&s);
        assert!(after.contains(&"Body3".to_string()) && after.contains(&"Body6".to_string()), "{after:?}");
        assert!(
            !after.contains(&"Body1".to_string())
                && !after.contains(&"Body2".to_string())
                && !after.contains(&"Body4".to_string())
                && !after.contains(&"Body5".to_string()),
            "{after:?}"
        );
        run(&mut s, "edit.undo", json!({}));
        assert!(names(&s).contains(&"Body2".to_string()) && names(&s).contains(&"Body6".to_string()), "{:?}", names(&s));
    }

    /// #3044: a rename changes names only, so it, its undo and its redo evaluate nothing: every
    /// body keeps its geometry and display mesh, and the model is the one evaluating the renamed
    /// design gives.
    #[test]
    fn renaming_a_body_evaluates_nothing() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "center": [20, 0, 2.5], "operation": "new", "body_name": "B"}));
        run(&mut s, "appearance.assign", json!({"bodies": ["A"], "appearance": "Aluminum - Satin"}));
        let meshes = |s: &Session| s.model.state().bodies.iter().map(|b| std::sync::Arc::as_ptr(&b.mesh())).collect::<Vec<_>>();
        let shown = meshes(&s);
        s.evaluations = 0;
        run(&mut s, "body.rename", json!({"body": "A", "name": "Plate"}));
        assert_eq!(s.evaluations, 0, "a rename evaluates nothing");
        assert_eq!(names(&s), vec!["Plate".to_string(), "B".to_string()]);
        assert_eq!(meshes(&s), shown, "the bodies keep their meshes");
        assert!(s.doc.appearances.bodies.contains_key("Plate"));
        // The same model as evaluating the renamed design.
        let mut fresh = Session::new((*s.doc).clone());
        fresh.refresh();
        assert_eq!(names(&fresh), names(&s));
        s.refresh();
        assert_eq!(s.model.last_recomputed, 0, "the next evaluation reuses every result");
        s.evaluations = 0;
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(names(&s), vec!["A".to_string(), "B".to_string()]);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(names(&s), vec!["Plate".to_string(), "B".to_string()]);
        assert_eq!(s.evaluations, 0, "undo and redo of a rename evaluate nothing");
        assert_eq!(meshes(&s), shown);
        // A later feature's body reference follows the rename without rebuilding geometry.
        run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["B"], "operation": "join", "keep_tools": true}));
        let shown = meshes(&s);
        s.evaluations = 0;
        run(&mut s, "body.rename", json!({"body": "B", "name": "Tool"}));
        assert_eq!(s.evaluations, 0);
        assert_eq!(meshes(&s), shown);
        assert!(names(&s).contains(&"Tool".to_string()));
    }

    /// #6287: one rename in a timeline of named body references used to rebuild every feature
    /// and replace every mesh, including the other bodies' meshes.
    #[test]
    fn renaming_a_body_with_downstream_references_keeps_every_mesh() {
        let mut s = Session::default();
        for i in 0..18 {
            run(
                &mut s,
                "solid.box",
                json!({"length": 40, "width": 30, "height": 10, "center": [50 * i, 0, 0], "operation": "new", "body_name": format!("Block{i}")}),
            );
        }
        for _ in 0..2 {
            for i in 0..18 {
                run(&mut s, "solid.move", json!({"bodies": [format!("Block{i}")], "translate": [0, 5, 0]}));
            }
        }
        assert_eq!(s.doc.features.len(), 54);
        let meshes = |s: &Session| s.model.state().bodies.iter().map(|b| b.mesh()).collect::<Vec<_>>();
        let looks = |s: &Session| {
            s.model.state().bodies.iter().map(|b| (b.name.clone(), (*solidcraft_doc::naming::face_names(b)).clone())).collect::<Vec<_>>()
        };
        let shown = meshes(&s);
        let before = looks(&s);
        let measurements = run(&mut s, "inspect.measure", json!({}))["total"].clone();
        assert!((measurements["volume_mm3"].as_f64().unwrap() - 216_000.0).abs() < 1e-6);
        s.evaluations = 0;
        run(&mut s, "body.rename", json!({"body": "Block0", "name": "Bracket"}));
        assert_eq!(s.evaluations, 0, "renaming references must not evaluate the timeline");
        let after = looks(&s);
        assert_eq!(after[0].0, "Bracket");
        let mut fresh = Session::new((*s.doc).clone());
        fresh.refresh();
        assert_eq!(looks(&fresh), after, "the same bodies and face names as rebuilding");
        assert_eq!(run(&mut fresh, "inspect.measure", json!({}))["total"], measurements);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(looks(&s), before);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(looks(&s), after);
        assert_eq!(s.evaluations, 0, "undo and redo must also retain the evaluated model");
        assert!(shown.iter().zip(meshes(&s)).all(|(a, b)| std::sync::Arc::ptr_eq(a, &b)), "every body retains its display mesh");
    }

    #[test]
    fn a_body_rename_with_changed_dimensions_still_evaluates() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
        run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [5, 0, 0]}));
        let before = s.doc.clone();
        let model = s.model.clone();
        run(&mut s, "body.rename", json!({"body": "Block", "name": "Bracket"}));
        // An outside edit can include a rename and a geometry change together. It must not
        // take the rename shortcut merely because the later Move's body reference matches.
        let solidcraft_doc::FeatureKind::Box { height, .. } = &mut s.doc_mut().features[0].kind else { panic!("expected the box") };
        *height = "20".into();
        s.model = model;
        s.evaluations = 0;
        s.refresh_from(&before, false);
        assert_eq!(s.evaluations, 1);
        assert_eq!(names(&s), ["Bracket"]);
        let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 24_000.0).abs() < 1e-6, "the changed height must be evaluated: {volume}");
    }

    #[test]
    fn renaming_a_body_leaves_other_text_with_its_name_alone() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        let body = names(&s)[0].clone();
        run(&mut s, "solid.move", json!({"bodies": [body.clone()], "translate": [0, 0, 5]}));
        // Sketch text that happens to spell the body's name is not a reference to it.
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Label"}));
        run(&mut s, "sketch.text", json!({"text": body.clone(), "at": [30, 30], "height": 5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "body.rename", json!({"body": body.clone(), "name": "Lid"}));
        let kind = |name: &str| serde_json::to_value(&s.doc.find_feature(name).unwrap().kind).unwrap();
        let label = kind("Label").to_string();
        assert!(label.contains(&format!("\"{body}\"")) && !label.contains("\"Lid\""), "{label}");
        let moved = s.doc.features.iter().find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Move { bodies, .. } => Some(bodies.clone()),
            _ => None,
        });
        assert_eq!(moved, Some(vec![solidcraft_doc::BodyName::from("Lid")]), "the move follows the rename");
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
    }

    #[test]
    fn redefined_sketch_moves_its_extrude() {
        let mut s = Session::default();
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5}));
        let zmax = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["bbox"]["max"][2].as_f64().unwrap();
        assert!((zmax(&mut s) - 5.0).abs() < 1e-6);
        run(&mut s, "sketch.redefine", json!({"sketch": sk, "plane": "XZ"}));
        let z = zmax(&mut s);
        assert!(z.abs() < 1e-6, "positive sketch Y on XZ extends toward -Z: {z}");
        let ymin = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"]["min"][2].as_f64().unwrap();
        assert!((ymin + 20.0).abs() < 1e-6);
        assert!(s.execute("sketch.redefine", &json!({"sketch": sk, "plane": "nope"})).is_err());
        assert!(s.execute("sketch.redefine", &json!({"sketch": 999, "plane": "XY"})).is_err());
    }

    /// #42977: a sketch put on a plane 500 above the plate it keeps a part of leaves nothing of the
    /// plate, and the later extrude fails. The reply names it, with the error the timeline shows; put
    /// back, or moved where the extrude still builds, nothing is named.
    #[test]
    fn redefining_a_sketch_names_the_later_extrude_it_makes_fail() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sk"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [20, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        let keep = json!({"sketch": "Sk", "distance": 10, "operation": "intersect", "targets": ["Plate"], "name": "Keep"});
        let keep = run(&mut s, "solid.extrude", keep)["feature"].as_u64().unwrap();
        let mut at = |offset: u32| {
            let reply = run(&mut s, "sketch.redefine", json!({"sketch": "Sk", "plane": "XY", "offset": offset}));
            (reply, s.model.result(keep).and_then(|r| r.error.clone()))
        };
        for (offset, breaks) in [(5, false), (500, true), (0, false)] {
            let (reply, error) = at(offset);
            assert_eq!(error.is_some(), breaks, "{offset}: {error:?}");
            let named = error.map(|error| json!([{"feature": "Keep", "error": error}]));
            assert_eq!(reply.get("failing"), named.as_ref(), "{offset}: {reply}");
        }
    }

    /// Moved onto a plane at an offset, a sketch's offset is an input as when the sketch is made
    /// there: it has a parameter name, so it can be changed by name, and the design opens as it
    /// was saved. Moved off it again, the name goes.
    #[test]
    fn a_sketch_redefined_onto_an_offset_names_the_offset() {
        let mut s = Session::default();
        let made = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "5 mm"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.finish", json!({}));
        assert_eq!(s.doc.feature(made).unwrap().param_names.len(), 1, "a sketch made at an offset names it");
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5}));
        let reopens = |s: &Session| {
            let saved = s.doc.to_json();
            assert_eq!(solidcraft_doc::Document::from_json(&saved).unwrap().to_json(), saved, "the design opens as it was saved");
        };
        run(&mut s, "sketch.redefine", json!({"sketch": sk, "plane": "XY", "offset": "10 mm"}));
        let names = s.doc.feature(sk).unwrap().param_names.clone();
        assert_eq!(names.len(), s.doc.feature(sk).unwrap().kind.inputs().len(), "{names:?}");
        assert_eq!(names.len(), 1, "the offset has a name");
        reopens(&s);
        run(&mut s, "parameters.change", json!({"name": names[0], "expression": "20 mm"}));
        let zmin = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"]["min"][2].as_f64().unwrap();
        assert!((zmin - 20.0).abs() < 1e-6, "{zmin}");
        run(&mut s, "sketch.redefine", json!({"sketch": sk, "plane": "XY"}));
        assert!(s.doc.feature(sk).unwrap().param_names.is_empty());
        reopens(&s);
    }

    /// #11467: a sketch drawn from the front on XZ faces the viewer (XZ turned about its x
    /// axis). Moved onto a plane offset from XZ, which faces the other way, it came out upside
    /// down and back to front; it keeps facing the viewer and stays upright now.
    #[test]
    fn redefined_sketch_keeps_facing_the_way_it_did() {
        let mut s = Session::default();
        run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 30, "name": "Front30"}));
        let sk = run(&mut s, "sketch.create", json!({"plane": "XZ", "flip": "x"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5}));
        let bbox = |s: &mut Session| {
            let m = run(s, "inspect.measure", json!({}));
            let b = &m["bodies"][0]["bbox"];
            let v = |k: &str, i: usize| b[k][i].as_f64().unwrap();
            [v("min", 1), v("max", 1), v("min", 2), v("max", 2)]
        };
        let near = |a: [f64; 4], b: [f64; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6);
        let before = bbox(&mut s);
        assert!(near(before, [-5.0, 0.0, 0.0, 20.0]), "{before:?}");

        let reply = run(&mut s, "sketch.redefine", json!({"sketch": sk, "plane": "Front30"}));
        assert_eq!(reply["flip"], "x", "{reply}");
        let after = bbox(&mut s);
        assert!(near(after, [25.0, 30.0, 0.0, 20.0]), "upright and still extruding toward the viewer: {after:?}");

        // Back onto XZ itself it is where it started, with no second turn piled on.
        let reply = run(&mut s, "sketch.redefine", json!({"sketch": sk, "plane": "XZ"}));
        assert_eq!(reply["flip"], "x", "{reply}");
        assert!(near(bbox(&mut s), before));

        // An explicit turn is taken as given.
        let reply = run(&mut s, "sketch.redefine", json!({"sketch": sk, "plane": "XZ", "flip": "y"}));
        assert_eq!(reply["flip"], "y", "{reply}");
        assert!(near(bbox(&mut s), [-5.0, 0.0, -20.0, 0.0]), "XZ turned about its y axis: sketch y along -Z");
        // A plane already facing the same way: nothing to turn.
        let reply = run(&mut s, "sketch.redefine", json!({"sketch": sk, "plane": {"origin": [0, 10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
        assert!(reply.get("flip").is_none(), "{reply}");
        assert!(near(bbox(&mut s), [5.0, 10.0, 0.0, 20.0]));

        // `flip: false` takes the new plane's own side, as before.
        let reply = run(&mut s, "sketch.redefine", json!({"sketch": sk, "plane": "Front30", "flip": false}));
        assert!(reply.get("flip").is_none(), "{reply}");
        assert!(near(bbox(&mut s), [30.0, 35.0, -20.0, 0.0]));
        assert!(s.execute("sketch.redefine", &json!({"sketch": sk, "plane": "XZ", "flip": "sideways"})).is_err());
    }

    #[test]
    fn redefined_sketch_keeps_facing_on_a_captured_foreign_plane() {
        use solidcraft_doc::{FeatureKind, PlaneRef};
        use solidcraft_geom::PlaneGeom;

        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Source", "grounded": false}));
        let plane = run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Foreign"}))["feature"].as_u64().unwrap();
        // The source plane points up locally and down in the destination sketch's frame.
        run(&mut s, "occurrence.move", json!({"occurrence": "Source:1", "axis": [1, 0, 0], "angle": "180 deg", "capture": true}));
        run(&mut s, "component.create", json!({"name": "Author", "parent": "root", "grounded": false}));
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 20]}));
        run(&mut s, "sketch.finish", json!({}));

        let reply = run(&mut s, "sketch.redefine", json!({"sketch": sketch, "plane": "Foreign"}));
        assert_eq!(reply["flip"], "x", "{reply}");
        let FeatureKind::Sketch { plane: PlaneRef::Flipped { base, about_y: false }, .. } = &s.doc.feature(sketch).unwrap().kind else {
            panic!("the sketch must store the flip around its captured plane");
        };
        assert!(matches!(base.as_ref(), PlaneRef::Construction { feature, placement: Some(_) } if feature.0 == plane));
        let state = s.model.state();
        let placed = state.sketch(sketch).unwrap().plane;
        assert!(placed.normal().z > 1.0 - 1e-6, "{placed:?}");
        assert!((placed.origin.z + 5.0).abs() < 1e-6, "{placed:?}");
    }

    /// #18260: a sketch redefined onto a plane parallel to the one it is on moves straight along
    /// the normal: the midplane between the box's two XY-parallel faces takes the world XY frame,
    /// so the sketch keeps its world XY and only its Z moves to the midplane.
    #[test]
    fn redefining_onto_a_parallel_midplane_keeps_the_world_xy() {
        use cad_values::Vec3;
        use solidcraft_geom::prelude::*;

        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
        run(&mut s, "construct.plane.midplane", json!({"a": {"face": [20, 15, 20]}, "b": {"face": [20, 15, 0]}, "name": "Mid"}));
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 7], "p1": [12, 13]}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[5, 7], [8, 11], [12, 13]]}));
        run(&mut s, "sketch.finish", json!({}));

        let world_points = |s: &Session| -> Vec<(String, Vec3)> {
            let state = s.model.state();
            let resolved = state.sketch(sk).unwrap();
            resolved.sketch.points.iter().map(|point| (point.id.clone(), resolved.plane.to_world(point.pos))).collect()
        };

        let before = world_points(&s);
        assert!(before.len() > 4, "the sketch has its four lines and its spline: {before:?}");
        run(&mut s, "sketch.redefine", json!({"sketch": sk, "plane": "Mid"}));
        let after = world_points(&s);
        assert_eq!(before.len(), after.len(), "the redefine keeps the sketch's points: {before:?} {after:?}");
        for ((id, before), (_, after)) in before.iter().zip(after.iter()) {
            assert!((after.x - before.x).abs() < 1e-9 && (after.y - before.y).abs() < 1e-9, "{id} keeps its world XY: {before:?} -> {after:?}");
            assert!((after.z - 10.0).abs() < 1e-9, "{id} moves up to the midplane: {before:?} -> {after:?}");
        }
    }

    /// The names of the design's features in timeline order.
    fn order(s: &Session) -> Vec<String> {
        s.doc.features.iter().map(|f| f.name.clone()).collect()
    }

    /// A sketch named `name` on `plane` holding one line from `a` to `b`; returns the line's id.
    fn line_sketch(s: &mut Session, name: &str, plane: Value, a: [f64; 2], b: [f64; 2]) -> String {
        run(s, "sketch.create", json!({"plane": plane, "name": name}));
        let line = run(s, "sketch.line", json!({"points": [a, b]}))["curves"][0].as_str().unwrap().to_string();
        run(s, "sketch.finish", json!({}));
        line
    }

    #[test]
    fn redefine_onto_a_plane_built_from_a_later_sketch_moves_the_sketch_after_that_plane() {
        // #14675: Plane5 is a plane along a line of Sketch5, which comes after Sketch4. Redefine
        // used to fail with "unknown sketch <id of Sketch5>"; it now moves Sketch4 after Plane5.
        let mut s = Session::default();
        line_sketch(&mut s, "Sketch4", json!("XY"), [0.0, 0.0], [10.0, 0.0]);
        let path = line_sketch(&mut s, "Sketch5", json!("XZ"), [0.0, 0.0], [0.0, 40.0]);
        run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "Sketch5", "curve": path}, "t": 0.5, "name": "Plane5"}));
        let before = order(&s);
        assert_eq!(before, ["Sketch4", "Sketch5", "Plane5"]);
        let out = run(&mut s, "sketch.redefine", json!({"sketch": "Sketch4", "plane": "Plane5"}));
        assert_eq!(order(&s), ["Sketch5", "Plane5", "Sketch4"]);
        let note = out["note"].as_str().unwrap_or_default();
        assert!(note.contains("Sketch4 moved after Plane5"), "{out}");
        let plane = s.doc.find_feature("Plane5").unwrap().id;
        let solidcraft_doc::FeatureKind::Sketch { plane: on, .. } = &s.doc.find_feature("Sketch4").unwrap().kind else { panic!("a sketch") };
        // Facing the other way, the plane is turned so the sketch keeps facing the way it did.
        let on = match on {
            solidcraft_doc::PlaneRef::Flipped { base, .. } => base.as_ref(),
            on => on,
        };
        assert!(matches!(on, solidcraft_doc::PlaneRef::Construction { feature, .. } if feature.0 == plane), "{on:?}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "every feature builds");
        // One undo puts both the order and the plane back.
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(order(&s), before);
        assert!(matches!(
            &s.doc.find_feature("Sketch4").unwrap().kind,
            solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Origin { .. }, .. }
        ));
        // A later plane the sketch can use where it is (built from nothing in the model) moves
        // nothing, as before.
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 25, "name": "Shelf"}));
        let before = order(&s);
        let out = run(&mut s, "sketch.redefine", json!({"sketch": "Sketch4", "plane": "Shelf"}));
        assert_eq!(order(&s), before);
        assert!(out["note"].is_null(), "{out}");
    }

    #[test]
    fn redefine_onto_a_later_plane_that_uses_the_sketch_says_why_it_cannot() {
        // A plane along the sketch's own line: the sketch can't come after it.
        let mut s = Session::default();
        let own = line_sketch(&mut s, "Sketch4", json!("XY"), [0.0, 0.0], [10.0, 0.0]);
        run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "Sketch4", "curve": own}, "t": 0.5, "name": "Plane5"}));
        let before = order(&s);
        let e = s.execute("sketch.redefine", &json!({"sketch": "Sketch4", "plane": "Plane5"})).unwrap_err().to_string();
        assert!(e.contains("Plane5") && e.contains("uses Sketch4") && !e.contains("unknown sketch"), "{e}");
        assert_eq!(order(&s), before, "nothing moved");
        // A feature after the sketch that the move would break is named.
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sketch4"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Sketch4", "distance": 5, "name": "Extrude1"}));
        let path = line_sketch(&mut s, "Sketch5", json!("XZ"), [0.0, 0.0], [0.0, 40.0]);
        run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "Sketch5", "curve": path}, "t": 0.5, "name": "Plane5"}));
        let before = order(&s);
        let e = s.execute("sketch.redefine", &json!({"sketch": "Sketch4", "plane": "Plane5"})).unwrap_err().to_string();
        assert!(e.contains("Plane5") && e.contains("comes after Sketch4") && e.contains("Extrude1"), "{e}");
        assert_eq!(order(&s), before, "nothing moved");
    }

    #[test]
    fn redefine_onto_a_later_plane_ignores_features_that_failed_before_and_keeps_the_history_marker() {
        // A feature that already failed before the redefine is not one the move breaks.
        let mut s = Session::default();
        line_sketch(&mut s, "Sketch4", json!("XY"), [0.0, 0.0], [10.0, 0.0]);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SketchA"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [50, 0], "p1": [60, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "SketchA", "distance": 5, "name": "ExtrudeA"}));
        run(&mut s, "timeline.reorder", json!({"feature": "ExtrudeA", "position": 1, "allow_errors": true}));
        let path = line_sketch(&mut s, "Sketch5", json!("XZ"), [0.0, 0.0], [0.0, 40.0]);
        run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "Sketch5", "curve": path}, "t": 0.5, "name": "Plane5"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-60, 0, 0], "name": "Box"}));
        assert_eq!(order(&s), ["Sketch4", "ExtrudeA", "SketchA", "Sketch5", "Plane5", "Box"]);
        let failed = |s: &Session| -> Vec<String> { s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.clone()).collect() };
        assert_eq!(failed(&s), ["ExtrudeA"]);
        // The history marker before Box stays there: Box is still rolled back afterwards.
        run(&mut s, "timeline.rollback", json!({"position": 5}));
        run(&mut s, "sketch.redefine", json!({"sketch": "Sketch4", "plane": "Plane5"}));
        assert_eq!(order(&s), ["ExtrudeA", "SketchA", "Sketch5", "Plane5", "Sketch4", "Box"]);
        assert_eq!(s.doc.marker, Some(5));
        assert_eq!(failed(&s), ["ExtrudeA"]);
        // With the sketch and the plane both rolled back, a rolled-back feature the move would
        // break still refuses the move.
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sketch4"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Sketch4", "distance": 5, "name": "Extrude1"}));
        let path = line_sketch(&mut s, "Sketch5", json!("XZ"), [0.0, 0.0], [0.0, 40.0]);
        run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "Sketch5", "curve": path}, "t": 0.5, "name": "Plane5"}));
        run(&mut s, "timeline.rollback", json!({"position": 0}));
        let before = order(&s);
        let e = s.execute("sketch.redefine", &json!({"sketch": "Sketch4", "plane": "Plane5"})).unwrap_err().to_string();
        assert!(e.contains("Extrude1"), "{e}");
        assert_eq!(order(&s), before, "nothing moved");
        assert_eq!(s.doc.marker, Some(0));
    }

    #[test]
    fn redefine_onto_a_later_plane_rejects_ambiguous_author_path_before_reordering() {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Part", "parent": 0}));
        let first = part["occurrence"].as_u64().unwrap();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sketch4"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Sketch4", "distance": 5, "name": "Extrude1"}));
        let path = line_sketch(&mut s, "Sketch5", json!("XZ"), [0.0, 0.0], [0.0, 40.0]);
        run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "Sketch5", "curve": path}, "t": 0.5, "name": "Plane5"}));
        run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [20, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let before = order(&s);

        let err = s.execute("sketch.redefine", &json!({"sketch": "Sketch4", "plane": "Plane5"})).unwrap_err().to_string();
        assert!(err.contains("sketch author placement is ambiguous"), "{err}");
        assert!(!err.contains("Extrude1") && !err.contains("comes after"), "{err}");
        assert_eq!(order(&s), before, "nothing moved");

        let err = s.execute("sketch.redefine", &json!({"sketch": "Sketch4", "plane": "Plane5", "author_path": [999_999]})).unwrap_err().to_string();
        assert!(err.contains("the placement no longer exists"), "{err}");
        assert!(!err.contains("Extrude1") && !err.contains("comes after"), "{err}");
        assert_eq!(order(&s), before, "nothing moved");

        // With a valid author_path, validation succeeds and the later-plane reorder check runs.
        let err = s.execute("sketch.redefine", &json!({"sketch": "Sketch4", "plane": "Plane5", "author_path": [first]})).unwrap_err().to_string();
        assert!(err.contains("Plane5") && err.contains("comes after Sketch4") && err.contains("Extrude1"), "{err}");
        assert_eq!(order(&s), before, "nothing moved");
    }

    #[test]
    fn redefine_onto_a_later_plane_rejects_invalid_frame_before_reordering() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sketch4"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Sketch4", "distance": 5, "name": "Extrude1"}));
        let path = line_sketch(&mut s, "Sketch5", json!("XZ"), [0.0, 0.0], [0.0, 40.0]);
        run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "Sketch5", "curve": path}, "t": 0.5, "name": "Plane5"}));
        let before = order(&s);

        // Rejected by PlaneFrame::deserialize at contract check time.
        let err = s.execute("sketch.redefine", &json!({"sketch": "Sketch4", "plane": "Plane5", "frame": "bogus"})).unwrap_err().to_string();
        assert!(err.contains("`frame` must be \"world\" or \"component\""), "{err}");
        assert!(!err.contains("Extrude1") && !err.contains("comes after"), "{err}");
        assert_eq!(order(&s), before, "nothing moved");

        // Passes contract check, rejected by super::sketch::plane_frame before later_plane/redefine_after.
        let err = s.execute("sketch.redefine", &json!({"sketch": "Sketch4", "plane": "Plane5", "frame": "component"})).unwrap_err().to_string();
        assert!(err.contains("`frame` is for an explicit plane {origin, x_dir, y_dir}"), "{err}");
        assert!(!err.contains("Extrude1") && !err.contains("comes after"), "{err}");
        assert_eq!(order(&s), before, "nothing moved");
    }

    #[test]
    fn design_units_change_without_moving_geometry() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
        let vol = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        let v0 = vol(&mut s);
        run(&mut s, "document.units", json!({"units": "in"}));
        assert_eq!(s.doc.units, "in");
        assert!((vol(&mut s) - v0).abs() < 1e-6, "feature inputs keep their millimetres");
        assert!(s.execute("document.units", &json!({"units": "furlong"})).is_err());
        // A unit-less parameter used as a length keeps its millimetres; a plain count stays a number.
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "5", "unit": ""}));
        run(&mut s, "parameters.add", json!({"name": "n", "expression": "3", "unit": ""}));
        run(&mut s, "solid.box", json!({"length": "w", "width": 10, "height": 5}));
        let b = s.model.state().bodies[0].name.clone();
        run(&mut s, "solid.pattern.rectangular", json!({"bodies": [b], "dir1": [1, 0, 0], "count1": "n", "spacing1": 20}));
        let v0 = vol(&mut s);
        let r = run(&mut s, "document.units", json!({"units": "cm"}));
        assert!((vol(&mut s) - v0).abs() < 1e-6, "{r}");
        assert!(s.doc.param("n").is_some_and(|p| p.expr == "3"), "the count stays bare");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.units, "mm");
    }

    /// A units value the command cannot use is refused with what is wrong with it and the units it
    /// takes: a number, a list or a flag is not text (it used to be called missing), and a unit
    /// in the wrong letter case or with a space is named back as it was typed.
    #[test]
    fn a_design_units_value_that_cannot_be_used_is_refused_naming_the_cause_and_the_units() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
        let (undo, units) = (s.undo.len(), s.doc.units.clone());
        let refused =
            |s: &mut Session, p: Value| s.execute("document.units", &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
        for (given, cause) in [
            (json!({}), "is required"),
            (json!({"units": null}), "(it is null)"),
            (json!({"units": 5}), "(it is a number)"),
            (json!({"units": true}), "(it is a true or false value)"),
            (json!({"units": ["in"]}), "(it is a list)"),
            (json!({"units": {"in": 1}}), "(it is an object)"),
            (json!({"units": "MM"}), "(not `MM`)"),
            (json!({"units": " mm"}), "(not ` mm`)"),
            (json!({"units": "furlong"}), "(not `furlong`)"),
            (json!({"units": ""}), "(not ``)"),
        ] {
            let message = refused(&mut s, given.clone());
            assert!(message.contains(cause), "{given}: {message}");
            assert!(cause == "is required" || message.contains("mm, cm, m, in, ft"), "the units it takes: {given}: {message}");
        }
        let long = refused(&mut s, json!({"units": "x".repeat(5000)}));
        assert!(long.len() < 300, "a long value is not echoed whole: {} bytes", long.len());
        assert_eq!((s.undo.len(), s.doc.units.clone()), (undo, units), "a refusal changes nothing");
        run(&mut s, "document.units", json!({"units": "in"}));
        assert_eq!(s.doc.units, "in");
    }

    /// A sum or a parameter with no unit typed straight into a feature is a length in the
    /// design's units: sizes, positions and a sketch text's height stay when the units change.
    #[test]
    fn a_sum_typed_without_a_unit_keeps_its_size_when_the_design_units_change() {
        for (from, to) in [("mm", "in"), ("in", "mm")] {
            let mut s = Session::default();
            run(&mut s, "document.units", json!({"units": from}));
            run(&mut s, "parameters.add", json!({"name": "w", "expression": "5", "unit": ""}));
            run(&mut s, "solid.box", json!({"length": "10/2", "width": "w+1", "height": "=2*3", "corner": ["w", 0, 0]}));
            // A sketch text's height and a point's place; typed in a millimetre design, where
            // the command and a later rebuild read them alike.
            if from == "mm" {
                run(&mut s, "sketch.create", json!({"plane": "XY"}));
                run(&mut s, "sketch.text", json!({"text": "A", "at": [0, 0], "height": "w"}));
                run(&mut s, "sketch.point", json!({"point": ["w", "w"]}));
                run(&mut s, "sketch.finish", json!({}));
            }
            let shape = |s: &mut Session| {
                let bbox = run(s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
                let top = s
                    .doc
                    .features
                    .iter()
                    .filter_map(|f| match &f.kind {
                        solidcraft_doc::FeatureKind::Sketch { sketch, .. } => Some(sketch.points.iter().map(|p| p.pos.y).fold(0.0, f64::max)),
                        _ => None,
                    })
                    .sum::<f64>();
                format!("{bbox} {top:.6}")
            };
            let before = shape(&mut s);
            run(&mut s, "document.units", json!({"units": to}));
            assert_eq!(shape(&mut s), before, "{from} to {to}");
        }
    }

    /// A number that is a length inside a product, a function or a branch keeps its size when the units change, on a
    /// typed sketch point too. A length no unit can be written into keeps its text, and the reply names it and its feature.
    #[test]
    fn a_length_with_a_bare_number_inside_keeps_its_size_when_the_design_units_change() {
        let sizes = |s: &mut Session| -> Vec<f64> {
            let bbox = run(s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
            (0..3).map(|k| bbox["max"][k].as_f64().unwrap() - bbox["min"][k].as_f64().unwrap()).collect()
        };
        // As the model has it. The position stored with the sketch was worked out in mm when the point was typed.
        let point = |s: &Session| -> f64 {
            let state = s.model.state();
            state.sketch(s.doc.features[0].id).unwrap().sketch.points.iter().map(|p| p.pos.x).fold(0.0, f64::max)
        };
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "in"}));
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.point", json!({"point": ["max(w, 3)", 0]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.box", json!({"length": "w + 2*3", "width": "max(w, 1)", "height": "if(gt(w, 1), w, 2)", "name": "Box"}));
        let was = (sizes(&mut s), point(&s));
        assert!(was.0.iter().zip([162.4, 25.4, 50.8]).all(|(a, b)| (a - b).abs() < 1e-6) && (was.1 - 76.2).abs() < 1e-6, "{was:?}");
        let r = run(&mut s, "document.units", json!({"units": "mm"}));
        let now = (sizes(&mut s), point(&s));
        assert!(now.0.iter().zip(&was.0).all(|(a, b)| (a - b).abs() < 1e-6) && (now.1 - was.1).abs() < 1e-6, "{now:?}");
        assert_eq!(r, json!({"units": "mm", "kept": []}), "nothing to say");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.units, "in");
        run(&mut s, "solid.box", json!({"length": "round(3*w)", "width": "1/4", "height": "1", "corner": [500, 0, 0], "name": "Rounded"}));
        let r = run(&mut s, "document.units", json!({"units": "cm"}));
        let warning = r["warning"].as_str().unwrap_or_default();
        assert!(warning.contains("`round(3*w)` of Rounded;") && !warning.contains("Box"), "{r}");
    }

    /// A parameter that is a number or an area, and adds a plain number to a length, follows the design's unit: it
    /// changes what uses it, and the reply names both. A length has its own unit and keeps its value. One that
    /// nothing uses, or whose numbers have units, is not named.
    #[test]
    fn a_change_of_units_names_the_parameters_that_read_a_plain_number_in_it() {
        let length = |s: &mut Session| {
            let bbox = run(s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
            bbox["max"][0].as_f64().unwrap() - bbox["min"][0].as_f64().unwrap()
        };
        for (expression, unit, by, mm, inch) in [
            ("(w + 1) / 1 mm", "", "q * 1 mm", 6.0, 30.4),
            ("max(w, 1) / 1 mm", "", "q * 1 mm", 5.0, 25.4),
            ("w * (w + 1)", "mm²", "q / 1 mm", 30.0, 152.0),
            ("w + 1", "mm", "q", 6.0, 6.0),
            ("(w + 1 mm) / 1 mm", "", "q * 1 mm", 6.0, 6.0),
        ] {
            let mut s = Session::default();
            run(&mut s, "parameters.add", json!({"name": "w", "expression": "5 mm"}));
            for name in ["p", "unused"] {
                run(&mut s, "parameters.add", json!({"name": name, "expression": expression, "unit": unit}));
            }
            // The box uses it through another parameter.
            run(&mut s, "parameters.add", json!({"name": "q", "expression": "p", "unit": unit}));
            run(&mut s, "solid.box", json!({"length": by, "width": "5 mm", "height": "5 mm", "name": "Box"}));
            assert!((length(&mut s) - mm).abs() < 1e-6, "{expression}: {}", length(&mut s));
            let r = run(&mut s, "document.units", json!({"units": "in"}));
            assert!((length(&mut s) - inch).abs() < 1e-6, "{expression}: {}", length(&mut s));
            let warning = r["warning"].as_str().unwrap_or_default();
            let named = format!("`{expression}` of the parameter p (used by Box)");
            assert_eq!(warning.contains(&named), mm != inch, "{expression}: {r}");
            assert!(!warning.contains("unused") && warning.is_empty() == (mm == inch), "{expression}: {r}");
        }
    }

    /// #43637: an equation curve whose plain numbers are lengths follows the design's unit, and the reply names its
    /// sketch. One whose lengths have a unit, are parameters, or were marked with a unit as it was pasted is not named.
    #[test]
    fn a_change_of_units_names_the_equation_curves_it_resizes() {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "in"}));
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
        for (name, x, y) in [
            ("Plain", "2*cos(t)", "sin(t)"),
            ("Given", "2 in*cos(t)", "1 in*sin(t)"),
            ("Driven", "2*w*cos(t)", "w*sin(t)"),
            ("Marked", "2*cos(t)", "sin(t)"),
        ] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
            run(&mut s, "sketch.equation_curve", json!({"x": x, "y": y, "start": 0, "end": 360}));
            run(&mut s, "sketch.finish", json!({}));
        }
        let marked = s.doc.find_feature("Marked").unwrap().id;
        s.doc_mut().sketch_mut(marked).unwrap().equations[0].units = Some("in".into());
        s.refresh();
        let widths = |s: &Session| -> Vec<f64> {
            let state = s.model.state();
            let reach = |id: u64| state.sketch(id).unwrap().sketch.points.iter().map(|p| p.pos.x).fold(0.0, f64::max);
            s.doc.features.iter().map(|f| reach(f.id)).collect()
        };
        let near = |got: &[f64], want: [f64; 4]| got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
        assert!(near(&widths(&s), [50.8, 50.8, 20.0, 50.8]), "{:?}", widths(&s));
        let r = run(&mut s, "document.units", json!({"units": "mm"}));
        assert!(near(&widths(&s), [2.0, 50.8, 20.0, 50.8]), "{:?}", widths(&s));
        let warning = r["warning"].as_str().unwrap_or_default();
        assert!(warning.contains(": the equation curve of Plain; give the numbers a unit"), "{r}");
    }

    /// A direction's components have no unit: one typed as a sum or a parameter is not given
    /// the design's old one.
    #[test]
    fn a_direction_typed_as_a_sum_stays_unitless_when_the_design_units_change() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "n", "expression": "1", "unit": ""}));
        run(&mut s, "solid.cylinder", json!({"diameter": "4 mm", "height": "5 mm", "axis": ["n", 0, "1+0"]}));
        let before = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
        run(&mut s, "document.units", json!({"units": "in"}));
        assert_eq!(run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"], before);
        let axis = s.doc.features.last().unwrap().kind.placement_exprs();
        assert!(axis.contains(&"n") && axis.contains(&"1+0"), "{axis:?}");
    }

    #[test]
    fn a_bare_width_keeps_its_inches_when_the_design_goes_metric() {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "in"}));
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "2", "unit": ""}));
        run(&mut s, "solid.box", json!({"length": 10, "width": "w", "height": 5}));
        let width = |s: &mut Session| {
            let b = &run(s, "inspect.measure", json!({}))["bodies"][0]["bbox"];
            b["max"][1].as_f64().unwrap() - b["min"][1].as_f64().unwrap()
        };
        assert!((width(&mut s) - 50.8).abs() < 1e-6, "2 in an inch design");
        let r = run(&mut s, "document.units", json!({"units": "mm"}));
        assert!((width(&mut s) - 50.8).abs() < 1e-6, "still 50.8 mm: {r}");
        assert_eq!(r["kept"], json!(["w"]));
        assert_eq!(s.doc.param("w").map(|p| p.expr.as_str()), Some("2 in"));
    }

    /// A decimal comma, a mixed number and a formula's `=` are bare numbers as much as `12.5` is:
    /// a width typed that way keeps its millimetres when the design goes to inches.
    #[test]
    fn a_bare_width_typed_with_a_comma_or_as_a_fraction_keeps_its_millimetres() {
        for typed in ["12,5", "=12.5", "12 1/2"] {
            let mut s = Session::default();
            run(&mut s, "parameters.add", json!({"name": "w", "expression": typed, "unit": ""}));
            run(&mut s, "solid.box", json!({"length": "w", "width": 10, "height": 10}));
            let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
            assert!((volume(&mut s) - 1250.0).abs() < 1e-6, "{typed}");
            let r = run(&mut s, "document.units", json!({"units": "in"}));
            assert_eq!(r["kept"], json!(["w"]), "{typed}");
            assert_eq!(s.doc.param("w").map(|p| p.expr.clone()), Some(format!("{typed} mm")));
            assert!((volume(&mut s) - 1250.0).abs() < 1e-6, "{typed}: still 12.5 mm long");
        }
    }

    #[test]
    fn applying_a_named_view_or_camera_moves_the_view() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10}));
        run(&mut s, "view.save", json!({"name": "Photo", "camera": {"target": [1, 2, 3], "yaw": 0.5, "pitch": -0.6, "distance": 150}}));
        let undo = s.undo.len();
        assert!(s.camera.is_none());
        let r = run(&mut s, "view.apply", json!({"view": "Photo"}));
        let c = s.camera.expect("a camera for the view");
        assert_eq!((c.target, c.yaw, c.pitch, c.distance), (cad_values::Vec3::new(1.0, 2.0, 3.0), 0.5, -0.6, 150.0));
        assert_eq!(r["camera"]["yaw"], 0.5);
        // A standard view looks from its direction and frames the model.
        run(&mut s, "view.apply", json!({"view": "top"}));
        let c = s.camera.expect("a camera for the top view");
        assert!((c.pitch - std::f64::consts::FRAC_PI_2).abs() < 1e-3 && (c.target.x - 20.0).abs() < 1e-6, "{c:?}");
        let r = run(&mut s, "view.apply", json!({"camera": {"target": [0, 0, 0], "yaw": 1, "pitch": 0.2, "distance": 80, "fov": 0.5, "roll": 1.0}}));
        assert_eq!(s.camera.map(|c| (c.yaw, c.distance, c.fov, c.roll)), Some((1.0, 80.0, 0.5, 1.0)));
        assert_eq!(r["camera"]["roll"], 1.0);
        for (roll, expected) in [(f64::MAX, std::f64::consts::PI), (-f64::MAX, -std::f64::consts::PI)] {
            let r = run(&mut s, "view.apply", json!({"camera": {"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 80, "roll": roll}}));
            assert_eq!(r["camera"]["roll"], expected);
            assert_eq!(s.camera.map(|c| c.roll), Some(expected));
        }
        assert_eq!(s.undo.len(), undo, "view state, not an undo step");
        for p in [
            json!({}),
            json!({"view": "Nope"}),
            json!({"view": "Photo", "camera": {"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 1}}),
            json!({"camera": {"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 0}}),
            json!({"camera": "x"}),
        ] {
            assert!(s.execute("view.apply", &p).is_err(), "{p}");
        }
    }

    #[test]
    fn applying_a_camera_rejects_up() {
        let mut s = Session::default();
        run(&mut s, "view.apply", json!({"view": "front"}));
        let before = serde_json::to_value(s.camera).unwrap();
        let err = s.execute("view.apply", &json!({"camera": {"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 80, "up": "y"}})).unwrap_err();
        let message = err.to_string();
        assert!(message.contains("up") && message.contains("design") && message.contains("settings"), "{message}");
        assert_eq!(serde_json::to_value(s.camera).unwrap(), before);
    }

    /// A camera given by the point it looks from (`eye`, `target`, `up`) turns to that view: the
    /// standard views come out the same as by name, the reply's angles replay it, and in a design
    /// with its own frame it is the same world view. A refused one leaves the view alone.
    #[test]
    fn applying_a_camera_by_its_eye_looks_from_that_point() {
        use cad_values::Vec3;
        use solidcraft_viewport::vec::Vec3Ops;
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
        let r = run(&mut s, "view.apply", json!({"camera": {"eye": [200, -200, 150], "target": [0, 0, 0]}}));
        let c = s.camera.expect("a camera from the eye");
        assert!(c.eye().dist(Vec3::new(200.0, -200.0, 150.0)) < 1e-9, "{c:?}");
        assert!((c.yaw + std::f64::consts::FRAC_PI_4).abs() < 1e-12 && (c.distance - 102_500.0_f64.sqrt()).abs() < 1e-9, "{c:?}");
        assert!(c.basis().1.dot(Vec3::Z) > 0.0 && c.roll == 0.0, "the screen's up leans to +Z: {c:?}");
        // The reply is the camera as angles, and replays the same view (without its `up` axis,
        // which `view.apply` leaves to the design settings).
        assert!(r["camera"]["yaw"].is_number() && r["camera"].get("eye").is_none(), "{r}");
        let mut replay = r["camera"].clone();
        replay.as_object_mut().unwrap().remove("up");
        run(&mut s, "view.apply", json!({"camera": replay}));
        assert!(s.camera.unwrap().eye().dist(c.eye()) < 1e-9);
        // Each standard view, looked at from its eye with its screen's up, is the same picture.
        for view in ["front", "back", "left", "right", "top", "bottom", "iso"] {
            run(&mut s, "view.apply", json!({"view": view}));
            let named = s.camera.unwrap();
            let (right, up, back) = named.basis();
            let [e, t] = [named.eye(), named.target].map(|p| [p.x, p.y, p.z]);
            run(&mut s, "view.apply", json!({"camera": {"eye": e, "target": t, "up": [up.x, up.y, up.z], "fov": named.fov}}));
            let by_eye = s.camera.unwrap();
            let (r2, u2, b2) = by_eye.basis();
            assert!(
                by_eye.eye().dist(named.eye()) < 1e-9 && r2.dist(right) < 1e-9 && u2.dist(up) < 1e-9 && b2.dist(back) < 1e-9,
                "{view}: {named:?} {by_eye:?}"
            );
        }
        // `up` turns the picture: from the front, +X up (its part along the line of sight left out).
        run(&mut s, "view.apply", json!({"camera": {"eye": [0, -100, 0], "target": [0, 0, 0], "up": [1, 0.3, 0]}}));
        assert!(s.camera.unwrap().basis().1.dist(Vec3::X) < 1e-9, "{:?}", s.camera);
        // A design with its own frame (FRONT is +X): the angles are in that frame, the view is the same.
        let mut right = solidcraft_viewport::Camera::default();
        right.set_view(solidcraft_viewport::StandardView::Right);
        run(&mut s, "view.frame", json!({"set": "front", "camera": right}));
        assert!(s.doc.view_frame.is_some());
        run(&mut s, "view.apply", json!({"camera": {"eye": [30, 40, 50], "target": [1, 2, 3]}}));
        let framed = s.camera.unwrap();
        assert_eq!(framed.frame, s.doc.view_frame);
        assert!(framed.eye().dist(Vec3::new(30.0, 40.0, 50.0)) < 1e-9 && framed.basis().1.dot(Vec3::Z) > 0.0, "{framed:?}");
        let before = serde_json::to_value(s.camera).unwrap();
        for (camera, says) in [
            (json!({"eye": [0, 0, 0], "target": [0, 0, 0]}), "away from"),
            (json!({"eye": [0, -1, 0], "target": [0, 0, 0], "yaw": 0}), "`yaw` is not read with `eye`"),
            (json!({"eye": [0, -1, 0], "target": [0, 0, 0], "distance": 5}), "`distance` is not read with `eye`"),
            (json!({"eye": [0, -1, 0], "target": [0, 0, 0], "frame": null}), "`frame` is not read with `eye`"),
            (json!({"eye": [0, -1, 0], "target": [0, 0, 0], "up": [0, 0, 1], "roll": 1}), "`up` or `roll`, not both"),
            (json!({"eye": [0, 0, 9], "target": [0, 0, 0], "up": [0, 0, 1]}), "along the line"),
            (json!({"eye": [0, -1, 0], "target": [0, 0, 0], "up": "z"}), "world direction"),
            (json!({"eye": [0, -1, 0], "target": [0, 0, 0], "up": [0, 0, 0]}), "along the line"),
            (json!({"eye": [0, -1], "target": [0, 0, 0]}), "`eye` must be a point"),
            (json!({"eye": [0, -1, 0]}), "`target` is required"),
            (json!({"eye": [0, -1, 0], "target": [0, 0, 0], "fov": -1}), "`fov` is -1, but must be a number"),
            (json!({"position": [0, -1, 0], "target": [0, 0, 0]}), "as `eye`"),
            (json!({"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 9, "up": [0, 0, 1]}), "`up` is not supported"),
        ] {
            let err = s.execute("view.apply", &json!({"camera": camera})).unwrap_err().to_string();
            assert!(err.contains(says), "{camera}: {err}");
            assert_eq!(serde_json::to_value(s.camera).unwrap(), before, "{camera}: a refused camera leaves the view alone");
        }
    }

    #[test]
    fn applying_orbit_angles_ignores_eye_and_position_metadata() {
        let mut s = Session::default();
        let mut camera = json!({"target":[0,0,0],"yaw":0.2,"pitch":0.3,"distance":100});
        let plain = run(&mut s, "view.apply", json!({"camera":camera}));
        camera["eye"] = json!("metadata");
        camera["position"] = json!([0, 0, 20]);
        assert_eq!(run(&mut s, "view.apply", json!({"camera":camera})), plain);
    }

    #[test]
    fn applying_a_camera_rejects_invalid_roll() {
        let mut s = Session::default();
        run(&mut s, "view.apply", json!({"view": "front"}));
        let before = serde_json::to_value(s.camera).unwrap();
        // Non-finite floating-point values serialize as null in JSON.
        for roll in [json!(f64::NAN), json!(f64::INFINITY), json!(f64::NEG_INFINITY), json!("NaN"), json!(true)] {
            let err =
                s.execute("view.apply", &json!({"camera": {"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 80, "roll": roll}})).unwrap_err();
            assert!(err.to_string().contains("roll"), "{err}");
            assert_eq!(serde_json::to_value(s.camera).unwrap(), before);
        }
    }

    /// The View angles popup (#6032) sets the view through `view.apply`: the readout's degrees are
    /// the camera's radians, named views read round numbers, and hostile angles never leave a
    /// camera past a pole or a NaN behind.
    #[test]
    fn applying_a_camera_by_view_angles_reads_back_and_refuses_hostile_pitch() {
        use solidcraft_viewport::ViewAngles;
        let mut s = Session::default();
        for (view, (yaw, pitch)) in
            [("front", (0.0, 0.0)), ("left", (90.0, 0.0)), ("right", (-90.0, 0.0)), ("back", (180.0, 0.0)), ("top", (0.0, 90.0))]
        {
            run(&mut s, "view.apply", json!({"view": view}));
            let a = s.camera.expect("a camera for the standard view").view_angles();
            assert!((a.yaw - yaw).abs() < 1e-3 && (a.pitch - pitch).abs() < 1e-3 && a.roll == 0.0, "{view}: {a:?}");
        }
        let typed = ViewAngles { yaw: -30.0, pitch: 15.0, roll: 5.0 };
        let cam = solidcraft_viewport::Camera::default().with_view_angles(typed).expect("finite angles");
        let p = json!({"camera": {"target": [0, 0, 0], "yaw": cam.yaw, "pitch": cam.pitch, "roll": cam.roll, "distance": 80}});
        run(&mut s, "view.apply", p);
        let a = s.camera.expect("the typed camera").view_angles();
        assert!((a.yaw - typed.yaw).abs() < 1e-9 && (a.pitch - typed.pitch).abs() < 1e-9 && (a.roll - typed.roll).abs() < 1e-9, "{a:?}");
        // Straight down is allowed (90° in radians may round a hair past π/2).
        run(&mut s, "view.apply", json!({"camera": {"target": [0, 0, 0], "yaw": 0, "pitch": 90.0_f64.to_radians(), "distance": 80}}));
        // Many turns of yaw are the same heading; the readout brings it into range.
        run(&mut s, "view.apply", json!({"camera": {"target": [0, 0, 0], "yaw": 1e300, "pitch": 0, "distance": 80}}));
        let a = s.camera.expect("a camera").view_angles();
        assert!(a.yaw.is_finite() && (-180.0..=180.0).contains(&a.yaw), "{a:?}");
        let before = serde_json::to_value(s.camera).unwrap();
        for pitch in [json!(2.0), json!(-1.6), json!(1e300), json!(-f64::MAX), json!(f64::NAN), json!("90"), json!(null)] {
            let err = s.execute("view.apply", &json!({"camera": {"target": [0, 0, 0], "yaw": 0, "pitch": pitch, "distance": 80}})).unwrap_err();
            assert!(err.to_string().contains("camera"), "{pitch}: {err}");
            assert_eq!(serde_json::to_value(s.camera).unwrap(), before, "a refused camera leaves the view alone");
        }
        for yaw in [json!(f64::NAN), json!(f64::INFINITY), json!("0")] {
            assert!(s.execute("view.apply", &json!({"camera": {"target": [0, 0, 0], "yaw": yaw, "pitch": 0, "distance": 80}})).is_err(), "{yaw}");
        }
    }

    #[test]
    fn named_views_are_saved_renamed_and_deleted() {
        let mut s = Session::default();
        let cam = json!({"target": [1, 2, 3], "yaw": 0.5, "pitch": 0.3, "distance": 100});
        assert_eq!(run(&mut s, "view.save", json!({"camera": cam}))["view"], "Named View1");
        run(&mut s, "view.save", json!({"camera": cam, "name": "Detail"}));
        run(&mut s, "view.rename", json!({"view": "Named View1", "name": "Overview"}));
        assert!(s.execute("view.rename", &json!({"view": "Overview", "name": "Detail"})).is_err());
        let back: solidcraft_doc::Document = serde_json::from_str(&serde_json::to_string(&*s.doc).unwrap()).unwrap();
        assert_eq!(back.named_views.len(), 2);
        assert_eq!(back.named_views[0].target.z, 3.0);
        run(&mut s, "view.delete", json!({"view": "Detail"}));
        assert_eq!(run(&mut s, "view.list", json!({}))["views"].as_array().unwrap().len(), 1);
        for p in [
            json!({}),
            json!({"camera": {"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": -1}}),
            json!({"camera": "x"}),
            // Beyond what a design file holds: the design would save and not open again.
            json!({"camera": {"target": [1e12, 0, 0], "yaw": 0, "pitch": 0, "distance": 100}}),
            json!({"camera": {"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 1e15}}),
        ] {
            assert!(s.execute("view.save", &p).is_err(), "{p}");
        }
        solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.named_views.len(), 2);
    }

    /// A view saved or renamed to a name `view.apply` reads as a standard view first is kept and
    /// listed, but cannot be restored by that name: the save and the rename say so (#30302).
    #[test]
    fn a_view_named_as_a_standard_view_says_it_cannot_be_restored() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
        let cam = json!({"target": [0, 0, 2], "yaw": 0.5, "pitch": 0.3, "distance": 60});
        let saved = run(&mut s, "view.save", json!({"name": "Top", "camera": cam}));
        let warning = saved["warning"].as_str().expect("a warning about the name");
        assert!(warning.contains("standard view") && warning.contains("`Top`"), "{warning}");
        assert_eq!(s.doc.named_views.len(), 1, "the view is kept all the same");
        // In any letter case.
        let saved = run(&mut s, "view.save", json!({"name": "iSo", "camera": cam.clone()}));
        assert!(saved["warning"].is_string(), "{saved}");
        // `home` is the design's Home view first, and the iso view without one.
        let saved = run(&mut s, "view.save", json!({"name": "home", "camera": cam.clone()}));
        assert!(saved["warning"].as_str().is_some_and(|w| w.contains("Home view")), "{saved}");
        // A name of its own is saved and restored without a word.
        let saved = run(&mut s, "view.save", json!({"name": "Plan", "camera": cam}));
        assert!(saved.get("warning").is_none(), "{saved}");
        run(&mut s, "view.apply", json!({"view": "Plan"}));
        let applied = s.camera.expect("the view is applied");
        assert!((applied.yaw - 0.5).abs() < 1e-9 && (applied.pitch - 0.3).abs() < 1e-9, "{applied:?}");
        // Renaming a view into a standard view's name says so too.
        let renamed = run(&mut s, "view.rename", json!({"view": "Plan", "name": "front"}));
        assert!(renamed["warning"].as_str().is_some_and(|w| w.contains("`front`")), "{renamed}");
        let renamed = run(&mut s, "view.rename", json!({"view": "front", "name": "Detail"}));
        assert!(renamed.get("warning").is_none(), "{renamed}");
    }

    /// A saved view keeps the roll and up axis through serialisation and restores them,
    /// while a design from before #18713 still reads as Z-up with no roll.
    #[test]
    fn named_view_restores_roll_and_up_after_reopening() {
        use solidcraft_viewport::UpAxis;

        let mut s = Session::default();
        let camera = json!({
            "target": [1, 2, 3], "yaw": 0.25, "pitch": -0.3,
            "distance": 150, "fov": 0.1, "roll": 0.6, "up": "y"
        });
        run(&mut s, "view.save", json!({"name": "Detail", "camera": camera}));
        let reopened = serde_json::from_str::<solidcraft_doc::Document>(&serde_json::to_string(&*s.doc).unwrap()).unwrap();
        assert_eq!(reopened.named_views[0].roll, 0.6);
        assert_eq!(reopened.named_views[0].up, UpAxis::Y);
        let mut restored = Session::new(reopened);
        run(&mut restored, "view.apply", json!({"view": "Detail"}));
        let applied = restored.camera.unwrap();
        assert_eq!((applied.yaw, applied.pitch, applied.roll, applied.up), (0.25, -0.3, 0.6, UpAxis::Y));

        let old = json!({"name":"Old","target":[0,0,0],"yaw":0,"pitch":0,"distance":100});
        let previous: solidcraft_doc::NamedView = serde_json::from_value(old).unwrap();
        assert_eq!((previous.roll, previous.up), (0.0, UpAxis::Z));
        for roll in [json!(null), json!("NaN")] {
            let invalid = json!({"camera":{"target":[0,0,0],"yaw":0,"pitch":0,"distance":100,"roll":roll}});
            assert!(s.execute("view.save", &invalid).is_err());
        }
    }

    /// The design keeps its own Home view (#19972): set from a camera, saved with the design,
    /// taken by `view.apply` home, undone in one step and reset to the iso view framing the model.
    #[test]
    fn a_named_view_the_camera_could_not_go_to_is_not_saved() {
        let fov_limit = "must be a number from 0 up to, but not including, π radians";
        // The same rule, naming the value and the limit, wherever a camera is saved, set as Home or applied.
        {
            let mut s = Session::default();
            for fov in [json!(-1), json!(std::f64::consts::PI), json!(4), json!(1e9)] {
                let camera = json!({"target": [0, 0, 0], "yaw": 0.5, "pitch": 0.2, "distance": 100, "fov": fov});
                for (id, p) in [
                    ("view.save", json!({"name": "A", "camera": camera})),
                    ("view.set_home", json!({"camera": camera})),
                    ("view.apply", json!({"camera": camera})),
                ] {
                    let e = s.execute(id, &p).unwrap_err().to_string();
                    assert!(e.contains(&format!("`fov` is {},", fov.as_f64().unwrap_or(f64::NAN))) && e.contains(fov_limit), "{id} {fov}: {e}");
                }
            }
            assert!(s.doc.named_views.is_empty() && s.doc.home_view.is_none());
            // A view an older file kept with such a field of view is refused naming it too.
            let old = json!({"name": "Old", "target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 100, "fov": 4.0});
            s.doc_mut().named_views.push(serde_json::from_value(old).unwrap());
            let e = s.execute("view.apply", &json!({"view": "Old"})).unwrap_err().to_string();
            assert!(e.contains("`fov` is 4,") && e.contains(fov_limit), "{e}");
            // A distance that is not positive is still a distance problem.
            let flat = json!({"name": "Flat", "camera": {"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 0, "fov": 4}});
            assert!(s.execute("view.save", &flat).unwrap_err().to_string().contains("positive distance"));
        }
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30}));
        // A field of view below 0 is a camera `view.apply` refuses, so it is refused here, not listed.
        let unusable = json!({"name": "Bad", "camera": {"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 100, "fov": -1}});
        let why = s.execute("view.save", &unusable).unwrap_err().to_string();
        assert!(why.contains("`fov` is -1,"), "{why}");
        assert!(s.doc.named_views.is_empty(), "nothing was saved");
        // The upper limit is named too: 3.5 is not below 0, yet the camera cannot go there.
        let too_wide = json!({"name": "Wide", "camera": {"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 100, "fov": 3.5}});
        let why = s.execute("view.save", &too_wide).unwrap_err().to_string();
        assert!(why.contains("`fov` is 3.5,") && why.contains("not including, π"), "{why}");
        assert!(s.doc.named_views.is_empty(), "nothing was saved");
        let ok = json!({"name": "Good", "camera": {"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 100, "fov": 0.5}});
        run(&mut s, "view.save", ok);
        let applied = run(&mut s, "view.apply", json!({"view": "Good"}));
        assert_eq!(applied["camera"]["fov"], 0.5);
        assert_eq!(run(&mut s, "view.list", json!({}))["views"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn the_home_view_is_set_saved_applied_and_reset() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30}));
        let framed = run(&mut s, "view.apply", json!({"view": "home"}))["camera"].clone();
        assert!(crate::view::home_view(&s).is_none());
        assert!(crate::find_command("view.reset_home").unwrap().allowed(&s).is_err(), "nothing to reset yet");
        let why = s.execute("view.reset_home", &json!({})).unwrap_err().to_string();
        assert!(why.contains("no Home view of its own"), "{why}");

        let camera = json!({"target": [1, 2, 3], "yaw": 0.25, "pitch": -0.3, "distance": 150, "fov": 0.1, "roll": 0.6, "up": "y"});
        let set = run(&mut s, "view.set_home", json!({"camera": camera}));
        assert_eq!(set["home"]["yaw"], 0.25);
        let applied = run(&mut s, "view.apply", json!({"view": "Home"}))["camera"].clone();
        assert_eq!(
            (&applied["yaw"], &applied["pitch"], &applied["distance"], &applied["roll"]),
            (&json!(0.25), &json!(-0.3), &json!(150.0), &json!(0.6))
        );
        // The standard views still frame the model, and the named views are untouched.
        assert_ne!(run(&mut s, "view.apply", json!({"view": "iso"}))["camera"], applied);
        assert!(s.doc.named_views.is_empty());

        let reopened = serde_json::from_str::<solidcraft_doc::Document>(&serde_json::to_string(&*s.doc).unwrap()).unwrap();
        let mut restored = Session::new(reopened);
        assert_eq!(run(&mut restored, "view.apply", json!({"view": "home"}))["camera"], applied);

        for p in [json!({}), json!({"camera": {"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": -1}}), json!({"camera": "x"})] {
            assert!(s.execute("view.set_home", &p).is_err(), "{p}");
        }
        let kept = s.doc.home_view.clone();
        let unusable = json!({"camera": {"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 100, "fov": -1}});
        assert!(s.execute("view.set_home", &unusable).is_err(), "a field of view below 0 is refused");
        assert_eq!(s.doc.home_view, kept, "and the Home kept so far stays");
        run(&mut s, "view.reset_home", json!({}));
        assert!(s.doc.home_view.is_none());
        assert_eq!(run(&mut s, "view.apply", json!({"view": "home"}))["camera"], framed);
        run(&mut s, "edit.undo", json!({}));
        assert!(crate::view::home_view(&s).is_some(), "reset is one undo step");
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.home_view.is_none(), "set is one undo step");
    }

    #[test]
    fn the_sketch_of_an_edited_feature_is_shown_without_changing_visibility() {
        for (command, params) in [("solid.extrude", json!({"distance": 5})), ("solid.revolve", json!({"axis": "y"}))] {
            let mut s = Session::default();
            let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 0], "p1": [4, 3]}));
            run(&mut s, "sketch.finish", json!({}));
            // Another sketch between them: the marker of the edit is not on the edited one's sketch.
            run(&mut s, "sketch.create", json!({"plane": "XZ"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 0], "p1": [4, 3]}));
            run(&mut s, "sketch.finish", json!({}));
            let mut params = params;
            params["sketch"] = json!(sketch);
            run(&mut s, command, params);
            run(&mut s, "timeline.roll_to", json!({"position": 2}));
            for explicitly in [None, Some(true), Some(false)] {
                if let Some(visible) = explicitly {
                    run(&mut s, "browser.visibility", json!({"items": [sketch], "visible": visible}));
                }
                let before = crate::view::sketch_shown(&s, sketch);
                assert_eq!(before, explicitly == Some(true), "{command} {explicitly:?}");
                let visibility = s.visibility.clone();
                s.feature_edit_sketch = Some(sketch);
                assert!(crate::view::sketch_shown(&s, sketch), "{command} {explicitly:?}");
                assert!(crate::view::sketch_shown(&s.scratch(), sketch), "{command} {explicitly:?}");
                s.feature_edit_sketch = None;
                assert_eq!(crate::view::sketch_shown(&s, sketch), before, "{command} {explicitly:?}");
                assert_eq!(s.visibility, visibility);
            }
        }
    }

    /// #7206, #7569: a sketch named after the body it makes. The name hides and shows the body,
    /// as the body's eye in the browser asks; the sketch, which the browser names by its id,
    /// still hides and shows by its id, and the body is left alone.
    #[test]
    fn a_body_hides_by_its_name_when_a_sketch_has_the_same_name() {
        let mut s = Session::default();
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "timeline.rename", json!({"feature": sketch, "name": "Deckel"}));
        run(&mut s, "solid.extrude", json!({"sketch": sketch, "distance": 5, "body_name": "Deckel"}));
        let r = run(&mut s, "browser.visibility", json!({"items": ["Deckel"], "visible": false}));
        assert_eq!(r["changed"], 1);
        assert_eq!(s.visibility.hidden_bodies, vec!["Deckel".to_string()]);
        assert!(s.visibility.hidden_sketches.is_empty(), "the sketch is not the item that changed");
        run(&mut s, "browser.visibility", json!({"items": ["Deckel"], "visible": true}));
        assert!(s.visibility.hidden_bodies.is_empty());
        // The sketch by its id: shown and hidden again, the body stays shown.
        run(&mut s, "browser.visibility", json!({"items": [sketch], "visible": true}));
        assert_eq!(s.visibility.shown_sketches, vec![sketch]);
        run(&mut s, "browser.visibility", json!({"items": [sketch], "visible": false}));
        assert_eq!(s.visibility.hidden_sketches, vec![sketch]);
        assert!(s.visibility.hidden_bodies.is_empty());
    }

    /// #9954: a sketch hidden and shown again before an Extrude uses it hides itself once the
    /// Extrude uses it, as a sketch never hidden does; shown after the Extrude, it stays shown.
    #[test]
    fn a_sketch_shown_before_an_extrude_hides_itself_once_the_extrude_uses_it() {
        let mut s = Session::default();
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "browser.visibility", json!({"items": [sketch], "visible": false}));
        run(&mut s, "browser.visibility", json!({"items": [sketch], "visible": true}));
        assert!(crate::view::sketch_shown(&s, sketch));
        run(&mut s, "solid.extrude", json!({"sketch": sketch, "distance": 10}));
        assert!(!crate::view::sketch_shown(&s, sketch), "the Extrude uses it: it hides itself");
        run(&mut s, "browser.visibility", json!({"items": [sketch], "visible": true}));
        assert!(crate::view::sketch_shown(&s, sketch), "shown on its own, it stays shown");
    }

    /// #12125: a sketch on a body face, right before the History marker, stayed drawn after its
    /// eye hid it, and hiding it again changed nothing. The user's hide wins over the marker; a
    /// sketch hidden only because a feature uses it is still shown at the marker (#5202).
    #[test]
    fn a_sketch_hidden_with_its_eye_stays_hidden_right_before_the_history_marker() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
        let sketch = run(&mut s, "sketch.create", json!({"plane": {"face": [10, 10, 20]}, "name": "OnTop"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [6, 6]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Later"}));
        run(&mut s, "timeline.roll_to", json!({"position": 2}));
        assert_eq!(s.doc.marker, Some(2), "the sketch is the last step before the marker");
        assert!(crate::view::sketch_shown(&s, sketch));
        run(&mut s, "browser.visibility", json!({"items": [sketch], "visible": false}));
        assert!(!crate::view::sketch_shown(&s, sketch), "hidden with its eye, it is not drawn at the marker");
        let d = run(&mut s, "document.inspect", json!({}));
        assert!(d["sketches"].as_array().unwrap().iter().all(|x| x["visible"] == false), "{d}");
        run(&mut s, "browser.visibility", json!({"items": [sketch], "visible": true}));
        assert!(crate::view::sketch_shown(&s, sketch));
        // Used by an Extrude placed at the marker, it hides itself; stepping back onto it shows it.
        run(&mut s, "solid.extrude", json!({"sketch": sketch, "distance": 2}));
        run(&mut s, "timeline.roll_to", json!({"position": "end"}));
        assert!(!crate::view::sketch_shown(&s, sketch), "the Extrude uses it");
        run(&mut s, "timeline.roll_to", json!({"position": 2}));
        assert!(crate::view::sketch_shown(&s, sketch), "a used sketch shows while it is the current step");
    }

    #[test]
    fn a_sheet_metal_flange_hides_its_sketch_as_an_extrude_does() {
        // #6804: the base flange's sketch stayed shown; its line on the plate's bottom edge then
        // took the Flange dialog's click and made a flat contour wall with no bend.
        let mut s = Session::default();
        let base = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-33.5, -37], "p1": [27.5, -7]}));
        run(&mut s, "sketch.finish", json!({}));
        let wall = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Wall"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 30]], "ids": ["l1", "l2"]}));
        run(&mut s, "sketch.finish", json!({}));
        assert!(crate::view::sketch_shown(&s, base) && crate::view::sketch_shown(&s, wall));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        assert!(!crate::view::sketch_shown(&s, base), "the base flange used its sketch");
        run(&mut s, "sheet.flange", json!({"sketch": "Wall", "curves": ["l1", "l2"], "distance": 20}));
        assert!(!crate::view::sketch_shown(&s, wall), "the contour flange used its sketch");
        let d = run(&mut s, "document.inspect", json!({}));
        assert!(d["sketches"].as_array().unwrap().iter().all(|x| x["visible"] == false), "{d}");
        assert_eq!(s.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SheetContour { .. })).count(), 1);
        // Shown on their own, or while their flange is edited, they are drawn again.
        s.feature_edit_sketch = Some(base);
        assert!(crate::view::sketch_shown(&s, base));
        s.feature_edit_sketch = None;
        run(&mut s, "browser.visibility", json!({"items": [wall], "visible": true}));
        assert!(crate::view::sketch_shown(&s, wall) && !crate::view::sketch_shown(&s, base));
    }

    #[test]
    fn a_hole_at_sketch_points_hides_its_sketch_as_an_extrude_does() {
        // #9082: a Hole's points sketch stayed shown, and its points were drawn in the holes. A
        // Single hole snapped to one point (#2110) leaves its sketch shown: it was placed on a face,
        // and a hidden sketch offers no points for the next one to snap to.
        let mut s = Session::default();
        let plate = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PlateSketch"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": plate, "distance": 6}));
        assert!(!crate::view::sketch_shown(&s, plate), "the Extrude used its sketch");
        let pts = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "HolePts", "offset": 6}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.point", json!({"point": [10, 10]}));
        run(&mut s, "sketch.point", json!({"point": [30, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        let spot = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Spot", "offset": 6}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.point", json!({"point": [20, 15], "id": "c"}));
        run(&mut s, "sketch.finish", json!({}));
        assert!(crate::view::sketch_shown(&s, pts) && crate::view::sketch_shown(&s, spot), "unused sketches are shown");
        run(&mut s, "solid.hole", json!({"sketch": "HolePts", "diameter": 3, "name": "Holes"}));
        assert!(!crate::view::sketch_shown(&s, pts), "the Hole used its points sketch");
        run(&mut s, "solid.hole", json!({"sketch": "Spot", "points": ["c"], "single": true, "diameter": 3, "depth": 3, "name": "One"}));
        assert!(crate::view::sketch_shown(&s, spot), "a Single hole leaves the sketch it snapped to shown");
        let d = run(&mut s, "document.inspect", json!({}));
        let visible = |id: u64| d["sketches"].as_array().unwrap().iter().find(|x| x["id"] == id).unwrap()["visible"].clone();
        assert_eq!((visible(pts), visible(spot)), (json!(false), json!(true)), "{d}");
        // While the Hole is edited it is drawn, then hidden again; shown on its own, it stays drawn.
        s.feature_edit_sketch = Some(pts);
        assert!(crate::view::sketch_shown(&s, pts));
        s.feature_edit_sketch = None;
        assert!(!crate::view::sketch_shown(&s, pts));
        run(&mut s, "browser.visibility", json!({"items": [pts], "visible": true}));
        assert!(crate::view::sketch_shown(&s, pts) && !crate::view::sketch_shown(&s, plate));
        run(&mut s, "browser.visibility", json!({"items": [pts], "visible": false}));
        assert!(!crate::view::sketch_shown(&s, pts));
    }

    /// The Construction folder holds every kind of construction geometry and nothing else: hidden,
    /// it hides a plane, an axis and a point, not the body or the sketch.
    #[test]
    fn the_construction_folder_is_planes_axes_and_points() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.point", json!({"point": [25, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Floor"}));
        run(&mut s, "construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Spine"}));
        run(&mut s, "construct.point.three_planes", json!({"a": "XY", "b": "XZ", "c": "YZ", "name": "Pin"}));
        run(&mut s, "browser.visibility", json!({"folder": "construction", "visible": false}));
        assert_eq!(s.visibility.hidden_origin, ["Floor", "Spine", "Pin"]);
        assert!(s.visibility.hidden_bodies.is_empty() && s.visibility.hidden_sketches.is_empty(), "{:?}", s.visibility);
    }

    /// One command hides every plane, another all reference geometry (#18131); each shows its
    /// category again when nothing of it shows, and each press is one undo step.
    #[test]
    fn planes_and_reference_geometry_toggle_as_categories() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.point", json!({"point": [25, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Floor"}));
        run(&mut s, "construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Spine"}));
        run(&mut s, "construct.point.three_planes", json!({"a": "XY", "b": "XZ", "c": "YZ", "name": "Pin"}));
        run(&mut s, "browser.visibility", json!({"items": ["XZ"], "visible": false}));
        let steps = s.undo.len();
        // Planes: one shows, so all of them are hidden; axes, points and sketches stay.
        let r = run(&mut s, "browser.toggle_planes", json!({}));
        assert_eq!(r["visible"], false);
        assert_eq!(s.visibility.hidden_origin, ["XZ", "XY", "YZ", "Floor"]);
        assert!(crate::view::sketch_shown(&s, sketch) && s.visibility.hidden_bodies.is_empty());
        // None shows: all of them come back, the XZ plane hidden on its own too.
        assert_eq!(run(&mut s, "browser.toggle_planes", json!({}))["visible"], true);
        assert!(s.visibility.hidden_origin.is_empty(), "{:?}", s.visibility.hidden_origin);
        assert_eq!(s.undo.len(), steps + 2, "each press is one step");
        // Reference geometry: the origin, construction planes, axes and points, and sketches.
        assert_eq!(run(&mut s, "browser.toggle_reference", json!({}))["visible"], false);
        assert_eq!(s.visibility.hidden_origin, ["O", "X", "Y", "Z", "XY", "XZ", "YZ", "Floor", "Spine", "Pin"]);
        assert!(!crate::view::sketch_shown(&s, sketch));
        assert!(s.visibility.hidden_bodies.is_empty() && s.visibility.hidden_joints.is_empty(), "bodies and joints stay");
        // Planes alone come back while the rest stays hidden; then reference shows the rest.
        assert_eq!(run(&mut s, "browser.toggle_planes", json!({}))["visible"], true);
        assert_eq!(s.visibility.hidden_origin, ["O", "X", "Y", "Z", "Spine", "Pin"]);
        assert_eq!(run(&mut s, "browser.toggle_reference", json!({}))["visible"], false, "planes show, so it hides");
        assert_eq!(run(&mut s, "browser.toggle_reference", json!({}))["visible"], true);
        assert!(s.visibility.hidden_origin.is_empty() && s.visibility.hidden_sketches.is_empty() && crate::view::sketch_shown(&s, sketch));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility.hidden_origin.len(), 10, "one undo puts the hide back");
        // Showing also shows the Sketches and Construction folders an item hides in; the Bodies
        // folder keeps its own state.
        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/sketches", "c0/construction", "c0/bodies"], "visible": false}));
        assert_eq!(run(&mut s, "browser.toggle_reference", json!({}))["visible"], true);
        assert!(crate::view::sketch_shown(&s, sketch), "the sketch in the hidden folder shows");
        assert!(["Floor", "Spine", "Pin"].iter().all(|n| s.construction_visible(n)), "{:?}", s.visibility);
        assert_eq!(s.visibility.hidden_folders, ["c0/bodies"]);
        // The planes share the Construction folder with axes and points: those stay hidden.
        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/construction"], "visible": false}));
        run(&mut s, "browser.visibility", json!({"items": ["XY", "XZ", "YZ"], "visible": false}));
        assert_eq!(run(&mut s, "browser.toggle_planes", json!({}))["visible"], true);
        assert!(s.construction_visible("Floor") && !s.construction_visible("Spine") && !s.construction_visible("Pin"), "{:?}", s.visibility);
        assert_eq!(s.visibility.hidden_folders, ["c0/bodies"]);
    }

    #[test]
    fn helper_sketches_hide_and_show() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        let floor = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [50, 0]], "construction": true}));
        run(&mut s, "sketch.finish", json!({}));
        let drain = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.point", json!({"point": [25, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Floor"}));
        let body = s.model.state().bodies[0].name.clone();
        let drain_name = s.doc.feature(drain).unwrap().name.clone();
        let cam = solidcraft_viewport::Camera::default();
        let lines = |s: &Session| crate::view::scene(s, &cam).unwrap().lines.len();
        let shown = |s: &mut Session| {
            let d = run(s, "document.inspect", json!({}));
            d["sketches"].as_array().unwrap().iter().filter(|x| x["visible"] == true).count()
        };
        let (n0, undo0, doc0) = (lines(&s), s.undo.len(), s.doc.clone());
        assert_eq!(shown(&mut s), 2);
        // By id and by name; the view loses their lines, the design still doesn't change: hiding
        // is an undo step of its own (#2219), and the step carries no document change.
        let r = run(&mut s, "browser.visibility", json!({"items": [floor, drain_name], "visible": false}));
        assert_eq!(r["changed"], 2);
        assert_eq!(shown(&mut s), 0);
        assert!(lines(&s) < n0);
        assert!(std::sync::Arc::ptr_eq(&s.doc, &doc0), "view state, not a design change");
        assert_eq!(s.undo.len(), undo0 + 1, "hiding is one undo step");
        run(&mut s, "browser.visibility", json!({"folder": "sketches", "visible": true}));
        assert_eq!(lines(&s), n0);
        // The browser's Sketches folder hidden: sketches shown one by one aren't drawn either,
        // only the sketch being edited.
        assert!(crate::view::sketch_shown(&s, floor));
        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/sketches"], "visible": false}));
        assert!([floor, drain].iter().all(|id| !crate::view::sketch_shown(&s, *id)));
        s.active_sketch = Some(floor);
        assert!(crate::view::sketch_shown(&s, floor) && !crate::view::sketch_shown(&s, drain));
        s.active_sketch = None;
        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/sketches"], "visible": true}));
        // Bodies (following a rename) and construction planes.
        run(&mut s, "browser.visibility", json!({"items": [body.clone(), "Floor", "xy"], "visible": false}));
        assert!(crate::view::scene(&s, &cam).unwrap().meshes.is_empty());
        assert_eq!(s.visibility.hidden_origin, vec!["Floor".to_string(), "XY".to_string()]);
        run(&mut s, "body.rename", json!({"body": body, "name": "Tray"}));
        assert_eq!(s.visibility.hidden_bodies, vec!["Tray".to_string()]);
        let d = run(&mut s, "document.inspect", json!({}));
        assert_eq!(d["bodies"][0]["visible"], false);
        // Hostile input is refused and changes nothing.
        let before = s.visibility.clone();
        for p in [
            json!({"items": [floor]}),
            json!({"items": [floor], "visible": "no"}),
            json!({"items": [floor, "Nope"], "visible": false}),
            json!({"items": [], "visible": false}),
            json!({"items": "Floor", "visible": false}),
            json!({"folder": "sketches", "items": [floor], "visible": false}),
            json!({"folder": "nope", "visible": false}),
            json!({"visible": false}),
        ] {
            assert!(s.execute("browser.visibility", &p).is_err(), "{p}");
        }
        assert_eq!(s.visibility, before);
    }

    /// #31170: a body shown while the folder or group around it is hidden stays out of the view;
    /// the reply names the folder to show. The folder keeps its own state.
    #[test]
    fn showing_a_body_in_a_hidden_folder_names_the_folder() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Box1", "body_name": "A"}));
        let hide_then_show = |s: &mut Session, target: Value| {
            let (mut hide, mut show) = (target.clone(), target);
            hide["visible"] = json!(false);
            show["visible"] = json!(true);
            let hidden = run(s, "browser.visibility", hide);
            assert!(hidden.get("hidden_by_folder").is_none(), "hiding says nothing of folders: {hidden}");
            run(s, "browser.visibility", show)
        };
        for target in [json!({"items": ["A"]}), json!({"features": ["Box1"]})] {
            let r = hide_then_show(&mut s, target.clone());
            assert!(r.get("hidden_by_folder").is_none() && s.body_visible("A"), "{target}: {r}");
        }

        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/bodies"], "visible": false}));
        for target in [json!({"items": ["A"]}), json!({"features": ["Box1"]})] {
            let r = hide_then_show(&mut s, target.clone());
            assert_eq!(r["hidden_by_folder"], json!([{"body": "A", "folder": "c0/bodies"}]), "{target}: {r}");
            assert_eq!(r["changed"], 1, "{target}: {r}");
            assert!(!s.body_visible("A") && s.folder_hidden("c0/bodies"), "{target}");
        }
        let r = run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/bodies"], "visible": true}));
        assert!(r.get("hidden_by_folder").is_none() && s.body_visible("A"), "{r}");

        // A group hides the groups inside it, so the outer one is the one to show.
        let outer = run(&mut s, "browser.group", json!({"component": 0, "folder": "bodies", "items": [], "name": "Outer"}))["group"].clone();
        run(&mut s, "browser.group", json!({"component": 0, "parent": outer, "items": ["A"], "name": "Inner"}));
        let key = format!("c0/g{outer}");
        run(&mut s, "browser.visibility", json!({"tree_folders": [key], "visible": false}));
        let r = hide_then_show(&mut s, json!({"items": ["A"]}));
        assert_eq!(r["hidden_by_folder"], json!([{"body": "A", "folder": key}]), "{r}");
    }

    /// #31170: showing a group with its contents says which group around it still hides them.
    #[test]
    fn showing_a_groups_contents_names_the_hidden_group_around_it() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Box1", "body_name": "A"}));
        let outer = run(&mut s, "browser.group", json!({"component": 0, "folder": "bodies", "items": [], "name": "Outer"}))["group"].clone();
        let inner = run(&mut s, "browser.group", json!({"component": 0, "parent": outer, "items": ["A"], "name": "Inner"}))["group"].clone();
        let (outer, inner) = (format!("c0/g{outer}"), format!("c0/g{inner}"));
        let contents = |s: &mut Session, key: &str, visible: bool| {
            run(s, "browser.visibility", json!({"tree_folders": [key], "contents": true, "visible": visible}))
        };

        let r = contents(&mut s, &outer, false);
        assert!(r.get("hidden_by_folder").is_none(), "hiding says nothing of folders: {r}");
        let r = contents(&mut s, &inner, true);
        assert_eq!(r["hidden_by_folder"], json!([{"body": "A", "folder": outer}]), "{r}");
        assert!(!s.body_visible("A") && s.folder_hidden(&outer));
        let r = contents(&mut s, &outer, true);
        assert!(r.get("hidden_by_folder").is_none() && s.body_visible("A"), "{r}");
    }

    /// #31170: a copy of a part has a Bodies folder of its own: only the copy whose folder is
    /// hidden names it.
    #[test]
    fn showing_a_placed_body_names_its_own_copys_folder() {
        let mut s = Session::default();
        let first = run(&mut s, "component.create", json!({"name": "K"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "KBox", "body_name": "KB"}));
        let second = run(&mut s, "occurrence.copy", json!({"occurrence": first}))["occurrence"].as_u64().unwrap();
        let folder = format!("o:{second}/bodies");
        run(&mut s, "browser.visibility", json!({"tree_folders": [folder], "visible": false}));
        let r = run(&mut s, "browser.visibility", json!({"features": ["KBox"], "path": [first], "visible": true}));
        assert!(r.get("hidden_by_folder").is_none(), "{r}");
        let r = run(&mut s, "browser.visibility", json!({"features": ["KBox"], "path": [second], "visible": true}));
        assert_eq!(r["hidden_by_folder"].as_array().map(Vec::len), Some(1), "{r}");
        assert_eq!(r["hidden_by_folder"][0]["folder"], json!(folder), "{r}");
    }

    /// #6967: a body and a sketch whose names differ only in case. The exact name is the one
    /// asked for: "Back Lid" is the body, not the sketch called "Back lid". With no exact match
    /// the case-insensitive one is the only match, and it is the same rule for showing and for
    /// hiding.
    #[test]
    fn an_exact_body_name_wins_over_a_sketch_that_only_matches_by_case() {
        let mut s = Session::default();
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.point", json!({"point": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "timeline.rename", json!({"feature": sketch, "name": "Back lid"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Back Lid"}));
        assert_eq!(names(&s), vec!["Back Lid".to_string()]);

        // Hiding "Back Lid" hides the body, not the sketch that only matches by case.
        let r = run(&mut s, "browser.visibility", json!({"items": ["Back Lid"], "visible": false}));
        assert_eq!(r["changed"], 1);
        assert_eq!(s.visibility.hidden_bodies, vec!["Back Lid".to_string()]);
        assert!(s.visibility.hidden_sketches.is_empty(), "the sketch is not the item that changed");

        // Showing it again shows the body and leaves the sketch alone.
        run(&mut s, "browser.visibility", json!({"items": ["Back Lid"], "visible": true}));
        assert!(s.visibility.hidden_bodies.is_empty());
        assert!(s.visibility.shown_sketches.is_empty(), "the sketch is not the item that changed");

        // With no exact match the case-insensitive one is the only match, and it is the sketch:
        // the same rule for showing and for hiding.
        run(&mut s, "browser.visibility", json!({"items": ["BACK LID"], "visible": false}));
        assert_eq!(s.visibility.hidden_sketches, vec![sketch]);
        assert!(s.visibility.hidden_bodies.is_empty());
        run(&mut s, "browser.visibility", json!({"items": ["BACK LID"], "visible": true}));
        assert!(s.visibility.hidden_sketches.is_empty());
        // Nothing uses the sketch: shown again, it is on neither list (#9954).
        assert!(s.visibility.shown_sketches.is_empty() && crate::view::sketch_shown(&s, sketch));
    }

    /// #26501: a body renamed to a number is found by its name, not as the feature whose id that
    /// number is. The Browser sends a body's eye as its name and a sketch's as its id (a number),
    /// so each eye shows and hides its own item, and Isolate, from the command or the selection
    /// (Ctrl+I), keeps the body. Text that names nothing is still read as an id.
    #[test]
    fn a_body_named_with_a_sketchs_id_is_shown_hidden_and_isolated_by_its_name() {
        let mut s = Session::default();
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.point", json!({"point": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        two_boxes(&mut s);
        let name = sketch.to_string();
        run(&mut s, "body.rename", json!({"body": "A", "name": name}));
        assert_eq!(names(&s), [name.clone(), "B".to_string()]);

        // The body's eye: the body, not the sketch whose id its name is.
        run(&mut s, "browser.visibility", json!({"items": [name], "visible": false}));
        assert_eq!(s.visibility.hidden_bodies, [name.as_str()]);
        assert!(s.visibility.hidden_sketches.is_empty(), "the sketch is not the item that changed");
        run(&mut s, "browser.visibility", json!({"items": [name], "visible": true}));
        assert!(s.visibility.hidden_bodies.is_empty());

        // The sketch's eye, its id a number: the sketch, not the body.
        run(&mut s, "browser.visibility", json!({"items": [sketch], "visible": false}));
        assert_eq!(s.visibility.hidden_sketches, [sketch]);
        assert!(s.visibility.hidden_bodies.is_empty(), "the body is not the item that changed");
        run(&mut s, "browser.visibility", json!({"items": [sketch], "visible": true}));
        assert!(s.visibility.hidden_sketches.is_empty());

        // Both in one list, as Show/Hide (V) sends a selection: each is its own item.
        run(&mut s, "browser.visibility", json!({"items": [name, sketch], "visible": false}));
        assert_eq!(s.visibility.hidden_bodies, [name.as_str()]);
        assert_eq!(s.visibility.hidden_sketches, [sketch]);
        run(&mut s, "browser.visibility", json!({"items": [name, sketch], "visible": true}));
        assert!(s.visibility.hidden_bodies.is_empty() && s.visibility.hidden_sketches.is_empty());

        // Isolate keeps the body, named in the command or selected.
        run(&mut s, "browser.visibility", json!({"items": [name], "visible": true, "isolate": true}));
        assert_eq!(s.visibility.hidden_bodies, ["B"]);
        run(&mut s, "browser.unisolate", json!({}));
        run(&mut s, "select.set", json!({"items": [{"type": "body", "name": name}]}));
        run(&mut s, "browser.isolate", json!({}));
        assert_eq!(s.visibility.hidden_bodies, ["B"]);
        run(&mut s, "browser.unisolate", json!({}));
        assert!(s.visibility.hidden_bodies.is_empty());

        // With no body of that name, the id as text is the sketch, as it always was.
        run(&mut s, "body.rename", json!({"body": name, "name": "A"}));
        run(&mut s, "browser.visibility", json!({"items": [name], "visible": false}));
        assert_eq!(s.visibility.hidden_sketches, [sketch]);
        assert!(s.visibility.hidden_bodies.is_empty());
        run(&mut s, "browser.visibility", json!({"items": [sketch], "visible": true}));

        // A construction plane renamed to the number: its eye sends its name too, and hides it.
        let plane = run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "WorkPlane"}))["feature"].as_u64().unwrap();
        run(&mut s, "timeline.rename", json!({"feature": plane, "name": name}));
        run(&mut s, "browser.visibility", json!({"items": [name], "visible": false}));
        assert_eq!(s.visibility.hidden_origin, [name.as_str()]);
        assert!(s.visibility.hidden_sketches.is_empty(), "the sketch is not the item that changed");
    }

    /// #2219: hiding is a step of its own, so Ctrl+Z brings the body back instead of undoing the
    /// command before the hide, and Ctrl+Y hides it again.
    #[test]
    fn hiding_a_body_is_undone_and_redone() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
        s.mark_saved();
        let cam = solidcraft_viewport::Camera::default();
        let drawn = |s: &Session| crate::view::scene(s, &cam).unwrap().meshes.len();
        assert!(drawn(&s) > 0, "the box is drawn");
        assert!(!s.is_dirty());
        let steps = s.undo.len();

        // Hide: one step, no document change, the view loses the body, the design has changes.
        let doc = s.doc.clone();
        run(&mut s, "browser.visibility", json!({"items": ["Box"], "visible": false}));
        assert_eq!(s.undo.len(), steps + 1, "hiding is one undo step");
        assert!(std::sync::Arc::ptr_eq(&s.doc, &doc), "hiding leaves the document alone");
        assert!(!s.body_visible("Box") && drawn(&s) == 0);
        assert!(s.is_dirty(), "hiding is a change to save");

        // Undo: the hide is what goes back, not the box the hide came after.
        let r = run(&mut s, "edit.undo", json!({}));
        assert_eq!(r["undone"], "Show/Hide", "{r}");
        assert!(s.body_visible("Box") && drawn(&s) > 0);
        assert!(s.model.state().bodies.iter().any(|b| b.name == "Box"), "the box itself stays");
        assert!(!s.is_dirty(), "back to what the file holds");

        // Redo hides it again, and undoing twice more leaves the design as it was.
        run(&mut s, "edit.redo", json!({}));
        assert!(!s.body_visible("Box") && s.is_dirty());
        run(&mut s, "edit.undo", json!({}));
        assert!(s.body_visible("Box") && !s.is_dirty());

        // Hiding a whole folder is one step too, and undoing it brings the body back.
        run(&mut s, "browser.visibility", json!({"folder": "bodies", "visible": false}));
        assert!(!s.body_visible("Box"));
        run(&mut s, "edit.undo", json!({}));
        assert!(s.body_visible("Box") && s.visibility.is_empty() && !s.is_dirty());

        // Hiding or showing what is already so changes nothing: no step, and the lists are not
        // even reordered, so the design is not left with unsaved changes either.
        let steps = s.undo.len();
        run(&mut s, "browser.visibility", json!({"items": ["Box"], "visible": true}));
        assert_eq!(s.undo.len(), steps, "showing a body that is already shown is no change");
        run(&mut s, "browser.visibility", json!({"items": ["Box"], "visible": false}));
        run(&mut s, "browser.visibility", json!({"items": ["Box"], "visible": false}));
        assert_eq!(s.undo.len(), steps + 1, "the first hide is one step, hiding it again is none");
        assert_eq!(s.visibility.hidden_bodies, vec!["Box".to_string()], "no duplicate, no reordering");
        assert!(s.is_dirty(), "the first hide is still a change to save");
        run(&mut s, "browser.visibility", json!({"items": ["Box"], "visible": true}));
        assert_eq!(s.undo.len(), steps + 2, "showing it again is one step");
        assert!(s.visibility.hidden_bodies.is_empty() && !s.is_dirty());

        // `all` shows everything (folders and occurrence hides included) as one step.
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [30, 0, 0], "operation": "new", "body_name": "Second"}));
        run(&mut s, "browser.visibility", json!({"folder": "bodies", "visible": false}));
        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/bodies"], "visible": false}));
        assert_eq!(s.visibility.hidden_bodies.len(), 2);
        assert_eq!(s.visibility.hidden_folders, vec!["c0/bodies".to_string()]);
        let steps = s.undo.len();
        run(&mut s, "browser.visibility", json!({"folder": "all", "visible": true}));
        assert!(s.visibility.is_empty(), "all shows everything: {:?}", s.visibility);
        assert_eq!(s.undo.len(), steps + 1, "one step for all of it");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility.hidden_bodies.len(), 2, "and one undo puts it back");
        assert_eq!(s.visibility.hidden_folders, vec!["c0/bodies".to_string()]);
    }

    /// A design file can carry any id, the largest a `u64` holds too: a new group then has no id
    /// to take. That is an error, not an overflow (a panic where overflow is checked, a duplicate
    /// id where it is not).
    #[test]
    fn a_new_group_after_the_largest_id_is_an_error_not_an_overflow() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        let a = names(&s)[0].clone();
        run(&mut s, "browser.group", json!({"folder": "bodies", "items": [a.clone()]}));
        s.doc_mut().browser_groups[0].id = solidcraft_doc::ids::ObjectId::numbered(u64::MAX);
        let result = s.execute("browser.group", &json!({"folder": "bodies", "items": [a]}));
        assert!(!matches!(result, Err(crate::EngineError::Internal(..))), "panicked inside the command: {result:?}");
        assert!(result.is_err(), "no id is left to give: {result:?}");
        assert_eq!(s.doc.browser_groups.len(), 1, "nothing was added");
    }

    #[test]
    fn exhausted_shared_ids_refuse_a_group_without_changing_the_design() {
        let mut s = Session::default();
        s.doc_mut().next_id = u64::MAX;
        let before = s.doc.to_json();
        let result = s.execute("browser.group", &json!({"folder": "bodies"}));
        assert!(result.is_err() && !matches!(result, Err(crate::EngineError::Internal(..))), "{result:?}");
        assert_eq!(s.doc.to_json(), before);
    }

    #[test]
    fn deleted_group_ids_are_not_reused_after_reopening() {
        let mut s = Session::default();
        let params = json!({"folder": "bodies"});
        let first = run(&mut s, "browser.group", params.clone())["group"].as_u64().unwrap();
        run(&mut s, "browser.ungroup", json!({"group": first}));
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        *s.doc_mut() = doc;
        let second = run(&mut s, "browser.group", params)["group"].as_u64().unwrap();
        assert!(second > first, "deleted group {first} was reused as {second}");
        assert!(s.execute("browser.rename_group", &json!({"group": first, "name": "Stale reference"})).is_err());
    }

    #[test]
    fn the_browsers_view_is_saved_with_the_design() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [30, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        let body = names(&s)[0].clone();
        s.mark_saved();
        let undo = s.undo.len();
        assert!(crate::view::sketch_shown(&s, sketch));
        // The folders' eyes, a sketch's profiles and dimensions and a lock: view state to save.
        let v = &mut s.visibility;
        v.origin_hidden = Some(true);
        v.hidden_folders.push("c0/sketches".into());
        v.hidden_profiles.push(sketch);
        v.shown_dimensions.push(sketch);
        v.locked_bodies.push(body.clone());
        assert!(s.is_dirty() && s.undo.len() == undo, "a change to save, not an undo step");
        assert!(!crate::view::sketch_shown(&s, sketch), "the hidden Sketches folder hides an unused sketch");
        run(&mut s, "body.rename", json!({"body": body, "name": "Locked"}));
        assert_eq!(s.visibility.locked_bodies, vec!["Locked".to_string()]);
        // Saved and opened again, the design brings all of it back, with nothing to save.
        let text = s.design().to_json();
        let opened = Session::new(solidcraft_doc::Document::from_json(&text).unwrap());
        assert_eq!(opened.visibility, s.visibility);
        assert!(!opened.is_dirty());
        assert!(!crate::view::sketch_shown(&opened, sketch));
        // Showing a whole folder shows the folder itself.
        run(&mut s, "browser.visibility", json!({"folder": "origin", "visible": true}));
        run(&mut s, "browser.visibility", json!({"folder": "sketches", "visible": true}));
        assert_eq!((s.visibility.origin_hidden, s.visibility.hidden_folders.is_empty()), (Some(false), true));
        // A design that never touched the Origin's eye leaves it to the app.
        let plain = solidcraft_doc::Document::from_json(&Session::default().design().to_json()).unwrap();
        assert!(plain.visibility.is_empty() && plain.visibility.origin_hidden.is_none());
    }

    /// A batch with a key that does not name anything (no such placement) fails whole and
    /// changes nothing: the atomic contract, for the component origin keys too.
    /// A visibility batch that fails validation changes nothing: every key is checked
    /// before any of them is applied, and the failed command leaves the saved visibility
    /// as it was (#7313).
    #[test]
    fn invalid_visibility_batches_are_atomic() {
        let mut s = Session::default();
        // The Origin folder hangs on a placement, so the key takes the placement's occurrence id
        // (the create reply also carries the component id, which names no occurrence).
        let created = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        let occurrence = created["occurrence"].as_u64().unwrap();
        let folder = crate::origins::folder(&[occurrence]);
        run(&mut s, "browser.visibility", json!({"tree_folders": [&folder], "visible": true}));
        run(&mut s, "browser.visibility", json!({"items": [crate::origins::key(&[occurrence], "X")], "visible": false}));
        let before = s.visibility.clone();
        // The bad key fails the whole batch: the valid folder key changes nothing.
        assert!(s.execute("browser.visibility", &json!({"tree_folders": ["c0/bodies", "o:999999/origin"], "visible": true})).is_err());
        assert_eq!(s.visibility, before, "invalid batches must be atomic");
        // The item form is atomic the same way.
        assert!(s.execute("browser.visibility", &json!({"items": ["X", "o:999999/origin/X"], "visible": true})).is_err());
        assert_eq!(s.visibility, before);
        // And the bounds hold: no `o:` prefix, a zero or non-canonical id, the design's own scope.
        for invalid in ["o:/origin", "o:0/origin", "o:01/origin", "c0/origin"] {
            assert!(s.execute("browser.visibility", &json!({"tree_folders": [invalid], "visible": true})).is_err(), "{invalid}");
        }
        assert_eq!(s.visibility, before);
    }

    /// A new group's automatic name skips the names the folder's groups have: once the first of
    /// two groups went, the next new group was a second `Group2`.
    #[test]
    fn automatic_group_names_skip_names_in_use() {
        let mut s = Session::default();
        for x in [0, 20, 40] {
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
        }
        let bodies = names(&s);
        let group = |s: &mut Session, body: &str| run(s, "browser.group", json!({"folder": "bodies", "items": [body]}));
        let first = group(&mut s, &bodies[0])["group"].as_u64().unwrap();
        group(&mut s, &bodies[1]);
        run(&mut s, "browser.ungroup", json!({"group": first}));
        assert_eq!(group(&mut s, &bodies[2])["name"], "Group3");
    }

    /// A body that a folder order names while it sits in a group comes out of the group once on
    /// ungroup, where the group was: it was listed twice until the design was opened again.
    #[test]
    fn ungrouping_an_item_the_folder_order_also_names_lists_it_once() {
        let mut s = Session::default();
        for x in [0, 20] {
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
        }
        let [a, b] = [names(&s)[0].clone(), names(&s)[1].clone()];
        let g = run(&mut s, "browser.group", json!({"folder": "bodies", "items": [a.clone()]}))["group"].as_u64().unwrap();
        run(&mut s, "browser.order", json!({"folder": "bodies", "order": [b.clone(), a.clone()]}));
        run(&mut s, "browser.ungroup", json!({"group": g}));
        let live = s.doc.ordered_entries(0, "bodies", None);
        assert_eq!(live.iter().filter(|e| e.as_item() == Some(a.as_str())).count(), 1, "{live:?}");
        let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        assert_eq!(reopened.ordered_entries(0, "bodies", None), live, "the same order once opened again");
    }

    #[test]
    fn groups_hold_items_and_follow_renames() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]}));
        let [a, b] = [names(&s)[0].clone(), names(&s)[1].clone()];
        let g = run(&mut s, "browser.group", json!({"folder": "bodies", "items": [a.clone()]}))["group"].as_u64().unwrap();
        assert_eq!(s.doc.browser_groups[0].name, "Group1");
        run(&mut s, "browser.move", json!({"folder": "bodies", "items": [b.clone()], "group": g, "before": a.clone()}));
        assert_eq!(s.doc.browser_groups[0].items, vec![b.clone().into(), a.clone().into()]);
        run(&mut s, "browser.rename_group", json!({"group": g, "name": "Fasteners"}));
        run(&mut s, "body.rename", json!({"body": a, "name": "Bolt"}));
        assert_eq!(s.doc.browser_groups[0].items, vec![b.clone().into(), "Bolt".into()]);
        // Out of the group, then a folder order; saved with the design.
        run(&mut s, "browser.move", json!({"folder": "bodies", "items": [b.clone()]}));
        assert_eq!(s.doc.browser_groups[0].items, vec!["Bolt".into()]);
        run(&mut s, "browser.order", json!({"folder": "bodies", "order": [b.clone(), "Bolt"]}));
        let saved: solidcraft_doc::Document = serde_json::from_str(&serde_json::to_string(&*s.doc).unwrap()).unwrap();
        assert_eq!(saved.browser_groups, s.doc.browser_groups);
        assert_eq!(saved.browser_order["0/bodies"], vec![b.into(), "Bolt".into()]);
        run(&mut s, "browser.ungroup", json!({"group": g}));
        assert!(s.doc.browser_groups.is_empty());
        // Hostile input is refused.
        for (c, p) in [
            ("browser.group", json!({"folder": "nope"})),
            ("browser.group", json!({"folder": "bodies", "component": 99})),
            ("browser.group", json!({"folder": "bodies", "items": "x"})),
            ("browser.move", json!({"folder": "bodies", "items": []})),
            ("browser.move", json!({"folder": "bodies", "items": ["x"], "group": 42})),
            ("browser.ungroup", json!({"group": -1})),
            ("browser.rename_group", json!({"group": g, "name": "x"})),
        ] {
            assert!(s.execute(c, &p).is_err(), "{c} {p}");
        }
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.browser_groups.len(), 1, "ungroup undoes");
    }

    #[test]
    fn hidden_folders_and_groups_keep_their_items_state() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0]}));
        let [a, b, c] = [names(&s)[0].clone(), names(&s)[1].clone(), names(&s)[2].clone()];
        let shown = |s: &Session| [&a, &b, &c].map(|n| s.body_visible(n));
        run(&mut s, "browser.visibility", json!({"items": [a.clone()], "visible": false}));

        // Hiding the folder hides every body; their own state is kept.
        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/bodies"], "visible": false}));
        assert_eq!(shown(&s), [false; 3]);
        assert_eq!(s.visibility.hidden_bodies, vec![a.clone()]);
        // Showing a body in a hidden folder doesn't show the folder, nor draw the body.
        run(&mut s, "browser.visibility", json!({"items": [b.clone()], "visible": true}));
        assert!(s.folder_hidden("c0/bodies") && !s.body_visible(&b));
        // Showing the folder brings back what was shown before.
        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/bodies"], "visible": true}));
        assert_eq!(shown(&s), [false, true, true]);
        // Hiding every body leaves the folder shown.
        run(&mut s, "browser.visibility", json!({"items": [a.clone(), b.clone(), c.clone()], "visible": false}));
        assert!(!s.folder_hidden("c0/bodies"), "hiding every item doesn't hide the folder");
        run(&mut s, "browser.visibility", json!({"items": [b.clone(), c.clone()], "visible": true}));

        // A group the same way.
        let g = run(&mut s, "browser.group", json!({"folder": "bodies", "items": [a.clone(), b.clone()]}))["group"].as_u64().unwrap();
        let key = format!("c0/g{g}");
        run(&mut s, "browser.visibility", json!({"tree_folders": [key], "visible": false}));
        assert_eq!(shown(&s), [false, false, true]);
        run(&mut s, "browser.visibility", json!({"tree_folders": [key], "visible": true}));
        assert_eq!(shown(&s), [false, true, true]);
        run(&mut s, "browser.visibility", json!({"items": [a.clone(), b.clone()], "visible": false}));
        assert!(!s.folder_hidden(&key), "hiding every item doesn't hide the group");

        // Saved with the design.
        run(&mut s, "browser.visibility", json!({"tree_folders": [key, "o:4/sketches"], "visible": false}));
        let v: solidcraft_doc::Visibility = serde_json::from_value(serde_json::to_value(&s.visibility).unwrap()).unwrap();
        assert_eq!(v.hidden_folders, vec![key.clone(), "o:4/sketches".to_string()]);
        // Showing every body also shows the folders and groups that hold bodies.
        run(&mut s, "browser.visibility", json!({"folder": "bodies", "visible": true}));
        assert_eq!(shown(&s), [true; 3]);
        assert_eq!(s.visibility.hidden_folders, vec!["o:4/sketches".to_string()]);

        // Hostile keys are refused, and nothing changes.
        for p in [
            json!({"tree_folders": [], "visible": false}),
            json!({"tree_folders": "c0/bodies", "visible": false}),
            json!({"tree_folders": ["bodies"], "visible": false}),
            json!({"tree_folders": ["c1/bodies"], "visible": false}),
            json!({"tree_folders": ["o:/bodies"], "visible": false}),
            json!({"tree_folders": ["o:x/bodies"], "visible": false}),
            json!({"tree_folders": ["c0/gx"], "visible": false}),
            json!({"tree_folders": ["c0/nope"], "visible": false}),
            json!({"tree_folders": [7], "visible": false}),
            json!({"tree_folders": ["c0/bodies"], "items": [c.clone()], "visible": false}),
            json!({"tree_folders": [format!("o:{}1/bodies", "1/".repeat(70))], "visible": false}),
        ] {
            assert!(s.execute("browser.visibility", &p).is_err(), "{p}");
        }
        assert_eq!(s.visibility.hidden_folders, vec!["o:4/sketches".to_string()]);
    }

    /// #26012: `contents` shows or hides a group, the groups inside it and every item in them, as
    /// one undo step. Items outside the group keep their state.
    #[test]
    fn a_groups_contents_show_and_hide_together_in_one_step() {
        let mut s = Session::default();
        for (x, name) in [(0, "A"), (20, "B"), (40, "C")] {
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": name}));
        }
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.point", json!({"point": [5, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        let outer = run(&mut s, "browser.group", json!({"folder": "bodies", "items": ["A"]}))["group"].as_u64().unwrap();
        let inner = run(&mut s, "browser.group", json!({"parent": outer, "items": ["B"], "component": 0}))["group"].as_u64().unwrap();
        let (outer_key, inner_key) = (format!("c0/g{outer}"), format!("c0/g{inner}"));
        let shown = |s: &Session| ["A", "B", "C"].map(|n| s.body_visible(n));
        // A mixed group: A hidden itself, B behind its hidden inner group; C, outside, hidden too.
        run(&mut s, "browser.visibility", json!({"items": ["A", "C"], "visible": false}));
        run(&mut s, "browser.visibility", json!({"tree_folders": [inner_key.clone()], "visible": false}));
        assert_eq!(shown(&s), [false, false, false]);

        // Showing the contents shows A, B and the inner group; C stays hidden. One undo step.
        let undo = s.undo.len();
        let r = run(&mut s, "browser.visibility", json!({"tree_folders": [outer_key.clone()], "contents": true, "visible": true}));
        assert_eq!(r["changed"], 2, "the inner group and A; the outer group and B were shown already: {r}");
        assert_eq!(shown(&s), [true, true, false]);
        assert!(s.visibility.hidden_folders.is_empty(), "{:?}", s.visibility.hidden_folders);
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(shown(&s), [false, false, false], "one undo puts the mixed state back");
        assert_eq!(s.visibility.hidden_folders, vec![inner_key.clone()]);
        assert_eq!(s.visibility.hidden_bodies, ["A", "C"]);

        // Hiding the contents hides the groups and their items; C keeps its own state.
        run(&mut s, "browser.visibility", json!({"items": ["C"], "visible": true}));
        run(&mut s, "browser.visibility", json!({"tree_folders": [outer_key.clone()], "contents": true, "visible": false}));
        assert_eq!(shown(&s), [false, false, true]);
        assert!(s.folder_hidden(&outer_key) && s.folder_hidden(&inner_key));
        assert_eq!(s.visibility.hidden_bodies, ["A", "B"]);
        // Showing the inner group's contents leaves the outer group hidden, so its bodies stay
        // off screen.
        run(&mut s, "browser.visibility", json!({"tree_folders": [inner_key.clone()], "contents": true, "visible": true}));
        assert!(s.folder_hidden(&outer_key) && !s.folder_hidden(&inner_key));
        assert_eq!(s.visibility.hidden_bodies, ["A"]);

        // A group of sketches: its sketches are hidden and shown by id.
        let sketches = run(&mut s, "browser.group", json!({"folder": "sketches", "items": [sketch.to_string()]}))["group"].as_u64().unwrap();
        let sketches_key = format!("c0/g{sketches}");
        run(&mut s, "browser.visibility", json!({"tree_folders": [sketches_key.clone()], "contents": true, "visible": false}));
        assert!(s.visibility.hidden_sketches.contains(&sketch) && s.folder_hidden(&sketches_key));
        run(&mut s, "browser.visibility", json!({"tree_folders": [sketches_key.clone()], "contents": true, "visible": true}));
        assert!(!s.visibility.hidden_sketches.contains(&sketch) && !s.folder_hidden(&sketches_key));

        // The Sketches folder (#29117): the folder, its groups and every sketch in it, grouped
        // or not, in one undo step. Bodies keep their state.
        let loose = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.point", json!({"point": [1, 1]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "browser.visibility", json!({"tree_folders": [sketches_key.clone()], "visible": false}));
        let (bodies, undo) = (s.visibility.hidden_bodies.clone(), s.undo.len());
        let r = run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/sketches"], "contents": true, "visible": false}));
        assert_eq!(r["changed"], 3, "the folder and two sketches; its group was hidden already: {r}");
        assert!(s.visibility.hidden_sketches.contains(&sketch) && s.visibility.hidden_sketches.contains(&loose));
        assert!(s.folder_hidden("c0/sketches") && s.folder_hidden(&sketches_key));
        assert_eq!((s.visibility.hidden_bodies.clone(), s.undo.len()), (bodies, undo + 1), "bodies stay; one undo step");
        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/sketches"], "contents": true, "visible": true}));
        assert!(s.visibility.hidden_sketches.is_empty(), "{:?}", s.visibility.hidden_sketches);
        assert!(!s.folder_hidden("c0/sketches") && !s.folder_hidden(&sketches_key));

        // The Bodies folder (#29120): the folder, its nested groups and every body in it, grouped
        // or not, in one undo step. Sketches keep their state.
        run(&mut s, "browser.visibility", json!({"items": [loose], "visible": false}));
        let (sketches_before, undo) = (s.visibility.hidden_sketches.clone(), s.undo.len());
        let r = run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/bodies"], "contents": true, "visible": false}));
        assert_eq!(r["changed"], 4, "the folder, the inner group, B and C; the outer group and A were hidden already: {r}");
        assert_eq!(shown(&s), [false, false, false]);
        assert!(s.folder_hidden("c0/bodies") && s.folder_hidden(&outer_key) && s.folder_hidden(&inner_key));
        assert_eq!((s.visibility.hidden_sketches.clone(), s.undo.len()), (sketches_before, undo + 1), "sketches stay; one undo step");
        run(&mut s, "edit.undo", json!({}));
        assert!(!s.folder_hidden("c0/bodies") && s.folder_hidden(&outer_key) && !s.folder_hidden(&inner_key));
        assert_eq!(s.visibility.hidden_bodies, ["A"]);
        let r = run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/bodies"], "contents": true, "visible": true}));
        assert_eq!(r["changed"], 2, "the outer group and A, the only ones hidden: {r}");
        assert_eq!(shown(&s), [true, true, true]);
        assert!(!s.folder_hidden("c0/bodies") && !s.folder_hidden(&outer_key) && !s.folder_hidden(&inner_key));
        assert_eq!(s.visibility.hidden_sketches, [loose], "sketches keep their state");

        // Combining the Bodies folder with an explicit group inside it yields the same count and
        // visibility state in either key order.
        let r_folder_first =
            run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/bodies", outer_key.clone()], "contents": true, "visible": false}));
        let vis_folder_first = s.visibility.clone();
        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/bodies"], "contents": true, "visible": true}));
        let r_group_first =
            run(&mut s, "browser.visibility", json!({"tree_folders": [outer_key.clone(), "c0/bodies"], "contents": true, "visible": false}));
        assert_eq!((r_folder_first["changed"].clone(), r_group_first["changed"].clone()), (json!(6), json!(6)));
        assert_eq!(
            (s.visibility.hidden_bodies.len(), s.visibility.hidden_folders.len()),
            (vis_folder_first.hidden_bodies.len(), vis_folder_first.hidden_folders.len())
        );
        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/bodies"], "contents": true, "visible": true}));

        // Hostile input is refused, and nothing changes.
        let before = s.visibility.clone();
        for p in [
            json!({"tree_folders": ["o:999999/bodies"], "contents": true, "visible": false}),
            json!({"tree_folders": ["o:01/bodies"], "contents": true, "visible": false}),
            json!({"tree_folders": ["o:999999/sketches"], "contents": true, "visible": false}),
            json!({"tree_folders": ["o:01/sketches"], "contents": true, "visible": false}),
            json!({"tree_folders": ["c0/construction"], "contents": true, "visible": false}),
            json!({"tree_folders": ["c0/g999999"], "contents": true, "visible": false}),
            json!({"tree_folders": [outer_key.clone(), "c0/construction"], "contents": true, "visible": false}),
            json!({"items": ["A"], "contents": true, "visible": false}),
            json!({"folder": "bodies", "contents": true, "visible": false}),
            json!({"contents": true, "visible": false}),
            json!({"tree_folders": [outer_key.clone()], "contents": "yes", "visible": false}),
        ] {
            assert!(s.execute("browser.visibility", &p).is_err(), "{p}");
        }
        assert_eq!(s.visibility, before);
    }

    /// `contents` of the Canvases folder (#29121): the folder and every canvas in it, a locked one
    /// too, in one undo step. Only the design has this folder, so a placement's key is refused.
    #[test]
    fn the_canvases_folders_contents_show_and_hide_together_in_one_step() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
        let placed = run(&mut s, "component.create", json!({"name": "K"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component": 0}));
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(40u32.to_be_bytes());
        png.extend(20u32.to_be_bytes());
        png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        let path = crate::tests::image_file(&png);
        for name in ["Front", "Side", "Top"] {
            run(&mut s, "canvas.insert", json!({"path": path.clone(), "plane": "XY", "width": 80, "name": name}));
        }
        run(&mut s, "canvas.edit", json!({"canvas": "Top", "locked": true}));
        // A mixed state: Side hidden itself, and the folder hidden over all three.
        run(&mut s, "canvas.edit", json!({"canvas": "Side", "visible": false}));
        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/canvases"], "visible": false}));
        run(&mut s, "browser.visibility", json!({"items": ["A"], "visible": false}));
        let shown = |s: &Session| s.doc.canvases.iter().map(|c| c.visible).collect::<Vec<_>>();
        let contents = |visible: bool| json!({"tree_folders": ["c0/canvases"], "contents": true, "visible": visible});

        let undo = s.undo.len();
        let r = s.execute("browser.visibility", &contents(true));
        assert!(r.is_ok(), "the Canvases folder takes `contents`: {r:?}");
        assert_eq!(r.unwrap()["changed"], 2, "the folder and Side; Front and Top had their eyes on already");
        assert_eq!((shown(&s), s.folder_hidden("c0/canvases")), (vec![true, true, true], false));
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!((shown(&s), s.folder_hidden("c0/canvases")), (vec![true, false, true], true), "one undo puts the mixed state back");

        run(&mut s, "browser.visibility", contents(true));
        let undo = s.undo.len();
        let r = run(&mut s, "browser.visibility", contents(false));
        assert_eq!(r["changed"], 4, "the folder and three canvases, the locked one too: {r}");
        assert_eq!((shown(&s), s.folder_hidden("c0/canvases")), (vec![false, false, false], true));
        assert_eq!(s.visibility.hidden_bodies, ["A"], "bodies keep their state");
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        // Asked for again, nothing changes and there is no undo step.
        let r = run(&mut s, "browser.visibility", contents(false));
        assert_eq!((r["changed"].clone(), s.undo.len()), (json!(0), undo + 1));

        // A Canvases folder the Browser does not list is refused, and nothing changes.
        let before = s.visibility.clone();
        for key in [format!("o:{placed}/canvases"), "o:999999/canvases".to_string()] {
            let p = json!({"tree_folders": ["c0/canvases", key], "contents": true, "visible": true});
            assert!(s.execute("browser.visibility", &p).is_err(), "{p}");
        }
        assert_eq!((shown(&s), &s.visibility), (vec![false, false, false], &before));
    }

    /// In a placed copy of a component (`o:<ids>`), a group's or Bodies folder's contents are that
    /// copy's bodies (`KB (K:2)`), not the first placement's (`KB`): each placement keeps its own
    /// state.
    #[test]
    fn a_groups_contents_in_a_placed_copy_are_that_copys_bodies() {
        let mut s = Session::default();
        let made = run(&mut s, "component.create", json!({"name": "K"}));
        let (k, first) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
        run(&mut s, "solid.box", json!({"body_name": "KB", "length": 10, "width": 10, "height": 10}));
        run(&mut s, "solid.box", json!({"body_name": "KL", "corner": [20, 0, 0], "length": 10, "width": 10, "height": 10}));
        let second = run(&mut s, "occurrence.copy", json!({"occurrence": first}))["occurrence"].as_u64().unwrap();
        let group = run(&mut s, "browser.group", json!({"component": k, "folder": "bodies", "items": ["KB"]}))["group"].as_u64().unwrap();
        let copy = s.doc.world_body_name(&s.model.state(), "KB", k, &[second]);
        let copy_loose = s.doc.world_body_name(&s.model.state(), "KL", k, &[second]);
        assert_ne!(copy, "KB", "the copy shows the body under a name of its own");
        let (first_key, copy_key) = (format!("o:{first}/g{group}"), format!("o:{second}/g{group}"));

        // Hiding the copy's group contents hides the copy's body, not the first placement's.
        run(&mut s, "browser.visibility", json!({"tree_folders": [copy_key.clone()], "contents": true, "visible": false}));
        assert!(s.body_visible("KB") && !s.body_visible(&copy), "{:?}", s.visibility.hidden_bodies);
        // Showing them shows the copy's body and leaves the first placement's own hide alone.
        run(&mut s, "browser.visibility", json!({"items": ["KB"], "visible": false}));
        run(&mut s, "browser.visibility", json!({"tree_folders": [copy_key.clone()], "contents": true, "visible": true}));
        assert!(!s.body_visible("KB") && s.body_visible(&copy), "{:?}", s.visibility.hidden_bodies);
        // The first placement's group still shows the first placement's body.
        run(&mut s, "browser.visibility", json!({"tree_folders": [first_key], "contents": true, "visible": true}));
        assert!(s.body_visible("KB") && s.body_visible(&copy), "{:?}", s.visibility.hidden_bodies);

        // The copy's Bodies folder (#29120): the folder, its group and every body of that copy,
        // without touching the first placement.
        let (first_folder, copy_folder) = (format!("o:{first}/bodies"), format!("o:{second}/bodies"));
        let r = run(&mut s, "browser.visibility", json!({"tree_folders": [copy_folder.clone()], "contents": true, "visible": false}));
        assert_eq!(r["changed"], 4, "the copy's folder, its group and two bodies: {r}");
        assert!(s.folder_hidden(&copy_folder) && s.folder_hidden(&copy_key));
        assert!(!s.body_visible(&copy) && !s.body_visible(&copy_loose));
        assert!(!s.folder_hidden(&first_folder) && s.body_visible("KB") && s.body_visible("KL"));
        run(&mut s, "browser.visibility", json!({"items": ["KB"], "visible": false}));
        run(&mut s, "browser.visibility", json!({"tree_folders": [copy_folder], "contents": true, "visible": true}));
        assert!(!s.folder_hidden(&copy_key) && s.body_visible(&copy) && s.body_visible(&copy_loose));
        assert!(!s.body_visible("KB") && s.body_visible("KL"), "the first placement keeps its own state");
        run(&mut s, "browser.visibility", json!({"tree_folders": [first_folder], "contents": true, "visible": true}));
        assert!(s.body_visible("KB") && s.body_visible("KL"));

        // A placement that does not hold the group or folder is refused, and nothing changes: a
        // missing one, one spelt another way, or a placement of another component.
        run(&mut s, "component.activate", json!({"component": 0}));
        let other = run(&mut s, "component.create", json!({"name": "L"}))["occurrence"].as_u64().unwrap();
        let before = s.visibility.clone();
        for key in [
            format!("o:999999/g{group}"),
            format!("o:0{second}/g{group}"),
            format!("o:{other}/g{group}"),
            "o:999999/bodies".to_string(),
            format!("o:0{second}/bodies"),
        ] {
            let p = json!({"tree_folders": [key], "contents": true, "visible": false});
            assert!(s.execute("browser.visibility", &p).is_err(), "{p}");
        }
        assert_eq!(s.visibility, before);
    }

    fn strs(v: &Value, k: &str) -> Vec<String> {
        v.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
    }

    #[test]
    fn expand_and_collapse_all_return_tree_keys_and_are_not_undoable() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        let g = run(&mut s, "browser.group", json!({"folder": "bodies"}))["group"].as_u64().unwrap();
        let created = run(&mut s, "component.create", json!({"name": "Part"}));
        let occ = created["occurrence"].as_u64().unwrap();
        let n = s.undo.len();

        let expanded = run(&mut s, "browser.expand_all", json!({}));
        assert_eq!(expanded["open"], true);
        let open = strs(&expanded, "open_by_default");
        let closed = strs(&expanded, "closed_by_default");
        assert!(open.contains(&"c0".into()), "{open:?}");
        assert!(open.contains(&"c0/bodies".into()), "{open:?}");
        assert!(open.contains(&format!("c0/g{g}")), "{open:?}");
        assert!(open.contains(&"c0/sketches".into()), "{open:?}");
        assert!(open.contains(&format!("o:{occ}")), "{open:?}");
        assert!(closed.contains(&"origin".into()) && closed.contains(&"namedviews".into()) && closed.contains(&"docsettings".into()), "{closed:?}");
        assert!(closed.contains(&"c0/features".into()), "{closed:?}");
        assert_eq!(s.undo.len(), n, "display-only: no undo step");

        let collapsed = run(&mut s, "browser.collapse_all", json!({}));
        assert_eq!(collapsed["open"], false);
        let open = strs(&collapsed, "open_by_default");
        assert!(!open.contains(&"c0".into()), "the design row stays visible: {open:?}");
        assert!(open.contains(&"c0/bodies".into()) && open.contains(&format!("o:{occ}")), "{open:?}");

        let below = run(&mut s, "browser.collapse_all", json!({"path": [occ]}));
        let open = strs(&below, "open_by_default");
        assert!(!open.contains(&format!("o:{occ}")), "the clicked row stays open: {open:?}");
        assert!(!open.contains(&"c0/bodies".into()), "{open:?}");
        assert!(strs(&below, "closed_by_default").iter().all(|k| !k.starts_with("c0") && k != "origin"), "{below}");

        let only = run(&mut s, "browser.expand_all", json!({"component": created["component"]}));
        let open = strs(&only, "open_by_default");
        assert!(open.iter().any(|k| k.starts_with('c') && k != "c0" && !k.starts_with("c0/")), "{open:?}");
        assert!(!open.contains(&format!("o:{occ}")), "{open:?}");
    }

    /// #33144: 100 racks of 100 parts use just 200 occurrences. Both the placement rows
    /// and the Origin rows under them exceed 10,000, in different default-fold lists.
    #[test]
    fn expand_and_collapse_all_reach_every_row_in_a_large_repeated_assembly() {
        let mut s = Session::default();
        let doc = s.doc_mut();
        let rack = doc.add_component_unplaced(Some("Rack"), 0).unwrap();
        let part = doc.add_component_unplaced(Some("Part"), rack).unwrap();
        let racks: Vec<_> = (0..100).map(|_| doc.add_occurrence(rack, 0, solidcraft_doc::IDENTITY).unwrap()).collect();
        let parts: Vec<_> = (0..100).map(|_| doc.add_occurrence(part, rack, solidcraft_doc::IDENTITY).unwrap()).collect();
        let undo = s.undo.len();
        for (command, expand) in [("browser.collapse_all", false), ("browser.expand_all", true)] {
            let reply = run(&mut s, command, json!({}));
            assert_eq!(reply["open"], expand);
            let open = strs(&reply, "open_by_default");
            let closed = strs(&reply, "closed_by_default");
            assert_eq!(open.len(), 10_100 + usize::from(expand));
            assert_eq!(closed.len(), 10_100 + 3);
            assert_eq!(open.iter().any(|key| key == "c0"), expand);
            for rack in &racks {
                for part in &parts {
                    let key = format!("o:{rack}/{part}");
                    assert!(open.binary_search(&key).is_ok(), "{key}");
                    assert!(closed.binary_search(&format!("{key}/origin")).is_ok(), "{key}");
                }
            }

            let below = run(&mut s, command, json!({"path":[racks[0]]}));
            let branch = strs(&below, "open_by_default");
            assert_eq!(branch.len(), 100 + usize::from(expand));
            let parent = format!("o:{}", racks[0]);
            assert_eq!(branch.contains(&parent), expand);
            assert!(parts.iter().all(|id| branch.contains(&format!("{parent}/{id}"))));
        }
        assert_eq!(s.undo.len(), undo);
    }

    /// Use small budgets to exercise each independent limit without allocating
    /// hundreds of thousands of rows. The design has four root keys, plus two
    /// keys for each placement, even when both placements share one component.
    #[test]
    fn expand_and_collapse_all_bound_rows_bytes_and_placements_while_walking() {
        let mut s = Session::default();
        let doc = s.doc_mut();
        let part = doc.add_component(Some("Part"), 0).unwrap();
        doc.add_occurrence(part, 0, solidcraft_doc::IDENTITY).unwrap();
        let mut keys = super::FoldKeys::new("browser.expand_all");
        keys.rows_left = 8;
        keys.placements_left = 3;
        super::walk_fold(&s, &[], true, super::FoldMode::ExpandAll, &mut keys).unwrap();
        let bytes = super::MAX_FOLD_KEY_BYTES - keys.bytes_left;
        assert_eq!((keys.rows_left, keys.placements_left), (0, 0));
        for (limit, message) in [(0, "browser rows"), (1, "key size"), (2, "placements")] {
            let mut keys = super::FoldKeys::new("browser.collapse_all");
            match limit {
                0 => keys.rows_left = 7,
                1 => keys.bytes_left = bytes - 1,
                _ => keys.placements_left = 2,
            }
            let err = super::walk_fold(&s, &[], true, super::FoldMode::CollapseAll, &mut keys).unwrap_err();
            assert!(err.to_string().contains(message), "{err}");
            assert!(keys.open.len() + keys.closed.len() < 8);
        }
    }

    /// #11866: Collapse All on the whole tree rolls up every nested level, placements inside
    /// placements and their folders included, and one placement that cannot be placed doesn't
    /// stop it.
    #[test]
    fn collapse_all_folds_every_nested_placement_and_survives_a_broken_one() {
        let mut s = Session::default();
        let a = run(&mut s, "component.create", json!({"name": "A"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        let b = run(&mut s, "component.create", json!({"name": "B"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.finish", json!({}));
        let c = run(&mut s, "component.create", json!({"name": "C"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let [a, b, c] = [&a, &b, &c].map(|r| r["occurrence"].as_u64().unwrap());
        let nested = [
            format!("o:{a}"),
            format!("o:{a}/bodies"),
            format!("o:{a}/{b}"),
            format!("o:{a}/{b}/bodies"),
            format!("o:{a}/{b}/sketches"),
            format!("o:{a}/{b}/{c}"),
        ];

        let open = strs(&run(&mut s, "browser.collapse_all", json!({})), "open_by_default");
        for key in &nested {
            assert!(open.contains(key), "{key} folds: {open:?}");
        }

        // A placement whose transform went bad still has a row, and so do the ones under it.
        if let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.id == b) {
            o.transform[0][0] = f64::NAN;
        }
        assert!(s.occurrence_placement(&[a, b]).is_err());
        let open = strs(&run(&mut s, "browser.collapse_all", json!({})), "open_by_default");
        for key in &nested {
            assert!(open.contains(key), "{key} folds with a broken placement: {open:?}");
        }
    }

    #[test]
    fn expand_and_collapse_all_refuse_hostile_scope() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        let created = run(&mut s, "component.create", json!({"name": "Part"}));
        let occ = created["occurrence"].as_u64().unwrap();
        let g = run(&mut s, "browser.group", json!({"component": 0, "folder": "bodies", "name": "RootGroup"}))["group"].as_u64().unwrap();
        for (cmd, p) in [
            ("browser.expand_all", json!({"path": []})),
            ("browser.expand_all", json!({"path": "o:1"})),
            ("browser.expand_all", json!({"path": [999]})),
            ("browser.expand_all", json!({"component": "root"})),
            ("browser.collapse_all", json!({"component": 99})),
            ("browser.collapse_all", json!({"path": [occ], "component": 0})),
            ("browser.expand_all", json!({"folder": "origin"})),
            ("browser.expand_all", json!({"folder": "bodies", "group": g})),
            ("browser.collapse_all", json!({"group": 999_999})),
            ("browser.collapse_all", json!({"group": g, "path": [occ]})),
            ("browser.collapse_all", json!({"group": g, "component": created["component"]})),
            (
                "browser.expand_all",
                json!({"path": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65]}),
            ),
        ] {
            assert!(s.execute(cmd, &p).is_err(), "{cmd} {p}");
        }
        assert!(s.execute("browser.expand_all", &json!({})).is_ok());
    }

    /// `component: -1`, `1.5` or `"3"` was read as 0, so a group, a move or an order landed in the
    /// design's own folders instead of the component the caller named.
    #[test]
    fn a_component_that_is_no_whole_number_is_refused_not_read_as_the_design() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        let made = run(&mut s, "component.create", json!({"name": "Part"}));
        let part = made["component"].as_u64().unwrap();
        let before = s.doc.browser_groups.len();
        for component in [json!(-1), json!(1.5), json!(-0.5), json!("3"), json!(true), json!(1e19), json!([0])] {
            for (cmd, p) in [
                ("browser.group", json!({"folder": "bodies", "name": "G", "component": component})),
                ("browser.move", json!({"folder": "bodies", "items": ["Box1"], "component": component})),
                ("browser.order", json!({"folder": "bodies", "order": ["Box1"], "component": component})),
            ] {
                let e = s.execute(cmd, &p).unwrap_err().to_string();
                assert!(e.contains("`component` must be a whole number, 0 or more"), "{cmd} {p}: {e}");
            }
        }
        assert_eq!(s.doc.browser_groups.len(), before, "a refused call left a group behind");
        // Left out, null and 0 are the design; a component's id names that component.
        run(&mut s, "browser.group", json!({"folder": "bodies", "name": "Left out"}));
        run(&mut s, "browser.group", json!({"folder": "bodies", "name": "Null", "component": null}));
        run(&mut s, "browser.group", json!({"folder": "bodies", "name": "Zero", "component": 0}));
        run(&mut s, "browser.group", json!({"folder": "bodies", "name": "Part's", "component": part}));
        let in_component = |c: u64| s.doc.browser_groups.iter().filter(|g| g.component == c).count();
        assert_eq!((in_component(0), in_component(part)), (3, 1));
    }

    #[test]
    fn expand_and_collapse_all_scope_to_folder_or_group_branch_and_have_shortcuts() {
        assert_eq!(
            (crate::find_command("browser.expand_all").unwrap().shortcut, crate::find_command("browser.collapse_all").unwrap().shortcut),
            (Some("Alt+Shift+E"), Some("Alt+Shift+C"))
        );
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
        let outer = run(&mut s, "browser.group", json!({"folder": "bodies", "name": "Outer", "items": ["A"]}))["group"].as_u64().unwrap();
        let inner = run(&mut s, "browser.group", json!({"folder": "bodies", "name": "Inner", "parent": outer}))["group"].as_u64().unwrap();
        let sk_g = run(&mut s, "browser.group", json!({"folder": "sketches", "name": "SketchesGroup"}))["group"].as_u64().unwrap();

        // Folder scope: bodies folder + its groups only (not sketches groups).
        let exp_folder = run(&mut s, "browser.expand_all", json!({"component": 0, "folder": "bodies"}));
        assert_eq!(strs(&exp_folder, "open_by_default"), vec!["c0/bodies", &format!("c0/g{outer}"), &format!("c0/g{inner}")]);
        let col_folder = run(&mut s, "browser.collapse_all", json!({"component": 0, "folder": "bodies"}));
        assert_eq!(strs(&col_folder, "open_by_default"), vec![format!("c0/g{outer}"), format!("c0/g{inner}")]);
        assert!(!strs(&col_folder, "open_by_default").contains(&format!("c0/g{sk_g}")));

        // Group scope: group + nested subgroups on expand; only nested subgroups on collapse (clicked group stays open).
        let exp_group = run(&mut s, "browser.expand_all", json!({"group": outer}));
        assert_eq!(strs(&exp_group, "open_by_default"), vec![format!("c0/g{outer}"), format!("c0/g{inner}")]);
        let col_group = run(&mut s, "browser.collapse_all", json!({"group": outer}));
        assert_eq!(strs(&col_group, "open_by_default"), vec![format!("c0/g{inner}")]);

        // Placement-scoped folder and group keys use `o:<path>`.
        let created = run(&mut s, "component.create", json!({"name": "Part"}));
        let comp = created["component"].as_u64().unwrap();
        let occ = created["occurrence"].as_u64().unwrap();
        let pg = run(&mut s, "browser.group", json!({"component": comp, "folder": "bodies", "name": "PartGroup"}))["group"].as_u64().unwrap();
        let sub =
            run(&mut s, "browser.group", json!({"component": comp, "folder": "bodies", "name": "Sub", "parent": pg}))["group"].as_u64().unwrap();
        let exp_occ_folder = run(&mut s, "browser.expand_all", json!({"path": [occ], "folder": "bodies"}));
        assert_eq!(strs(&exp_occ_folder, "open_by_default"), vec![format!("o:{occ}/bodies"), format!("o:{occ}/g{pg}"), format!("o:{occ}/g{sub}")]);
        let col_occ_group = run(&mut s, "browser.collapse_all", json!({"path": [occ], "group": pg}));
        assert_eq!(strs(&col_occ_group, "open_by_default"), vec![format!("o:{occ}/g{sub}")]);
    }

    #[test]
    fn expand_visible_opens_visible_branches_and_closes_hidden_and_metadata_rows() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "RootBody"}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.finish", json!({}));
        let open_group =
            run(&mut s, "browser.group", json!({"folder": "bodies", "name": "OpenGroup", "items": ["RootBody"]}))["group"].as_u64().unwrap();
        let hidden_group = run(&mut s, "browser.group", json!({"folder": "bodies", "name": "HiddenGroup"}))["group"].as_u64().unwrap();
        let nested_under_hidden =
            run(&mut s, "browser.group", json!({"folder": "bodies", "name": "NestedHidden", "parent": hidden_group}))["group"].as_u64().unwrap();

        let vis_part = run(&mut s, "component.create", json!({"name": "VisiblePart"}));
        let vis_occ = vis_part["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "component.activate", json!({"component": 0}));

        let hid_part = run(&mut s, "component.create", json!({"name": "HiddenPart"}));
        let hid_occ = hid_part["occurrence"].as_u64().unwrap();
        let hid_child = run(&mut s, "component.create", json!({"name": "HiddenChild", "parent_path": [hid_occ]}))["occurrence"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component": 0}));

        // Hide the body inside root Bodies (open-eye folder still expands), hide HiddenGroup,
        // hide VisiblePart's Sketches folder, hide HiddenPart, and hide root Origin.
        run(&mut s, "browser.visibility", json!({"items": ["RootBody"], "visible": false}));
        run(
            &mut s,
            "browser.visibility",
            json!({"tree_folders": [format!("c0/g{hidden_group}"), format!("o:{vis_occ}/sketches")], "visible": false}),
        );
        run(&mut s, "browser.visibility", json!({"paths": [[hid_occ]], "visible": false}));
        s.visibility.origin_hidden = Some(true);
        s.visibility.shown_component_origins.push(vec![vis_occ]);

        let n = s.undo.len();
        let r = run(&mut s, "browser.expand_visible", json!({}));
        assert_eq!(s.undo.len(), n, "display-only: no undo step");
        assert_eq!(r["open"], true);
        let open = strs(&r, "open_by_default");
        let closed = strs(&r, "closed_by_default");
        let close = strs(&r, "close");

        assert!(open.contains(&"c0".into()), "{open:?}");
        assert!(open.contains(&"c0/bodies".into()), "open-eye folder expands even when its body is hidden: {open:?}");
        assert!(open.contains(&format!("c0/g{open_group}")), "{open:?}");
        assert!(open.contains(&format!("o:{vis_occ}")), "{open:?}");
        assert!(open.contains(&format!("o:{vis_occ}/bodies")), "{open:?}");
        assert!(closed.contains(&format!("o:{vis_occ}/origin")), "shown component origin opens: {closed:?}");

        assert!(close.contains(&"docsettings".into()), "{close:?}");
        assert!(close.contains(&"namedviews".into()), "{close:?}");
        assert!(close.contains(&"origin".into()), "hidden root origin closes: {close:?}");
        assert!(close.contains(&"c0/features".into()), "{close:?}");
        assert!(close.contains(&format!("c0/g{hidden_group}")), "{close:?}");
        assert!(close.contains(&format!("c0/g{nested_under_hidden}")), "{close:?}");
        assert!(close.contains(&format!("o:{vis_occ}/sketches")), "{close:?}");
        assert!(close.contains(&format!("o:{vis_occ}/features")), "{close:?}");
        assert!(close.contains(&format!("o:{hid_occ}")), "hidden placement closes: {close:?}");
        assert!(!open.contains(&format!("o:{hid_occ}/{hid_child}")), "hidden subtree is not expanded: {open:?}");

        // Showing root Origin puts it in closed_by_default instead of close.
        s.visibility.origin_hidden = Some(false);
        let r2 = run(&mut s, "browser.expand_visible", json!({}));
        assert!(strs(&r2, "closed_by_default").contains(&"origin".into()));
        assert!(!strs(&r2, "close").contains(&"origin".into()));

        // Scoped to a hidden folder / group / placement closes that branch cleanly.
        let scoped_folder = run(&mut s, "browser.expand_visible", json!({"path": [vis_occ], "folder": "sketches"}));
        assert!(strs(&scoped_folder, "close").contains(&format!("o:{vis_occ}/sketches")));
        let scoped_group = run(&mut s, "browser.expand_visible", json!({"group": hidden_group}));
        assert!(strs(&scoped_group, "close").contains(&format!("c0/g{hidden_group}")));
        assert!(strs(&scoped_group, "close").contains(&format!("c0/g{nested_under_hidden}")));
        let scoped_occ = run(&mut s, "browser.expand_visible", json!({"path": [hid_occ]}));
        assert_eq!(strs(&scoped_occ, "close"), vec![format!("o:{hid_occ}")]);

        // Hostile scopes are refused just like expand_all.
        assert!(s.execute("browser.expand_visible", &json!({"path": []})).is_err());
        assert!(s.execute("browser.expand_visible", &json!({"folder": "origin"})).is_err());
    }

    #[test]
    fn expand_visible_handles_annotations_and_rollback_sketches() {
        // A consumed sketch right before the history marker has its eye off in the Browser, so
        // Expand All Visible closes its children row instead of following the viewport marker override.
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        let line = run(&mut s, "sketch.line", json!({"points": [[20, 0], [25, 0]]}))["curves"][0].as_str().unwrap().to_string();
        run(&mut s, "sketch.pattern.circular", json!({"entities": [line], "center": [20, 5], "count": 4}));
        run(&mut s, "sketch.finish", json!({}));
        let sketch_id = s.doc.features.last().unwrap().id;
        run(&mut s, "solid.extrude", json!({"distance": 5}));
        run(&mut s, "timeline.rollback", json!({"position": 1}));
        let sketch_key = format!("s:{sketch_id}/patterns");
        let r = run(&mut s, "browser.expand_visible", json!({}));
        assert!(strs(&r, "close").contains(&sketch_key), "consumed sketch before marker closes: {r}");
        assert!(!strs(&r, "open_by_default").contains(&sketch_key), "{r}");
        run(&mut s, "browser.visibility", json!({"items": [sketch_id], "visible": true}));
        let r = run(&mut s, "browser.expand_visible", json!({}));
        assert!(strs(&r, "open_by_default").contains(&sketch_key), "explicitly shown sketch opens: {r}");
        assert!(!strs(&r, "close").contains(&sketch_key), "{r}");

        // Annotations folder, planes with children, and unattached notes follow their Browser eyes.
        let mut s = Session::default();
        let plane_vis = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
        let plane_hid = run(&mut s, "annotation.plane.add", json!({"on": {"view": "top"}}))["plane"].as_u64().unwrap();
        let plane_empty = run(&mut s, "annotation.plane.add", json!({"on": {"view": "right"}}))["plane"].as_u64().unwrap();
        run(&mut s, "note.add", json!({"anchor": [0, 0, 0], "text": "Visible plane note", "plane": plane_vis}));
        run(&mut s, "note.add", json!({"anchor": [0, 0, 0], "text": "Hidden plane note", "plane": plane_hid}));
        run(&mut s, "note.add", json!({"anchor": [0, 0, 0], "text": "Unattached note"}));
        run(&mut s, "annotation.plane.edit", json!({"plane": plane_hid, "set": {"hidden": true}}));

        let vis_key = format!("annotation_plane:{plane_vis}");
        let hid_key = format!("annotation_plane:{plane_hid}");
        let empty_key = format!("annotation_plane:{plane_empty}");
        let r = run(&mut s, "browser.expand_visible", json!({}));
        let open = strs(&r, "open_by_default");
        let close = strs(&r, "close");
        assert!(open.contains(&"c0/annotations".into()), "{open:?}");
        assert!(open.contains(&vis_key), "{open:?}");
        assert!(open.contains(&"c0/annotations/notes".into()), "{open:?}");
        assert!(close.contains(&hid_key), "{close:?}");
        assert!(!open.contains(&empty_key) && !close.contains(&empty_key), "empty plane has no fold row: {r}");

        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/annotations/notes"], "visible": false}));
        let r = run(&mut s, "browser.expand_visible", json!({}));
        assert!(strs(&r, "close").contains(&"c0/annotations/notes".into()), "{r}");
        assert!(!strs(&r, "open_by_default").contains(&"c0/annotations/notes".into()), "{r}");

        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/annotations"], "visible": false}));
        let r = run(&mut s, "browser.expand_visible", json!({}));
        let close = strs(&r, "close");
        assert!(close.contains(&"c0/annotations".into()), "{close:?}");
        assert!(close.contains(&vis_key), "{close:?}");
        assert!(close.contains(&hid_key), "{close:?}");
        assert!(close.contains(&"c0/annotations/notes".into()), "{close:?}");

        let collapsed = run(&mut s, "browser.collapse_all", json!({}));
        let open = strs(&collapsed, "open_by_default");
        assert!(open.contains(&"c0/annotations".into()), "{open:?}");
        assert!(open.contains(&vis_key), "{open:?}");
        assert!(open.contains(&hid_key), "{open:?}");
        assert!(open.contains(&"c0/annotations/notes".into()), "{open:?}");
    }

    /// A path is valid even when a full walk of a repeated module stops before reaching it.
    #[test]
    fn feature_visibility_finds_one_path_beyond_the_placement_walk() {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name":"Part"}));
        let feature = run(&mut s, "solid.box", json!({"length":5, "width":5, "height":5, "body_name":"Block"}))["feature"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component":0}));
        let first = part["occurrence"].as_u64().unwrap();
        let component = part["component"].as_u64().unwrap();
        let doc = s.doc_mut();
        let mut path = Vec::new();
        let mut parent = 0;
        // The walk descends into the last sibling first. Follow the first child at every level.
        for _ in 0..5 {
            let group = doc.add_component(None, parent).unwrap();
            path.push(doc.occurrences.last().unwrap().id);
            for _ in 1..10 {
                doc.add_occurrence(group, parent, solidcraft_doc::IDENTITY).unwrap();
            }
            parent = group;
        }
        doc.components.iter_mut().find(|c| c.id == component).unwrap().parent = parent;
        doc.occurrences.iter_mut().find(|o| o.id == first).unwrap().parent = parent;
        for _ in 1..10 {
            doc.add_occurrence(component, parent, solidcraft_doc::IDENTITY).unwrap();
        }
        path.push(first);
        assert!(!doc.placements_complete());
        let hide = json!({"visible":false, "features":[feature], "path":path});
        let show = json!({"visible":true, "features":[feature], "path":path});
        assert_eq!(run(&mut s, "browser.visibility", hide)["changed"], 1);
        assert_eq!(s.visibility.hidden_bodies, ["Block"]);
        let mut invalid = path;
        invalid[0] = first;
        assert!(s.execute("browser.visibility", &json!({"visible":true, "features":[feature], "path":invalid})).is_err());
        assert_eq!(s.visibility.hidden_bodies, ["Block"]);
        assert_eq!(run(&mut s, "browser.visibility", show)["changed"], 1);
        assert!(s.visibility.hidden_bodies.is_empty());
    }

    /// #5099: a feature's bodies show and hide by the feature, in every placement or one.
    #[test]
    fn a_feature_shows_and_hides_the_bodies_it_made() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut s, "solid.sphere", json!({"diameter": 4, "center": [30, 0, 0]}));
        // A join makes no body of its own.
        run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 20, "operation": "join"}));
        let hide = |s: &mut Session, p: Value| run(s, "browser.visibility", p)["visibility"]["hidden_bodies"].clone();
        assert_eq!(hide(&mut s, json!({"visible": false, "features": ["Sphere1"]})), json!(["Body2"]));
        assert_eq!(hide(&mut s, json!({"visible": true, "features": ["Sphere1"]})), json!([]));
        for (p, why) in [
            (json!({"visible": false, "features": ["Box2"]}), "made no bodies"),
            (json!({"visible": false, "features": ["Nope"]}), "no feature"),
            (json!({"visible": false, "features": ["Box1"], "items": ["Body2"]}), "not several"),
        ] {
            let e = s.execute("browser.visibility", &p).expect_err("refused").to_string();
            assert!(e.contains(why), "{p}: {e}");
        }

        // A component placed twice: every instance's body, or one placement's.
        let first = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 40, 0]}));
        let second = run(&mut s, "occurrence.copy", json!({"occurrence": first}))["occurrence"].as_u64().unwrap();
        let all = hide(&mut s, json!({"visible": false, "features": ["Box3"]}));
        assert_eq!(all.as_array().unwrap().len(), 2, "{all}");
        hide(&mut s, json!({"visible": true, "features": ["Box3"]}));
        let one = hide(&mut s, json!({"visible": false, "features": ["Box3"], "path": [second]}));
        assert_eq!(one.as_array().unwrap().len(), 1, "{one}");
        assert!(all.as_array().unwrap().contains(&one[0]) && one[0] != all[0], "the copy's body: {one} of {all}");
        let e = s.execute("browser.visibility", &json!({"visible": false, "features": ["Sphere1"], "path": [first]})).expect_err("other component");
        assert!(e.to_string().contains("component"), "{e}");
    }

    /// A name two features share hides neither: it is refused with both ids, as `timeline.*`
    /// refuses it, instead of hiding the first feature's bodies only. A sketch of that name does
    /// not count, since sketches are given in `items`.
    #[test]
    fn a_feature_name_two_features_share_is_refused_with_their_ids() {
        let mut s = Session::default();
        let a =
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A", "name": "Peg"}))["feature"].as_u64().unwrap();
        let b =
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [30, 0, 0], "body_name": "B", "name": "Peg"}))["feature"]
                .as_u64()
                .unwrap();
        let e = s.execute("browser.visibility", &json!({"visible": false, "features": ["Peg"]})).expect_err("ambiguous").to_string();
        assert!(e.contains(&format!("several features are called `Peg` (ids {a}, {b})")), "{e}");
        assert!(s.visibility.hidden_bodies.is_empty(), "nothing is hidden: {:?}", s.visibility.hidden_bodies);
        let hidden = run(&mut s, "browser.visibility", json!({"visible": false, "features": [b]}))["visibility"]["hidden_bodies"].clone();
        assert_eq!(hidden, json!(["B"]), "an id still names one of them");
        // A sketch and a feature may share a name: the feature is the one meant here.
        run(&mut s, "browser.visibility", json!({"visible": true, "features": [b]}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lid"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 40], "p1": [4, 44]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Lid", "distance": 2, "operation": "new_body", "body_name": "C", "name": "Lid"}));
        let hidden = run(&mut s, "browser.visibility", json!({"visible": false, "features": ["Lid"]}))["visibility"]["hidden_bodies"].clone();
        assert_eq!(hidden, json!(["C"]));
    }

    #[test]
    fn visibility_rejects_path_without_features_and_conflicting_selectors() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Root"}));
        let first = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
        let box_id = run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 40, 0]}))["feature"].as_u64().unwrap();
        let second = run(&mut s, "occurrence.copy", json!({"occurrence": first}))["occurrence"].as_u64().unwrap();

        for (params, expected_terms) in [
            (json!({"visible": false, "path": [first]}), vec!["path", "features", "paths"]),
            (json!({"visible": false, "path": [first], "folder": "all"}), vec!["path", "features", "paths"]),
            (json!({"visible": false, "path": [first], "items": ["Root"]}), vec!["path", "features", "paths"]),
            (json!({"visible": false, "path": [first], "paths": [[first]]}), vec!["path", "features", "paths"]),
            (json!({"visible": false, "path": [first], "tree_folders": ["c0/bodies"]}), vec!["path", "features", "paths"]),
            (json!({"visible": true, "path": [first], "unisolate": true}), vec!["unisolate takes no targets"]),
            (json!({"visible": false, "paths": [[first]], "features": [box_id]}), vec!["not several"]),
            (json!({"visible": false, "tree_folders": ["c0/bodies"], "features": [box_id]}), vec!["not several"]),
        ] {
            let before = s.visibility.clone();
            let err = s.execute("browser.visibility", &params).expect_err("must reject").to_string();
            for term in expected_terms {
                assert!(err.contains(term), "{params}: expected `{term}` in `{err}`");
            }
            assert_eq!(s.visibility, before, "{params}: rejected call must not mutate visibility");
        }

        run(&mut s, "browser.visibility", json!({"visible": false, "features": [box_id], "path": [second]}));
        assert_eq!(s.visibility.hidden_bodies.len(), 1);
        run(&mut s, "browser.visibility", json!({"visible": true, "features": [box_id], "path": [second]}));
        assert!(s.visibility.hidden_bodies.is_empty());

        run(&mut s, "browser.visibility", json!({"visible": false, "paths": [[first]]}));
        assert_eq!(s.visibility.hidden_occurrences, vec![vec![first]]);

        run(&mut s, "browser.visibility", json!({"visible": true, "path": null, "folder": "bodies"}));
        assert!(s.visibility.hidden_occurrences.is_empty());
        assert!(s.visibility.hidden_bodies.is_empty());
    }

    use solidcraft_doc::ids::ObjectId;
    use solidcraft_doc::{BrowserEntry, MAX_GROUP_NESTING};

    fn three_bodies(s: &mut Session) {
        for (i, name) in ["A", "B", "C"].into_iter().enumerate() {
            run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [i as f64 * 20.0, 0, 0], "body_name": name}));
        }
    }

    /// The group a `browser.group` reply names.
    fn made_group(reply: &Value) -> ObjectId {
        ObjectId::from_json(&reply["group"]).unwrap()
    }

    fn new_group(s: &mut Session, mut p: Value) -> ObjectId {
        p["folder"] = json!("bodies");
        made_group(&run(s, "browser.group", p))
    }

    fn state(s: &Session) -> (Vec<solidcraft_doc::BrowserGroup>, std::collections::BTreeMap<String, Vec<BrowserEntry>>) {
        (s.doc.browser_groups.clone(), s.doc.browser_order.clone())
    }

    fn refused(s: &mut Session, id: &str, p: Value) {
        let before = s.doc.to_json();
        let r = s.execute(id, &p);
        assert!(matches!(r, Err(crate::EngineError::BadParams { .. })), "{id} {p}: {r:?}");
        assert_eq!(s.doc.to_json(), before, "{id} {p}: a refused command changes nothing");
    }

    /// Nest a group, order groups and components, ungroup; each step undoes and redoes, and none of
    /// it evaluates anything.
    #[test]
    fn groups_nest_reorder_and_ungroup_with_undo_redo_and_no_evaluation() {
        let mut s = Session::default();
        three_bodies(&mut s);
        let mut placed = Vec::new();
        for name in ["P", "Q"] {
            placed.push(run(&mut s, "component.create", json!({"name": name}))["occurrence"].as_u64().unwrap());
            run(&mut s, "component.activate", json!({"component": 0}));
        }
        let mut states = vec![state(&s)];
        s.evaluations = 0;
        let outer = new_group(&mut s, json!({"items": ["A"]}));
        states.push(state(&s));
        // The inner group takes its component and folder from the parent.
        let inner = made_group(&run(&mut s, "browser.group", json!({"parent": outer, "items": ["B"]})));
        states.push(state(&s));
        let g = s.doc.browser_group(inner).unwrap();
        assert_eq!((g.parent, g.component, g.folder.as_str()), (Some(outer), 0, "bodies"));
        run(&mut s, "browser.order", json!({"folder": "components", "order": [placed[1].to_string(), placed[0].to_string()]}));
        states.push(state(&s));
        let mut shown = placed.clone();
        s.doc.sort_placements(0, &mut shown);
        assert_eq!(shown, [placed[1], placed[0]]);
        run(&mut s, "browser.order", json!({"folder": "bodies", "order": ["C", outer]}));
        states.push(state(&s));
        run(&mut s, "browser.move", json!({"folder": "bodies", "items": [inner], "before": "C"}));
        states.push(state(&s));
        assert_eq!(s.doc.ordered_entries(0, "bodies", None), [BrowserEntry::Group(inner), "C".into(), BrowserEntry::Group(outer)]);
        run(&mut s, "browser.ungroup", json!({"group": outer}));
        states.push(state(&s));
        // The group's items go where it was.
        assert_eq!(s.doc.browser_order["0/bodies"], [BrowserEntry::Group(inner), "C".into(), "A".into()]);
        for i in (0..states.len() - 1).rev() {
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(state(&s), states[i], "undo to step {i}");
        }
        for (i, expected) in states.iter().enumerate().skip(1) {
            run(&mut s, "edit.redo", json!({}));
            assert_eq!(state(&s), *expected, "redo to step {i}");
        }
        assert_eq!(s.evaluations, 0, "changing only the browser evaluates nothing");
    }

    #[test]
    fn nesting_and_ordering_that_cannot_stand_are_refused() {
        let mut s = Session::default();
        three_bodies(&mut s);
        let part = run(&mut s, "component.create", json!({"name": "Part"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let outer = new_group(&mut s, json!({"items": ["A"]}));
        let inner = new_group(&mut s, json!({"parent": outer}));
        // A group inside itself or its own child.
        refused(&mut s, "browser.move", json!({"folder": "bodies", "items": [outer], "group": outer}));
        refused(&mut s, "browser.move", json!({"folder": "bodies", "items": [outer], "group": inner}));
        // Past eight levels, by a new group or by moving one with a child of its own.
        let mut chain = vec![new_group(&mut s, json!({}))];
        while chain.len() < MAX_GROUP_NESTING {
            chain.push(new_group(&mut s, json!({"parent": chain[chain.len() - 1]})));
        }
        refused(&mut s, "browser.group", json!({"folder": "bodies", "parent": chain[MAX_GROUP_NESTING - 1]}));
        let heavy = new_group(&mut s, json!({}));
        new_group(&mut s, json!({"parent": heavy}));
        refused(&mut s, "browser.move", json!({"folder": "bodies", "items": [heavy], "group": chain[MAX_GROUP_NESTING - 2]}));
        // A parent that is missing, or in another folder or component.
        refused(&mut s, "browser.group", json!({"folder": "bodies", "parent": 424242}));
        refused(&mut s, "browser.group", json!({"folder": "sketches", "parent": outer}));
        refused(&mut s, "browser.group", json!({"parent": outer, "component": part["component"]}));
        // Orders and moves naming a group that cannot be there; a number is a group, not an item key.
        refused(&mut s, "browser.order", json!({"folder": "bodies", "order": [inner]}));
        refused(&mut s, "browser.order", json!({"folder": "bodies", "order": [424242]}));
        refused(&mut s, "browser.move", json!({"folder": "bodies", "items": ["B"], "before": 424242}));
        refused(&mut s, "browser.group", json!({"folder": "bodies", "items": [12]}));
        // The components folder takes placements of that component, and nothing else.
        refused(&mut s, "browser.order", json!({"folder": "components", "order": ["424242"]}));
        refused(&mut s, "browser.order", json!({"folder": "components", "order": [outer]}));
    }

    /// A body's, a named view's and a group's name is 1…128 characters, as the refusal says, not
    /// 128 bytes of its UTF-8: a hundred `ł` (200 bytes) is taken, 129 characters are not.
    #[test]
    fn body_view_and_group_names_count_characters_not_bytes() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10}));
        run(&mut s, "view.save", json!({"name": "Photo", "camera": {"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 100}}));
        let group = made_group(&run(&mut s, "browser.group", json!({"folder": "bodies", "items": ["Block"], "name": "Held"})));
        let long = "ł".repeat(100);
        run(&mut s, "body.rename", json!({"body": "Block", "name": long}));
        assert_eq!(names(&s), vec![long.clone()]);
        run(&mut s, "view.rename", json!({"view": "Photo", "name": long}));
        assert_eq!(s.doc.named_views[0].name, long);
        run(&mut s, "browser.rename_group", json!({"group": group, "name": long}));
        assert_eq!(s.doc.browser_group(group).map(|g| g.name.as_str()), Some(long.as_str()));
        let too_long = "ł".repeat(129);
        for (command, params) in [
            ("body.rename", json!({"body": long, "name": too_long})),
            ("view.rename", json!({"view": long, "name": too_long})),
            ("browser.rename_group", json!({"group": group, "name": too_long})),
        ] {
            let error = s.execute(command, &params).unwrap_err().to_string();
            assert!(error.contains("1…128 characters"), "{command}: {error}");
        }
        // Several bodies with one name count characters too, the numbered ones included.
        run(&mut s, "solid.box", json!({"body_name": "Other", "length": 5, "width": 5, "height": 5, "corner": [20, 0, 0]}));
        run(&mut s, "body.rename", json!({"bodies": [long, "Other"], "name": long}));
        let numbered = format!("{long} (2)");
        assert_eq!(names(&s), vec![long.clone(), numbered]);
        // So do the names a new group and a new view are given.
        let made = made_group(&run(&mut s, "browser.group", json!({"folder": "bodies", "items": [long], "name": long})));
        assert_eq!(s.doc.browser_group(made).map(|g| g.name.as_str()), Some(long.as_str()));
        let camera = json!({"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 100});
        let second = "ł".repeat(99);
        run(&mut s, "view.save", json!({"name": second, "camera": camera}));
        assert!(s.doc.named_views.iter().any(|v| v.name == second), "{:?}", s.doc.named_views);
        for (command, params) in
            [("browser.group", json!({"folder": "bodies", "name": too_long})), ("view.save", json!({"name": too_long, "camera": camera}))]
        {
            let error = s.execute(command, &params).unwrap_err().to_string();
            assert!(error.contains("too long"), "{command}: {error}");
        }
    }

    /// An item key is at most 256 characters, not 256 bytes, so a body with any name the rename
    /// commands take can be grouped, ordered and hidden by it: a hundred CJK characters are 300
    /// bytes.
    #[test]
    fn a_body_with_a_long_multibyte_name_can_be_grouped_ordered_and_hidden() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10}));
        let long = "中".repeat(100);
        run(&mut s, "body.rename", json!({"body": "Block", "name": long}));
        let group = made_group(&run(&mut s, "browser.group", json!({"folder": "bodies", "items": [long]})));
        assert_eq!(s.doc.browser_group(group).map(|g| g.items.clone()), Some(vec![BrowserEntry::Item(long.clone())]));
        run(&mut s, "browser.ungroup", json!({"group": group}));
        run(&mut s, "browser.order", json!({"folder": "bodies", "order": [long]}));
        run(&mut s, "browser.visibility", json!({"items": [long], "visible": false}));
        assert!(s.visibility.hidden_bodies.contains(&long), "{:?}", s.visibility);
        let too_long = "中".repeat(257);
        let error = s.execute("browser.order", &json!({"folder": "bodies", "order": [too_long]})).unwrap_err().to_string();
        assert!(error.contains("bad keys"), "{error}");
    }

    /// A body in a later placement is named by its placement path, so its world name passes 256
    /// characters with long component names; Show/Hide takes it all the same (#32032).
    #[test]
    fn a_body_in_a_later_placement_with_a_long_world_name_can_be_hidden() {
        let (outer, inner) = ("A".repeat(125), "B".repeat(125));
        let mut s = Session::default();
        let made = run(&mut s, "component.create", json!({"name": outer}));
        run(&mut s, "component.create", json!({"name": inner}));
        run(&mut s, "solid.box", json!({"body_name": "Body1", "length": 10, "width": 10, "height": 10}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.copy", json!({"occurrence": made["occurrence"], "translate": [100, 0, 0]}));
        let name = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).find(|n| n.chars().count() > 256).expect("a long world name");
        run(&mut s, "browser.visibility", json!({"items": [name], "visible": false}));
        assert!(s.visibility.hidden_bodies.contains(&name), "{:?}", s.visibility);
    }

    /// The body of K's second placement.
    const COPY: &str = "KB (Outer:1/K:2)";

    /// A component K placed twice in a component Outer (its body is `KB` and [`COPY`]), and a root
    /// body `Root`: the session and the two placements' paths.
    fn placed_twice() -> (Session, Vec<u64>, Vec<u64>) {
        let mut s = Session::default();
        let outer = run(&mut s, "component.create", json!({"name": "Outer"}));
        let made = run(&mut s, "component.create", json!({"name": "K", "parent": outer["component"]}));
        run(&mut s, "solid.box", json!({"body_name": "KB", "length": 10, "width": 10, "height": 10}));
        let first = made["occurrence"].as_u64().unwrap();
        let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [30, 0, 0]}))["occurrence"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "solid.box", json!({"body_name": "Root", "length": 5, "width": 5, "height": 5, "corner": [0, 40, 0]}));
        let outer = outer["occurrence"].as_u64().unwrap();
        assert!(
            s.world_state().unwrap().body(COPY).is_some(),
            "{:?}",
            s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>()
        );
        (s, vec![outer, first], vec![outer, second])
    }

    #[test]
    fn browser_name_order_live_changes_win_even_after_returning_to_the_same_direction() {
        use solidcraft_doc::placement_order::{Order, Orders};
        for initial in [Order::Ascending, Order::Manual] {
            for also_edit_another in [false, true] {
                let mut start = Orders::default();
                start.set(vec![1], initial);
                let mut worker = start.clone();
                worker.set(vec![1], Order::Descending);
                worker.set(vec![2], Order::Ascending);
                let mut live = start.clone();
                live.set(vec![1], Order::Descending);
                live.set(vec![1], initial);
                assert_eq!(live, start);
                assert_eq!(serde_json::to_value(&live).unwrap(), serde_json::to_value(&start).unwrap());
                if also_edit_another {
                    live.set(vec![3], Order::Descending);
                }
                live.merge(&start, worker);
                assert_eq!(live.get(&[1]), initial);
                assert_eq!(live.get(&[2]), Order::Ascending);
            }
        }
    }

    #[test]
    fn browser_name_order_undo_restores_only_the_returning_assembly() {
        use solidcraft_doc::placement_order::Order;
        let (mut s, mut parent, _) = placed_twice();
        parent.pop();
        let component = s.occurrence_placement(&parent).unwrap().component;
        run(&mut s, "browser.name_order", json!({"path":parent,"direction":"ascending"}));
        run(&mut s, "browser.name_order", json!({"path":[],"direction":"descending"}));
        run(&mut s, "component.delete", json!({"component":component}));
        assert_eq!(s.visibility.placement_orders.get(&parent), Order::Manual);
        run(&mut s, "browser.name_order", json!({"path":[],"direction":"manual"}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility.placement_orders.get(&parent), Order::Ascending);
        assert_eq!(s.visibility.placement_orders.get(&[]), Order::Manual);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.visibility.placement_orders.get(&parent), Order::Manual);
        assert_eq!(s.visibility.placement_orders.get(&[]), Order::Manual);
    }

    #[test]
    fn browser_name_order_follows_a_reparented_branch() {
        use solidcraft_doc::placement_order::Order;
        let (mut s, path, _) = placed_twice();
        let (outer, child) = (path[0], path[1]);
        let target = run(&mut s, "component.create", json!({"name":"Holder"}));
        let into = target["occurrence"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component":0}));
        run(&mut s, "browser.name_order", json!({"path":[outer],"direction":"ascending"}));
        run(&mut s, "browser.name_order", json!({"path":path,"direction":"descending"}));
        run(&mut s, "occurrence.reparent", json!({"occurrence":outer,"parent":target["component"]}));
        assert_eq!(s.visibility.placement_orders.get(&[into, outer]), Order::Ascending);
        assert_eq!(s.visibility.placement_orders.get(&[into, outer, child]), Order::Descending);
        assert_eq!(s.visibility.placement_orders.get(&[outer]), Order::Manual);
        assert_eq!(s.visibility.placement_orders.get(&path), Order::Manual);
    }

    #[test]
    fn browser_name_order_survives_save_without_changing_the_model_or_undo() {
        use solidcraft_doc::placement_order::Order;
        let (mut s, mut parent, other) = placed_twice();
        let a = parent.pop().unwrap().to_string();
        let b = other.last().unwrap().to_string();
        let component = s.occurrence_placement(&parent).unwrap().component;
        let group = run(&mut s, "browser.group", json!({"component": component, "folder":"components", "name":"Hardware"}));
        run(&mut s, "browser.group", json!({"parent":group["group"], "name":"Fasteners", "items":[b,a]}));
        s.mark_saved();
        let doc = s.doc.clone();
        let steps = (s.undo.len(), s.redo.len());
        let selection = s.selection.clone();
        run(&mut s, "browser.name_order", json!({"path":parent,"direction":"ascending"}));
        assert!(s.is_dirty());
        assert!(std::sync::Arc::ptr_eq(&s.doc, &doc));
        assert_eq!(steps, (s.undo.len(), s.redo.len()));
        assert_eq!(s.selection, selection);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility.placement_orders.get(&parent), Order::Ascending);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.visibility.placement_orders.get(&parent), Order::Ascending);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("assembly.sc");
        run(&mut s, "file.save_as", json!({"path":path}));
        assert!(!s.is_dirty());
        drop(s);
        let open = || {
            let mut t = Session::default();
            run(&mut t, "doc.open", json!({"path":path}));
            assert!(!t.is_dirty());
            t
        };
        let mut opened = open();
        assert_eq!(opened.visibility.placement_orders.get(&parent), Order::Ascending);
        assert_eq!(opened.visibility.placement_orders.get(&[]), Order::Manual);
        assert_eq!(opened.doc.browser_order, doc.browser_order);
        assert_eq!(opened.doc.browser_groups, doc.browser_groups);
        assert_eq!(opened.doc.assembly.joints, doc.assembly.joints);
        assert_eq!(opened.doc.occurrences, doc.occurrences);
        run(&mut opened, "browser.name_order", json!({"path":parent,"direction":"descending"}));
        assert!(opened.is_dirty());
        run(&mut opened, "file.save", json!({}));
        drop(opened);
        let mut opened = open();
        assert_eq!(opened.visibility.placement_orders.get(&parent), Order::Descending);
        run(&mut opened, "browser.name_order", json!({"path":parent,"direction":"manual"}));
        run(&mut opened, "file.save", json!({}));
        drop(opened);
        let manual = open();
        assert!(manual.visibility.placement_orders.is_empty());
        assert_eq!(manual.doc.browser_groups, doc.browser_groups);
    }

    #[test]
    fn browser_name_order_rejects_bad_choices_without_disturbing_the_saved_view() {
        use solidcraft_doc::placement_order::Order;
        let mut s = Session::default();
        run(&mut s, "browser.name_order", json!({"path":[],"direction":"descending"}));
        s.mark_saved();
        for p in [
            json!({"direction":"manual"}),
            json!({"path":[],"direction":"unknown"}),
            json!({"path":[-1],"direction":"ascending"}),
            json!({"path":vec![1; 65],"direction":"ascending"}),
            json!({"path":[42],"direction":"ascending"}),
        ] {
            assert!(s.execute("browser.name_order", &p).is_err(), "{p}");
            assert!(!s.is_dirty());
            assert_eq!(s.visibility.placement_orders.get(&[]), Order::Descending);
        }
    }

    fn opacities(s: &Session) -> Vec<(String, f64)> {
        s.world_state().unwrap().bodies.iter().map(|b| (b.name.clone(), (s.display_opacity(&b.name) * 1e6).round() / 1e6)).collect()
    }

    fn opacity_of(s: &Session, name: &str) -> f64 {
        opacities(s).into_iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("no body {name}")).1
    }

    fn reopen(s: &Session) -> Session {
        let saved = crate::as_saved(&s.doc, &s.visibility, &s.dimension_values).into_owned();
        let doc = solidcraft_doc::Document::from_json(&saved.to_json()).unwrap();
        Session::opened(doc, None)
    }

    /// A body's percentage, its placement's and the one above multiply; a copy has its own; 100
    /// takes each away again and leaves the design as it was saved before.
    #[test]
    fn display_opacity_multiplies_down_the_placements_and_100_leaves_no_trace() {
        let (mut s, first, second) = placed_twice();
        let saved = crate::as_saved(&s.doc, &s.visibility, &s.dimension_values).to_json();
        assert!(opacities(&s).iter().all(|(_, o)| *o == 1.0));
        run(&mut s, "browser.opacity", json!({"percent": 50, "paths": [[first[0]]]}));
        run(&mut s, "browser.opacity", json!({"percent": 50, "paths": [first]}));
        run(&mut s, "browser.opacity", json!({"percent": 50, "bodies": ["KB"]}));
        assert_eq!([opacity_of(&s, "KB"), opacity_of(&s, COPY), opacity_of(&s, "Root")], [0.125, 0.5, 1.0]);
        let reply = run(&mut s, "browser.opacity", json!({"percent": 20, "bodies": [COPY, "Root"], "paths": [second]}));
        assert_eq!((reply["percent"].clone(), reply["changed"].clone()), (json!(20), json!(3)), "{reply}");
        assert_eq!([opacity_of(&s, "KB"), opacity_of(&s, COPY), opacity_of(&s, "Root")], [0.125, 0.02, 0.2]);
        // Nothing is hidden, and no appearance is made.
        assert!(s.body_visible("KB") && s.doc.appearances.is_empty());
        run(&mut s, "browser.opacity", json!({"percent": 100, "bodies": ["KB", COPY, "Root"], "paths": [[first[0]], first, second]}));
        assert!(opacities(&s).iter().all(|(_, o)| *o == 1.0) && s.visibility.is_empty());
        assert_eq!(crate::as_saved(&s.doc, &s.visibility, &s.dimension_values).to_json(), saved);
    }

    /// Saved with the design, one undo step each, an unsaved change, and no step when nothing changes.
    #[test]
    fn display_opacity_is_saved_and_undone_like_show_hide() {
        let (mut s, first, _) = placed_twice();
        let (steps, features, revision) = (s.undo.len(), s.doc.features.len(), s.doc.clone());
        run(&mut s, "browser.opacity", json!({"percent": 30, "paths": [first]}));
        run(&mut s, "browser.opacity", json!({"percent": 0, "bodies": ["Root"]}));
        assert!(s.is_dirty() && std::sync::Arc::ptr_eq(&s.doc, &revision), "the design itself is untouched");
        assert_eq!((s.undo.len(), s.doc.features.len()), (steps + 2, features));
        run(&mut s, "browser.opacity", json!({"percent": 0, "bodies": ["Root"]}));
        assert_eq!(s.undo.len(), steps + 2, "the state it has is no step");
        let opened = reopen(&s);
        assert_eq!(opened.visibility, s.visibility);
        assert_eq!([opacity_of(&opened, "KB"), opacity_of(&opened, COPY), opacity_of(&opened, "Root")], [0.3, 1.0, 0.0]);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!([opacity_of(&s, "KB"), opacity_of(&s, "Root")], [0.3, 1.0]);
        run(&mut s, "edit.undo", json!({}));
        assert!(s.visibility.opacity.is_empty());
        run(&mut s, "edit.redo", json!({}));
        run(&mut s, "edit.redo", json!({}));
        assert_eq!([opacity_of(&s, "KB"), opacity_of(&s, "Root")], [0.3, 0.0]);
        // Show All is about what is hidden.
        run(&mut s, "browser.visibility", json!({"folder": "all", "visible": true}));
        assert_eq!(opacity_of(&s, "Root"), 0.0);
    }

    /// #42624: the key makes what is opaque of the selection see-through, and all of it opaque again
    /// once all of it is see-through.
    #[test]
    fn see_through_goes_on_and_off_for_the_selection() {
        let (mut s, first, second) = placed_twice();
        let body = |name: &str| crate::Sel::Face { body: name.into(), index: 0, point: Default::default() };
        s.clear_selection();
        assert!(s.execute("browser.see_through", &json!({})).is_err(), "nothing selected");
        let steps = s.undo.len();
        s.selection = vec![crate::Sel::Occurrence { path: second.clone() }, body("Root"), body(COPY)];
        let reply = run(&mut s, "browser.see_through", json!({}));
        assert_eq!((reply["percent"].clone(), reply["changed"].clone()), (json!(40), json!(2)), "{reply}");
        assert_eq!([opacity_of(&s, "KB"), opacity_of(&s, COPY), opacity_of(&s, "Root")], [1.0, 0.4, 0.4]);
        assert_eq!(s.undo.len(), steps + 1);
        // One that is opaque joins the others, which stay as they are.
        run(&mut s, "browser.opacity", json!({"percent": 70, "bodies": ["Root"]}));
        s.selection = vec![crate::Sel::Occurrence { path: first }, body("Root")];
        run(&mut s, "browser.see_through", json!({}));
        assert_eq!([opacity_of(&s, "KB"), opacity_of(&s, COPY), opacity_of(&s, "Root")], [0.4, 0.4, 0.7]);
        let reply = run(&mut s, "browser.see_through", json!({}));
        assert_eq!((reply["percent"].clone(), reply["changed"].clone()), (json!(100), json!(2)), "{reply}");
        assert_eq!([opacity_of(&s, "KB"), opacity_of(&s, COPY), opacity_of(&s, "Root")], [1.0, 0.4, 1.0]);
        // A body that is see-through through its component comes back with it, not fainter still.
        s.selection = vec![body(COPY)];
        run(&mut s, "browser.see_through", json!({}));
        assert!(s.visibility.opacity.is_empty());
        // The targets can be named, whatever is selected; so can a component around them.
        run(&mut s, "browser.see_through", json!({"paths": [[second[0]]]}));
        assert_eq!([opacity_of(&s, "KB"), opacity_of(&s, COPY), opacity_of(&s, "Root")], [0.4, 0.4, 1.0]);
        run(&mut s, "browser.see_through", json!({"paths": [second]}));
        assert!(s.visibility.opacity.is_empty());
        assert!(s.execute("browser.see_through", &json!({"bodies": ["Nope"]})).is_err());
    }

    #[test]
    fn display_opacity_refuses_what_is_not_a_percentage_of_something() {
        let (mut s, first, _) = placed_twice();
        let many: Vec<String> = (0..10_001).map(|i| i.to_string()).collect();
        let deep: Vec<u64> = (0..65).collect();
        for p in [
            json!({}),
            json!({"percent": 50}),
            json!({"bodies": ["Root"]}),
            json!({"percent": 101, "bodies": ["Root"]}),
            json!({"percent": -1, "bodies": ["Root"]}),
            json!({"percent": 1.5, "bodies": ["Root"]}),
            json!({"percent": "50", "bodies": ["Root"]}),
            json!({"percent": null, "bodies": ["Root"]}),
            json!({"percent": 50, "bodies": "Root"}),
            json!({"percent": 50, "bodies": []}),
            json!({"percent": 50, "bodies": ["Root", "Nope"]}),
            json!({"percent": 50, "bodies": ["Root", 3]}),
            json!({"percent": 50, "bodies": many}),
            json!({"percent": 50, "bodies": ["Root"], "paths": [[]]}),
            json!({"percent": 50, "bodies": ["Root"], "paths": [[999_999]]}),
            json!({"percent": 50, "paths": [deep]}),
            json!({"percent": 50, "paths": [first, ["x"]]}),
        ] {
            let steps = s.undo.len();
            assert!(s.execute("browser.opacity", &p).is_err(), "{}", p.to_string().chars().take(80).collect::<String>());
            assert!(s.visibility.opacity.is_empty() && s.undo.len() == steps);
        }
    }

    /// The percentage stays on the body or placement through renames, a move to another parent
    /// and undo, and goes with a deleted placement.
    #[test]
    fn display_opacity_follows_renames_moves_and_deletes() {
        let (mut s, first, second) = placed_twice();
        run(&mut s, "browser.opacity", json!({"percent": 30, "bodies": [COPY]}));
        run(&mut s, "browser.opacity", json!({"percent": 60, "bodies": ["Root"], "paths": [first]}));
        run(&mut s, "body.rename", json!({"body": "Root", "name": "Base"}));
        run(&mut s, "body.rename", json!({"body": "KB", "name": "Lid"}));
        assert_eq!(
            [opacity_of(&s, "Lid"), opacity_of(&s, "Lid (Outer:1/K:2)"), opacity_of(&s, "Base")],
            [0.6, 0.3, 0.6],
            "{:?}",
            s.visibility.opacity
        );
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!([opacity_of(&s, "KB"), opacity_of(&s, COPY), opacity_of(&s, "Root")], [0.6, 0.3, 0.6]);
        // Out of Outer: the placement's path is new, its percentage is not.
        run(&mut s, "occurrence.reparent", json!({"occurrence": first[1], "parent": 0}));
        assert_eq!(s.visibility.opacity.placement(&first[1..]), 60, "{:?}", s.visibility.opacity);
        assert_eq!(s.visibility.opacity.placement(&first), 100);
        run(&mut s, "browser.opacity", json!({"percent": 10, "paths": [second]}));
        run(&mut s, "selection.delete", json!({"occurrences": [second[1]]}));
        assert_eq!(s.visibility.opacity.placement(&second), 100, "a deleted placement leaves nothing: {:?}", s.visibility.opacity);
    }

    /// Set while a feature is computed on a copy, the percentage is the one the view has, and the
    /// computed step's undo keeps it.
    #[test]
    fn display_opacity_set_during_a_computation_is_kept() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10}));
        let mut scratch = s.scratch();
        run(&mut scratch, "solid.box", json!({"body_name": "Other", "length": 5, "width": 5, "height": 5, "corner": [20, 0, 0]}));
        run(&mut s, "browser.opacity", json!({"percent": 40, "bodies": ["Block"]}));
        s.accept_computed(scratch).unwrap();
        assert_eq!([opacity_of(&s, "Block"), opacity_of(&s, "Other")], [0.4, 1.0]);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(opacity_of(&s, "Block"), 0.4);
    }

    /// Each computed step's undo keeps the percentages set meanwhile, beside what the
    /// computation's earlier steps set, as it keeps what was hidden meanwhile (#22153).
    #[test]
    fn display_opacity_set_meanwhile_survives_undoing_a_computations_later_step() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10}));
        run(&mut s, "solid.box", json!({"body_name": "Side", "length": 5, "width": 5, "height": 5, "corner": [0, 20, 0]}));
        let mut scratch = s.scratch();
        run(&mut scratch, "browser.opacity", json!({"percent": 30, "bodies": ["Block"]}));
        run(&mut scratch, "solid.box", json!({"body_name": "Other", "length": 5, "width": 5, "height": 5, "corner": [20, 0, 0]}));
        run(&mut s, "browser.opacity", json!({"percent": 60, "bodies": ["Side"]}));
        s.accept_computed(scratch).unwrap();
        assert_eq!([opacity_of(&s, "Block"), opacity_of(&s, "Side"), opacity_of(&s, "Other")], [0.3, 0.6, 1.0]);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!([opacity_of(&s, "Block"), opacity_of(&s, "Side")], [0.3, 0.6], "{:?}", s.visibility.opacity);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!([opacity_of(&s, "Block"), opacity_of(&s, "Side")], [1.0, 0.6], "{:?}", s.visibility.opacity);
    }

    /// A copy's own changes of it are adopted with the copy (a plugin's run): what the copy set, in
    /// the names its own renames gave, and the placements it moved. What it left alone keeps the
    /// percentage set meanwhile.
    #[test]
    fn display_opacity_a_computation_sets_is_adopted_with_it() {
        let (mut s, first, second) = placed_twice();
        run(&mut s, "browser.opacity", json!({"percent": 80, "bodies": ["Root"], "paths": [first, second]}));
        let mut scratch = s.scratch();
        run(&mut scratch, "body.rename", json!({"body": "Root", "name": "Base"}));
        run(&mut scratch, "browser.opacity", json!({"percent": 30, "bodies": ["KB"]}));
        run(&mut scratch, "browser.opacity", json!({"percent": 100, "paths": [second]}));
        run(&mut s, "browser.opacity", json!({"percent": 60, "bodies": ["Root"]}));
        s.accept_computed(scratch).unwrap();
        let set = s.visibility.opacity.clone();
        assert_eq!((set.body("Base"), set.body("Root"), set.body("KB")), (60, 100, 30), "{set:?}");
        assert_eq!((set.placement(&first), set.placement(&second)), (80, 100), "{set:?}");
        // A placement the copy moved.
        let mut scratch = s.scratch();
        run(&mut scratch, "occurrence.reparent", json!({"occurrence": first[1], "parent": 0}));
        s.accept_computed(scratch).unwrap();
        assert_eq!(s.visibility.opacity.placement(&first[1..]), 80, "{:?}", s.visibility.opacity);
        // A copy that touches none of it changes none of it.
        let before = s.visibility.opacity.clone();
        let mut scratch = s.scratch();
        run(&mut scratch, "solid.box", json!({"body_name": "More", "length": 1, "width": 1, "height": 1, "corner": [90, 0, 0]}));
        s.accept_computed(scratch).unwrap();
        assert_eq!(s.visibility.opacity.bodies(), before.bodies());
    }

    /// A body in a moved placement can be told apart from its copies by another name there: its
    /// percentage follows it, and the copy that stays keeps its own.
    #[test]
    fn display_opacity_of_a_body_follows_its_placements_move() {
        let (mut s, first, second) = placed_twice();
        run(&mut s, "browser.opacity", json!({"percent": 30, "bodies": [COPY]}));
        run(&mut s, "browser.opacity", json!({"percent": 70, "bodies": ["KB"]}));
        run(&mut s, "occurrence.reparent", json!({"occurrence": second[1], "parent": 0}));
        let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert!(!names.iter().any(|n| n == COPY), "the move changes its name: {names:?}");
        let of = |s: &Session, path: &[u64]| {
            let world = s.occurrence_bodies(path, true).unwrap();
            assert_eq!(world.len(), 1, "{world:?}");
            s.display_opacity(&world[0])
        };
        assert_eq!((of(&s, &first), of(&s, &second[1..])), (0.7, 0.3), "{:?} {names:?}", s.visibility.opacity);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!((of(&s, &first), of(&s, &second)), (0.7, 0.3), "{:?}", s.visibility.opacity);
    }

    /// Renders, exports and modelling do not see it: their scenes and files are the same, and a
    /// cut still cuts a body at 0%.
    #[test]
    fn display_opacity_stays_out_of_renders_exports_and_modelling() {
        let (mut s, first, _) = placed_twice();
        run(&mut s, "appearance.assign", json!({"bodies": ["Root"], "color": "#3366cc", "opacity": 0.4}));
        let dir = std::env::temp_dir().join(format!("sc-display-opacity-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let outputs = |s: &mut Session| {
            let scene = crate::product_scene::extract(s).unwrap();
            let render: Vec<_> = scene.meshes.iter().map(|m| (m.name.clone(), m.color, m.opacity.to_bits(), m.mesh.positions.len())).collect();
            let painted: Vec<_> = {
                let world = s.world_state().unwrap();
                s.doc.painted(&world).bodies.iter().map(|b| format!("{:?}", b.body.paint())).collect()
            };
            let files: Vec<Vec<u8>> = ["glb", "stl", "obj", "3mf", "step"]
                .iter()
                .map(|ext| {
                    let path = dir.join(format!("part.{ext}"));
                    run(s, "file.export", json!({"path": path.to_string_lossy()}));
                    std::fs::read(&path).unwrap()
                })
                .collect();
            (render, painted, files)
        };
        let before = outputs(&mut s);
        assert!(before.2 == outputs(&mut s).2, "an unchanged design exports the same bytes");
        for percent in [50, 0] {
            run(&mut s, "browser.opacity", json!({"percent": percent, "bodies": ["Root"], "paths": [first]}));
            let after = outputs(&mut s);
            assert!(before.0 == after.0 && before.1 == after.1, "{percent}%: {:?} {:?}", before.0, after.0);
            for (i, (a, b)) in before.2.iter().zip(&after.2).enumerate() {
                assert!(a == b, "{percent}%: export {i} differs");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        let volume = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["Root"]}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume(&mut s) - 125.0).abs() < 1e-6);
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 1, "corner": [0, 40, 0], "operation": "cut"}));
        assert!((volume(&mut s) - 100.0).abs() < 1e-6, "a body at 0% is cut as any shown body");
    }

    /// The picture of the view fades the body and its edges, times its appearance's opacity, and
    /// leaves out a body at 0%; a pick goes through that one.
    #[test]
    fn display_opacity_is_in_the_picture_of_the_view() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"body_name": "Block", "length": 10, "width": 10, "height": 10}));
        let cam = solidcraft_viewport::Camera::default();
        let drawn = |s: &Session| {
            let scene = crate::view::scene(s, &cam).unwrap();
            let body: Vec<_> = scene.meshes.iter().map(|m| (m.glass(), (m.alpha() * 1000.0).round() / 1000.0)).collect();
            let edge = scene.lines.iter().filter(|l| l.width == 1.2).map(|l| l.alpha).fold(0.0f32, f32::max);
            (body, (edge * 1000.0).round() / 1000.0)
        };
        assert_eq!(drawn(&s), (vec![(false, 1.0)], 1.0));
        run(&mut s, "browser.opacity", json!({"percent": 30, "bodies": ["Block"]}));
        assert_eq!(drawn(&s), (vec![(true, 0.3)], 0.3));
        run(&mut s, "browser.opacity", json!({"percent": 1, "bodies": ["Block"]}));
        assert_eq!(drawn(&s), (vec![(true, 0.01)], 0.01), "as faint as asked, below what is left of a clear appearance");
        run(&mut s, "appearance.assign", json!({"bodies": ["Block"], "color": "#3366cc", "opacity": 0.5}));
        run(&mut s, "browser.opacity", json!({"percent": 50, "bodies": ["Block"]}));
        assert_eq!(drawn(&s), (vec![(true, 0.25)], 0.5));
        let hit = |s: &mut Session| run(s, "view.pick", json!({"rays": [{"origin": [5, 5, 100], "dir": [0, 0, -1]}]}))["hits"][0]["body"].clone();
        assert_eq!(hit(&mut s), json!("Block"));
        run(&mut s, "browser.opacity", json!({"percent": 0, "bodies": ["Block"]}));
        assert_eq!(drawn(&s).0, vec![]);
        assert_eq!(hit(&mut s), Value::Null);
        run(&mut s, "inspect.isocurve", json!({"faces": [[5, 5, 10]], "count": 3}));
        assert!(s.isocurve_lines(solidcraft_doc::display_quality::current()).is_empty(), "nor are its isocurves");
        run(&mut s, "browser.opacity", json!({"percent": 100, "bodies": ["Block"]}));
        assert!(!s.isocurve_lines(solidcraft_doc::display_quality::current()).is_empty());
        assert_eq!(drawn(&s), (vec![(true, 0.5)], 1.0), "the appearance is as it was");
        // Selected, a body is drawn solid but for its display opacity.
        run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "Block"}]}));
        assert_eq!(drawn(&s), (vec![(false, 1.0)], 1.0));
        run(&mut s, "browser.opacity", json!({"percent": 30, "bodies": ["Block"]}));
        assert_eq!(drawn(&s), (vec![(true, 0.3)], 0.3));
    }

    /// #6455: the axes navigator's Set as Front / Top gives the design its own FRONT and TOP. The
    /// viewport turns to that face, the standard views follow, it is an undo step and it is saved.
    #[test]
    fn set_as_front_and_top_give_the_design_its_own_orientation() {
        use solidcraft_viewport::vec::Vec3Ops;
        use solidcraft_viewport::{Camera, StandardView};
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
        // Looking from the right (+X), a little from above: that face becomes FRONT.
        let mut cam = Camera::default();
        cam.set_view(StandardView::Right);
        cam.pitch = 0.2;
        let r = run(&mut s, "view.frame", json!({"set": "front", "camera": cam}));
        assert_eq!((r["front"].clone(), r["top"].clone()), (json!([1.0, 0.0, 0.0]), json!([0.0, 0.0, 1.0])));
        let f = s.doc.view_frame.expect("the design has its own frame");
        let viewed = s.camera.expect("the viewport turns to the new front");
        assert!(viewed.back().dist(f.front()) < 1e-9);
        // The standard views follow it.
        run(&mut s, "view.apply", json!({"view": "front"}));
        assert!(s.camera.unwrap().back().dist(cad_values::Vec3::X) < 1e-9);
        // Saved with the design.
        let text = s.doc.to_json();
        assert_eq!(solidcraft_doc::format::read(&text).unwrap().view_frame, Some(f));
        // Set as Top from the front view: the displaced FRONT goes to the face nearest the screen's up.
        // (Its own design, with no frame yet: a camera is read in the design's frame.)
        let mut fresh = Session::default();
        run(&mut fresh, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
        let mut front_view = Camera::default();
        front_view.set_view(StandardView::Front);
        let r = run(&mut fresh, "view.frame", json!({"set": "top", "camera": front_view}));
        assert_eq!((r["top"].clone(), r["front"].clone()), (json!([0.0, -1.0, 0.0]), json!([0.0, 0.0, 1.0])));
        // Set as Top from the top view of the new frame keeps FRONT.
        let mut top = Camera { frame: Some(f), ..Camera::default() };
        top.set_view(StandardView::Top);
        run(&mut s, "view.frame", json!({"set": "top", "camera": top}));
        assert_eq!(s.doc.view_frame, Some(f));
        // An undo step; Reset goes back to the preference's.
        run(&mut s, "view.frame", json!({"reset": true}));
        assert_eq!(s.doc.view_frame, None);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.view_frame, Some(f));
        for bad in [json!({}), json!({"set": "left", "camera": cam}), json!({"set": "front"}), json!({"set": "top", "camera": cam, "reset": true})] {
            assert!(s.execute("view.frame", &bad).is_err(), "{bad}");
        }
    }

    /// A saved frame that is not two exact principal axes at right angles reads as no frame.
    #[test]
    fn a_bad_saved_frame_reads_as_none() {
        use solidcraft_viewport::{Camera, StandardView};
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
        let mut cam = Camera::default();
        cam.set_view(StandardView::Right);
        run(&mut s, "view.frame", json!({"set": "front", "camera": cam}));
        let text = s.doc.to_json();
        assert!(solidcraft_doc::format::read(&text).unwrap().view_frame.is_some());
        let mut saved: Value = serde_json::from_str(&text).unwrap();
        for bad in [
            json!({"front": [1.0, 0.0, 0.0], "top": [1.0, 0.0, 0.0]}),
            json!({"front": [0.9, 0.1, 0.0], "top": [0.0, 0.0, 1.0]}),
            json!("front"),
            json!({"front": [1.0, 0.0, 0.0]}),
            json!({"top": [0.0, 0.0, 1.0], "front": 3}),
        ] {
            saved["view_frame"] = bad.clone();
            let read = solidcraft_doc::format::read(&saved.to_string()).unwrap();
            assert_eq!(read.view_frame, None, "{bad}");
        }
    }

    /// A view applied in a design with its own frame keeps that frame, so the navigator does not
    /// turn the design back to the up axis preference.
    #[test]
    fn applying_a_view_keeps_the_design_frame() {
        use solidcraft_viewport::{Camera, StandardView};
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
        let mut cam = Camera::default();
        cam.set_view(StandardView::Right);
        run(&mut s, "view.frame", json!({"set": "front", "camera": cam}));
        let frame = s.doc.view_frame.expect("the design has its own frame");
        run(&mut s, "view.apply", json!({"camera": {"target": [0, 0, 0], "yaw": 1, "pitch": 0.2, "distance": 80, "fov": 0.5}}));
        assert_eq!(s.camera.expect("the view is applied").frame, Some(frame));
        run(&mut s, "view.apply", json!({"view": "front"}));
        assert_eq!(s.camera.expect("the standard view is applied").frame, Some(frame));
    }

    /// Midway between two faces (the Home view is one) Set as is refused, saying why.
    #[test]
    fn set_as_refuses_a_view_midway_between_two_faces() {
        use solidcraft_viewport::Camera;
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
        let err = s.execute("view.frame", &json!({"set": "top", "camera": Camera::default()})).unwrap_err().to_string();
        assert!(err.contains("midway"), "{err}");
        assert_eq!(s.doc.view_frame, None);
    }

    /// A camera given without a frame is read in the design's own frame, so Set as Top from its top
    /// view keeps the design's FRONT.
    #[test]
    fn view_frame_reads_a_camera_in_the_design_frame() {
        use solidcraft_viewport::{Camera, StandardView};
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
        let mut cam = Camera::default();
        cam.set_view(StandardView::Right);
        cam.pitch = 0.2;
        run(&mut s, "view.frame", json!({"set": "front", "camera": cam}));
        let f = s.doc.view_frame.expect("the design has its own frame");
        let mut top = Camera::default();
        top.set_view(StandardView::Top);
        let r = run(&mut s, "view.frame", json!({"set": "top", "camera": top}));
        assert_eq!(
            (r["front"].clone(), r["top"].clone()),
            (json!([f.front().x, f.front().y, f.front().z]), json!([f.top().x, f.top().y, f.top().z]))
        );
        assert_eq!(s.doc.view_frame, Some(f));
    }

    /// A named view keeps the look it was saved with: applied after Set as Front from another view,
    /// and after a `view.frame` reset, it still looks where it did.
    #[test]
    fn a_named_view_keeps_its_look_under_a_frame() {
        use solidcraft_viewport::vec::Vec3Ops;
        use solidcraft_viewport::{Camera, StandardView};
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
        let mut look = Camera::default();
        look.set_view(StandardView::Right);
        run(&mut s, "view.save", json!({"name": "Looking east", "camera": look}));
        let mut from_right = Camera::default();
        from_right.set_view(StandardView::Right);
        from_right.pitch = 0.2;
        run(&mut s, "view.frame", json!({"set": "front", "camera": from_right}));
        run(&mut s, "view.apply", json!({"view": "Looking east"}));
        let east = cad_values::Vec3::X;
        assert!(s.camera.expect("the view is applied").back().dist(east) < 1e-9);
        run(&mut s, "view.frame", json!({"reset": true}));
        run(&mut s, "view.apply", json!({"view": "Looking east"}));
        assert!(s.camera.expect("the view is applied").back().dist(east) < 1e-9);
    }

    /// `"frame": null` says the angles are about the up axis (no design frame), as a camera
    /// captured before the design had one carries; a missing key means the design's current frame
    /// (view.apply).
    #[test]
    fn a_null_frame_is_the_up_axis_and_a_missing_one_the_design_frame() {
        use solidcraft_viewport::vec::Vec3Ops;
        use solidcraft_viewport::{Camera, StandardView};
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
        let mut cam = Camera::default();
        cam.set_view(StandardView::Right);
        cam.pitch = 0.2;
        run(&mut s, "view.frame", json!({"set": "front", "camera": cam}));
        let f = s.doc.view_frame.expect("the design has its own frame");
        let angles = json!({"target": [0, 0, 0], "yaw": 1, "pitch": 0.2, "distance": 80, "fov": 0.5});
        let mut with_null = angles.clone();
        with_null["frame"] = Value::Null;
        let r = run(&mut s, "view.apply", json!({"camera": with_null}));
        let null_view = s.camera.expect("the view is applied");
        assert_eq!(null_view.frame, Some(f), "turned into the design's frame");
        let up_axis = Camera { yaw: 1.0, pitch: 0.2, distance: 80.0, fov: 0.5, ..Camera::default() };
        assert!(null_view.back().dist(up_axis.back()) < 1e-9, "it looks where it did about the up axis");
        assert_eq!(r["camera"]["frame"], serde_json::to_value(f).unwrap(), "the reply says its frame: {r}");
        run(&mut s, "view.apply", json!({"camera": angles}));
        let missing_view = s.camera.expect("the view is applied");
        assert_eq!((missing_view.frame, missing_view.yaw), (Some(f), 1.0), "read in the design's frame");
        assert!(missing_view.back().dist(null_view.back()) > 0.1);
    }

    /// A camera the view commands gave back before the design had its own frame, saved as a named
    /// view or as Home after Set as Front, still goes to the view it was captured at; the same
    /// angles written by hand (no `frame`) are read in the design's frame.
    #[test]
    fn a_captured_camera_saved_after_a_frame_change_keeps_its_view() {
        use solidcraft_viewport::vec::Vec3Ops;
        use solidcraft_viewport::{Camera, StandardView};
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
        let captured = run(&mut s, "view.apply", json!({"view": "right"}))["camera"].clone();
        assert_eq!(captured["frame"], Value::Null, "a reply always says its frame: {captured}");
        let looked = s.camera.expect("the view is applied").back();
        let mut from_front = Camera::default();
        from_front.set_view(StandardView::Front);
        run(&mut s, "view.frame", json!({"set": "top", "camera": from_front}));
        assert!(s.doc.view_frame.is_some());
        run(&mut s, "view.save", json!({"name": "Captured", "camera": captured}));
        assert_eq!(s.doc.named_views.last().map(|v| v.frame), Some(None), "kept in the frame it was captured in");
        run(&mut s, "view.set_home", json!({"camera": captured}));
        let mut by_hand = captured.clone();
        if let Some(o) = by_hand.as_object_mut() {
            o.remove("frame");
        }
        run(&mut s, "view.save", json!({"name": "By hand", "camera": by_hand}));
        run(&mut s, "view.apply", json!({"view": "Captured"}));
        assert!(s.camera.expect("applied").back().dist(looked) < 1e-9);
        run(&mut s, "view.apply", json!({"view": "home"}));
        assert!(s.camera.expect("applied").back().dist(looked) < 1e-9);
        run(&mut s, "view.apply", json!({"view": "By hand"}));
        assert!(s.camera.expect("applied").back().dist(looked) > 0.1, "a camera with no frame is in the design's frame");
    }

    /// A `frame` that is there but is not null or two principal axes at right angles is refused by
    /// every view command that takes a camera, not read as no frame.
    #[test]
    fn a_bad_camera_frame_is_refused() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
        let mut cam = json!({"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 80});
        for bad in
            [json!({"front": [0.9, 0.1, 0.0], "top": [0.0, 0.0, 1.0]}), json!({"front": [1.0, 0.0, 0.0], "top": [1.0, 0.0, 0.0]}), json!("front")]
        {
            cam["frame"] = bad.clone();
            for (id, p) in [
                ("view.apply", json!({"camera": cam})),
                ("view.save", json!({"name": "Bad", "camera": cam})),
                ("view.set_home", json!({"camera": cam})),
                ("view.frame", json!({"set": "front", "camera": cam})),
            ] {
                let err = s.execute(id, &p).unwrap_err().to_string();
                assert!(err.contains("two principal world axes at right angles"), "{id} {bad}: {err}");
            }
        }
        assert!(s.doc.named_views.is_empty() && s.doc.home_view.is_none() && s.doc.view_frame.is_none());
    }

    /// "Certify geometry" is saved with the design when on, and is off for a new design and for
    /// one saved before the setting (no field); the command is one undo step.
    #[test]
    fn certify_geometry_is_saved_with_the_design_and_older_designs_read_off() {
        let mut s = Session::default();
        assert!(!s.doc.certify_geometry, "a new design: off");
        let off = crate::as_saved(&s.doc, &s.visibility, &s.dimension_values).to_json();
        assert!(!off.contains("certify_geometry"), "off is not written, as a design before the setting");
        assert!(!reopen(&s).doc.certify_geometry, "a design without the field reads off");
        assert_eq!(run(&mut s, "document.certify_geometry", json!({"on": true}))["on"], json!(true));
        assert!(reopen(&s).doc.certify_geometry, "on is saved and read back");
        run(&mut s, "edit.undo", json!({}));
        assert!(!s.doc.certify_geometry, "one undo step");
        assert!(s.execute("document.certify_geometry", &json!({"on": "yes"})).is_err());
    }

    /// The round of a spline-sided extrusion (no exact class: a blend by its definition). Built
    /// where the design's setting is followed (as the app does) with the setting off, its faces
    /// are marked uncertified, the STEP export writes them as built, a check on request proves
    /// them, and with the setting on nothing is marked. Built where nobody asked to follow designs
    /// (tests, the kernel rig), the design certifies whatever its setting says.
    #[test]
    fn certify_geometry_off_marks_the_rounds_and_a_check_proves_them() {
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
        let build = |s: &mut Session| {
            for (c, p) in &script {
                run(s, c, p.clone());
            }
        };
        let marked = |s: &Session| s.model.state().bodies.iter().map(|b| b.body.unchecked_faces().len()).sum::<usize>();
        let mut certified = Session::default();
        build(&mut certified);
        assert_eq!(marked(&certified), 0, "nobody asked to follow designs: every proof");
        solidcraft_kernel::rigor::following_designs(|| {
            let mut off = Session::default();
            build(&mut off);
            assert!(marked(&off) > 0, "built off, the round is marked");
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("rounded.step");
            let r = run(&mut off, "file.export", json!({"path": path.to_string_lossy()}));
            assert!(path.is_file(), "{r}");
            // Checking the bodies on request proves them first, and says what that gave.
            let checked = run(&mut off, "diagnostics.validation", json!({"prove": true}));
            let p = &checked["proved"];
            assert_eq!(p["bodies"], json!(1), "{checked}");
            let looked = ["proved", "checked", "unchecked"].iter().map(|k| p[k].as_u64().unwrap()).sum::<u64>();
            assert_eq!(looked as usize, marked(&off), "each unchecked face is proved or reported: {checked}");
            assert_eq!(checked["crossings"], json!([]), "no two faces of the round body cross: {checked}");
            let mut on = Session::default();
            run(&mut on, "document.certify_geometry", json!({"on": true}));
            build(&mut on);
            assert_eq!(marked(&on), 0, "built on, nothing is marked");
            let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
            let (a, b) = (volume(&mut off), volume(&mut on));
            assert!((a - b).abs() < 1e-6 * a, "the same round either way: {a} vs {b}");
        });
    }

    /// #28059: `browser.group`, `browser.move`, `browser.order`, `browser.visibility`,
    /// `browser.expand_all`/`collapse_all`, and `browser.ungroup` support `folder: "components"`
    /// without altering occurrence paths, joints, or `assembly.bom`.
    #[test]
    fn component_groups_nest_order_visibility_isolate_and_bom() {
        let mut s = Session::default();
        let make_part = |s: &mut Session, name: &str, x: f64| -> (u64, u64) {
            let made = run(s, "component.create", json!({"name": name}));
            let comp = made["component"].as_u64().unwrap();
            let occ = made["occurrence"].as_u64().unwrap();
            run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": format!("{name}_Body")}));
            run(s, "component.activate", json!({"component": 0}));
            (comp, occ)
        };
        let (_pc, p) = make_part(&mut s, "ScrewA", 0.0);
        let (_qc, q) = make_part(&mut s, "ScrewB", 20.0);
        let (_rc, r) = make_part(&mut s, "Bracket", 40.0);
        let bom_before = run(&mut s, "assembly.bom", json!({}))["rows"].clone();

        // Refuses unknown, non-child, or non-canonical occurrence ids without mutating the document.
        refused(&mut s, "browser.group", json!({"folder": "components", "items": ["999999"]}));
        refused(&mut s, "browser.group", json!({"folder": "components", "items": [format!("0{p}")]}));
        refused(&mut s, "browser.group", json!({"folder": "components", "items": [format!("+{p}")]}));
        refused(&mut s, "browser.move", json!({"folder": "components", "items": [format!("0{p}")]}));
        refused(&mut s, "browser.order", json!({"folder": "components", "order": [format!("0{p}")]}));

        let hw = ObjectId::from_json(&run(&mut s, "browser.group", json!({"folder": "components", "name": "Hardware"}))["group"]).unwrap();
        let fast = ObjectId::from_json(
            &run(&mut s, "browser.group", json!({"parent": hw, "name": "Fasteners", "items": [p.to_string(), q.to_string()]}))["group"],
        )
        .unwrap();
        assert_eq!(s.doc.browser_group(fast).unwrap().folder, "components");
        assert_eq!(s.doc.browser_group(fast).unwrap().parent, Some(hw));
        assert_eq!(run(&mut s, "assembly.bom", json!({}))["rows"], bom_before, "grouping components does not change BOM");

        // Ordering top-level `components` accepts top-level component groups alongside placements.
        run(&mut s, "browser.order", json!({"folder": "components", "order": [r.to_string(), hw]}));
        assert_eq!(s.doc.ordered_entries(0, "components", None), [BrowserEntry::item(&r.to_string()), BrowserEntry::Group(hw)]);

        // Move `r` into `Hardware`, then back out.
        run(&mut s, "browser.move", json!({"folder": "components", "items": [r.to_string()], "group": hw}));
        assert!(s.doc.browser_group(hw).unwrap().has_item(&r.to_string()));
        run(&mut s, "browser.move", json!({"folder": "components", "items": [r.to_string()]}));
        assert!(!s.doc.browser_group(hw).unwrap().has_item(&r.to_string()));

        // Hiding the Hardware group hides `p` and `q` (and their bodies) without touching `hidden_occurrences`.
        let hw_key = format!("c0/g{hw}");
        let fast_key = format!("c0/g{fast}");
        run(&mut s, "browser.visibility", json!({"tree_folders": [hw_key.clone()], "visible": false}));
        assert!(s.visibility.hidden_occurrences.is_empty());
        assert!(!s.occurrence_visible(&[p]) && !s.occurrence_visible(&[q]) && s.occurrence_visible(&[r]));
        assert!(!s.body_visible("ScrewA_Body") && !s.body_visible("ScrewB_Body") && s.body_visible("Bracket_Body"));

        // Isolating a body inside the hidden component group reveals the group chain, and Unisolate restores it.
        run(&mut s, "browser.visibility", json!({"items": ["ScrewA_Body"], "visible": true, "isolate": true}));
        assert!(s.body_visible("ScrewA_Body") && !s.body_visible("ScrewB_Body") && !s.body_visible("Bracket_Body"));
        run(&mut s, "browser.visibility", json!({"visible": true, "unisolate": true}));
        assert!(!s.body_visible("ScrewA_Body") && s.body_visible("Bracket_Body"));

        // Isolating a placement inside the hidden component group also reveals it.
        run(&mut s, "browser.visibility", json!({"paths": [[p]], "visible": true, "isolate": true}));
        assert!(s.occurrence_visible(&[p]) && s.body_visible("ScrewA_Body") && !s.occurrence_visible(&[q]) && !s.occurrence_visible(&[r]));
        run(&mut s, "browser.visibility", json!({"visible": true, "unisolate": true}));
        assert!(!s.occurrence_visible(&[p]) && s.occurrence_visible(&[r]));

        // Show All Bodies (`folder: "bodies"`) clears hidden component groups too.
        run(&mut s, "browser.visibility", json!({"folder": "bodies", "visible": true}));
        assert!(s.occurrence_visible(&[p]) && s.body_visible("ScrewA_Body"));

        // `contents: true` hides the group, nested subgroup, and all occurrences inside in one step.
        run(&mut s, "browser.visibility", json!({"tree_folders": [hw_key.clone()], "contents": true, "visible": false}));
        assert!(s.folder_hidden(&hw_key) && s.folder_hidden(&fast_key));
        assert!(s.occurrence_hidden(&[p]) && s.occurrence_hidden(&[q]) && !s.occurrence_hidden(&[r]));
        run(&mut s, "browser.visibility", json!({"tree_folders": [hw_key.clone()], "contents": true, "visible": true}));
        assert!(!s.folder_hidden(&hw_key) && !s.folder_hidden(&fast_key) && !s.occurrence_hidden(&[p]) && !s.occurrence_hidden(&[q]));

        // Expand/collapse on a component group includes nested subgroups and child placements.
        let exp = run(&mut s, "browser.expand_all", json!({"group": hw}));
        let open_keys = strs(&exp, "open_by_default");
        assert!(open_keys.contains(&hw_key) && open_keys.contains(&fast_key), "{open_keys:?}");
        assert!(open_keys.contains(&format!("o:{p}")) && open_keys.contains(&format!("o:{q}")), "{open_keys:?}");

        // Save/reload round-trip preserves component groups and order.
        let saved = s.doc.to_json();
        let reloaded = solidcraft_doc::Document::from_json(&saved).unwrap();
        assert_eq!(reloaded.browser_groups, s.doc.browser_groups);
        assert_eq!(reloaded.browser_order, s.doc.browser_order);

        // Ungroup lifts placements into the parent group without re-evaluating the model.
        let evals = s.evaluations;
        run(&mut s, "browser.ungroup", json!({"group": fast}));
        assert_eq!(s.evaluations, evals, "ungrouping components does not evaluate the model");
        assert!(s.doc.browser_group(hw).unwrap().has_item(&p.to_string()));
        assert!(s.doc.browser_group(hw).unwrap().has_item(&q.to_string()));
    }

    /// #28059: a component group inside a sub-assembly placed twice hides only under the placement
    /// whose row was hidden. C holds placements x and y and is placed as c1 and c2; x is grouped in C.
    #[test]
    fn a_component_group_in_a_sub_assembly_placed_twice_hides_per_placement() {
        let mut s = Session::default();
        let made = run(&mut s, "component.create", json!({"name": "C"}));
        let (c, c1) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
        let x = run(&mut s, "component.create", json!({"name": "X", "parent": c}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "XB"}));
        let y = run(&mut s, "component.create", json!({"name": "Y", "parent": c}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "YB"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let c2 = run(&mut s, "occurrence.copy", json!({"occurrence": c1, "translate": [0, 50, 0]}))["occurrence"].as_u64().unwrap();
        let g =
            ObjectId::from_json(&run(&mut s, "browser.group", json!({"folder": "components", "component": c, "items": [x.to_string()]}))["group"])
                .unwrap();
        let key = format!("o:{c1}/g{g}");
        let shown = |s: &Session| [[c1, x], [c2, x], [c1, y], [c2, y]].map(|p| s.occurrence_visible(&p));

        // The group's eye under c1 hides x there only; no placement's own eye changes.
        run(&mut s, "browser.visibility", json!({"tree_folders": [key.clone()], "visible": false}));
        assert_eq!(shown(&s), [false, true, true, true]);
        assert!(s.visibility.hidden_occurrences.is_empty(), "{:?}", s.visibility.hidden_occurrences);
        run(&mut s, "browser.visibility", json!({"tree_folders": [key.clone()], "visible": true}));
        assert_eq!(shown(&s), [true; 4]);

        // Alt-click contents (`contents: true`) hides [c1, x] itself, and nothing else.
        run(&mut s, "browser.visibility", json!({"tree_folders": [key.clone()], "contents": true, "visible": false}));
        assert_eq!(shown(&s), [false, true, true, true]);
        assert_eq!(s.visibility.hidden_occurrences, [vec![c1, x]]);
        run(&mut s, "browser.visibility", json!({"tree_folders": [key], "contents": true, "visible": true}));
        assert_eq!(shown(&s), [true; 4]);
        assert!(s.visibility.hidden_occurrences.is_empty(), "{:?}", s.visibility.hidden_occurrences);
    }

    /// A check on request finds a body two of whose faces cross, which the check after each
    /// feature does not look for: the loft of a 20-edge comb outline to a circle (kernel case
    /// sweeps/2570, #34009) folds its side faces through each other on the +x side, from about
    /// z 22.6 to 28.2, where a mesh of the body shows its triangles crossing and the mirror
    /// side shows none. The loft builds, and the checks on request (`diagnostics.validation` with
    /// `prove`, `inspect.check_body`) name the body and a point of the fold.
    #[test]
    fn a_check_on_request_finds_the_comb_loft_whose_faces_cross() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0.0, 0.0, 0.0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Comb"}));
        run(
            &mut s,
            "sketch.line",
            json!({"points": [[-18, 0], [18, 0], [18, 16], [14, 16], [14, 6], [10, 6], [10, 16], [6, 16], [6, 6], [2, 6], [2, 16], [-2, 16], [-2, 6], [-6, 6], [-6, 16], [-10, 16], [-10, 6], [-14, 6], [-14, 16], [-18, 16]], "infer": false, "closed": true}),
        );
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0.0, 0.0, 40.0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Round"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 8], "radius": 10}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Comb"}, {"sketch": "Round"}], "operation": "new"}));
        let checked = run(&mut s, "diagnostics.validation", json!({"prove": true}));
        let crossings = checked["crossings"].as_array().unwrap();
        assert_eq!(crossings.len(), 1, "{checked}");
        let at: Vec<f64> = crossings[0]["at"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        // in the fold: x 10 to 12, y 4.5 to 6, z 22 to 29 (a mesh of the body has its triangles
        // crossing from about (11.25, 5.06, 22.87) up to (10.61, 5.20, 27.91), and none at the
        // mirror points; which edge is met first depends on the body's edge order)
        assert!((10.0..12.0).contains(&at[0]) && (4.5..6.0).contains(&at[1]) && (22.0..29.0).contains(&at[2]), "{checked}");

        // Check Body gives the same edge, face and point, as an error (#39289).
        let r = run(&mut s, "inspect.check_body", json!({}));
        assert_eq!((&r["verdict"], &r["complete"]), (&json!("errors"), &json!(true)), "{r}");
        let body = &r["bodies"][0];
        assert_eq!((&body["body"], &body["errors"]), (&crossings[0]["body"], &json!(1)), "{r}");
        let f = &body["findings"][0];
        assert_eq!((&f["kind"], &f["severity"]), (&json!("crossing"), &json!("error")), "{r}");
        for key in ["edge", "face", "at"] {
            assert_eq!(f[key], crossings[0][key], "{key}: {r}");
        }
    }

    /// The round of a straight spline-sided extrusion's open top edge is built in closed form on
    /// the profile, with its proof (the offset fit's certificate), in every rigor: built with
    /// Certify geometry off, nothing is marked unchecked, and a check on request has nothing left
    /// to prove. The round is the same as the one built with the setting on.
    #[test]
    fn a_closed_form_round_built_with_certify_off_is_not_marked() {
        let script = [
            ("sketch.create", json!({"plane": "XY"})),
            ("sketch.line", json!({"points": [[0, 0], [60, 0]]})),
            ("sketch.line", json!({"points": [[60, 0], [60, 20]]})),
            ("sketch.spline.fit_point", json!({"points": [[60, 20], [45, 30], [30, 20], [15, 10], [0, 20]]})),
            ("sketch.line", json!({"points": [[0, 20], [0, 0]]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance": 20, "body_name": "S"})),
            ("solid.fillet", json!({"edges": [[30, 20, 20]], "radius": 2})),
        ];
        let build = |s: &mut Session| {
            for (c, p) in &script {
                run(s, c, p.clone());
            }
        };
        let marked = |s: &Session| s.model.state().bodies.iter().map(|b| b.body.unchecked_faces().len()).sum::<usize>();
        solidcraft_kernel::rigor::following_designs(|| {
            let mut off = Session::default();
            build(&mut off);
            assert_eq!(marked(&off), 0, "built off, the closed form's round carries its proof");
            let checked = run(&mut off, "diagnostics.validation", json!({"prove": true}));
            let p = &checked["proved"];
            let looked = ["proved", "checked", "unchecked"].iter().map(|k| p[k].as_u64().unwrap_or(0)).sum::<u64>();
            assert_eq!(looked, 0, "nothing left to prove: {checked}");
            let mut on = Session::default();
            run(&mut on, "document.certify_geometry", json!({"on": true}));
            build(&mut on);
            let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
            let (a, b) = (volume(&mut off), volume(&mut on));
            assert!((a - b).abs() < 1e-9 * a, "the same round either way: {a} vs {b}");
        });
    }

    /// Which bodies show, by world name, sorted.
    fn shown_bodies(s: &Session) -> Vec<String> {
        let mut shown: Vec<String> = s.world_state().unwrap().bodies.iter().filter(|b| s.body_visible(&b.name)).map(|b| b.name.clone()).collect();
        shown.sort();
        shown
    }

    #[test]
    fn swap_visibility_clearing_only_the_cue_does_not_dirty_the_file() {
        let mut s = Session::default();
        two_boxes(&mut s);
        run(&mut s, "browser.visibility", json!({"folder":"all","visible":false}));
        run(&mut s, "browser.swap_visibility", json!({}));
        assert!(s.visibility.swapped);
        s.mark_saved();
        run(&mut s, "browser.show_all", json!({}));
        assert!(!s.visibility.swapped && !s.is_dirty());
        run(&mut s, "edit.undo", json!({}));
        assert!(s.visibility.swapped && !s.is_dirty());
        run(&mut s, "edit.redo", json!({}));
        assert!(!s.visibility.swapped && !s.is_dirty());
        run(&mut s, "browser.visibility", json!({"items":["A"],"visible":false}));
        assert!(s.is_dirty());
    }

    #[test]
    fn swap_visibility_cue_follows_the_body_view_on_computed_undo() {
        let mut s = Session::default();
        two_boxes(&mut s);
        let mut worker = s.scratch();
        run(&mut worker, "body.rename", json!({"body":"A","name":"Peg"}));
        run(&mut worker, "solid.move", json!({"bodies":["Peg"],"translate":[0,0,5]}));
        run(&mut s, "browser.swap_visibility", json!({}));
        s.accept_computed(worker).unwrap();
        assert!(s.visibility.swapped && !s.body_visible("Peg"));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility.swapped, !s.body_visible("Peg"));
        run(&mut s, "edit.undo", json!({}));
        assert!(s.visibility.swapped && !s.body_visible("A"));
    }

    #[test]
    fn swap_visibility_marks_the_view_until_swap_back_or_show_all() {
        let mut s = Session::default();
        two_boxes(&mut s);
        assert!(!s.visibility.swapped);
        run(&mut s, "browser.swap_visibility", json!({}));
        assert!(s.visibility.swapped);
        let saved = serde_json::to_value(&s.visibility).unwrap();
        assert!(!serde_json::from_value::<solidcraft_doc::Visibility>(saved).unwrap().swapped);
        run(&mut s, "browser.visibility", json!({"items": ["A"], "visible": true}));
        assert!(s.visibility.swapped);
        run(&mut s, "browser.swap_visibility", json!({}));
        assert!(!s.visibility.swapped);
        run(&mut s, "edit.undo", json!({}));
        assert!(s.visibility.swapped);
        run(&mut s, "browser.show_all", json!({}));
        assert!(!s.visibility.swapped);
        run(&mut s, "edit.undo", json!({}));
        assert!(s.visibility.swapped);
        run(&mut s, "edit.redo", json!({}));
        assert!(!s.visibility.swapped);
    }

    /// Swap Shown and Hidden: what shows is hidden and what is hidden shows, bodies, sketches and
    /// origin items alike, in one undo step; swapped again it is the view it was, exactly.
    #[test]
    fn swap_visibility_flips_everything_and_back() {
        let mut s = Session::default();
        two_boxes(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Spare"}));
        run(&mut s, "sketch.finish", json!({}));
        let sketch = s.model.state().sketches[0].feature;
        run(&mut s, "browser.visibility", json!({"items": ["A"], "visible": false}));
        run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/sketches"], "visible": false}));
        assert!(!crate::view::sketch_shown(&s, sketch));
        let start = s.visibility.clone();
        let undo = s.undo.len();
        run(&mut s, "browser.swap_visibility", json!({}));
        assert_eq!(shown_bodies(&s), ["A"]);
        assert!(crate::view::sketch_shown(&s, sketch), "the sketch its folder hid shows");
        assert!(s.visibility.hidden_folders.is_empty(), "the swap hides no folder");
        assert!(
            crate::origins::ITEMS.iter().all(|o| !s.construction_visible(o) || s.visibility.hidden_origin.iter().any(|h| h == o)),
            "the origin is hidden"
        );
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        run(&mut s, "browser.swap_visibility", json!({}));
        assert_eq!(s.visibility, start, "swapped back, the view is exactly as it was, its hidden folder too");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(shown_bodies(&s), ["A"], "undo goes back to the swapped view");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility, start);
        // Changed in between, a swap works the view out again: still the other way round.
        run(&mut s, "browser.swap_visibility", json!({}));
        run(&mut s, "browser.visibility", json!({"items": ["B"], "visible": true}));
        run(&mut s, "browser.swap_visibility", json!({}));
        assert!(shown_bodies(&s).is_empty(), "A and B both showed, so both are hidden");
        assert!(!crate::view::sketch_shown(&s, sketch));
        // And with nothing hidden, everything is.
        run(&mut s, "browser.show_all", json!({}));
        assert_eq!(shown_bodies(&s), ["A", "B"]);
    }

    /// A placement hidden whole comes back whole, the rest is hidden by placement where it can be,
    /// and a swap ends an Isolate.
    #[test]
    fn swap_visibility_hides_whole_placements_and_ends_isolate() {
        let (mut s, first, second) = placed_twice();
        run(&mut s, "browser.visibility", json!({"paths": [first.clone()], "visible": false}));
        assert_eq!(shown_bodies(&s), [COPY, "Root"]);
        let start = s.visibility.clone();
        run(&mut s, "browser.swap_visibility", json!({}));
        assert_eq!(shown_bodies(&s), ["KB"]);
        assert_eq!(s.visibility.hidden_occurrences, [second], "the copy's placement is hidden whole");
        assert_eq!(s.visibility.hidden_bodies, ["Root"]);
        run(&mut s, "browser.swap_visibility", json!({}));
        assert_eq!(s.visibility, start);
        // An Isolate ends: Exit Isolation has nothing left to put back.
        run(&mut s, "browser.visibility", json!({"items": ["Root"], "visible": true, "isolate": true}));
        run(&mut s, "browser.swap_visibility", json!({}));
        assert!(s.visibility.before_isolate.is_none());
        assert_eq!(shown_bodies(&s), ["KB", COPY]);
        assert_eq!(s.visibility.hidden_occurrences, Vec::<Vec<u64>>::new());
        assert!(s.execute("browser.unisolate", &json!({})).is_err(), "nothing is isolated");
    }

    /// A swap after the design changed works the view out again rather than putting back the
    /// one from before the first swap: a body added since, which shows, is hidden.
    #[test]
    fn swap_visibility_after_a_design_change_hides_the_new_body() {
        let mut s = Session::default();
        two_boxes(&mut s);
        run(&mut s, "browser.visibility", json!({"items": ["A"], "visible": true, "isolate": true}));
        run(&mut s, "browser.swap_visibility", json!({}));
        assert_eq!(shown_bodies(&s), ["B"]);
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [40, 0, 0], "body_name": "C"}));
        assert_eq!(shown_bodies(&s), ["B", "C"]);
        run(&mut s, "browser.swap_visibility", json!({}));
        assert_eq!(shown_bodies(&s), ["A"], "C showed, so it is hidden; no stale Isolate comes back");
        assert!(s.visibility.before_isolate.is_none());
    }

    /// A part placed twice shows its sketch on each copy by that copy's own eye: each copy flips.
    #[test]
    fn swap_visibility_flips_each_copy_of_a_sketch() {
        let mut s = Session::default();
        let own = run(&mut s, "component.create", json!({"name": "Sketch Part"}))["occurrence"].as_u64().unwrap();
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let copy = run(&mut s, "occurrence.copy", json!({"occurrence": own, "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
        assert!(s.world_state().unwrap().sketch_copies.get(&sketch).is_some_and(|c| c.iter().any(|c| c.path == [copy])));
        run(&mut s, "browser.visibility", json!({"paths": [[own]], "visible": false}));
        assert!(!crate::view::sketch_shown(&s, sketch) && crate::view::sketch_shown_at(&s, sketch, &[copy]));
        run(&mut s, "browser.swap_visibility", json!({}));
        assert!(crate::view::sketch_shown(&s, sketch), "the hidden copy shows");
        assert!(!crate::view::sketch_shown_at(&s, sketch, &[copy]), "the shown copy is hidden");
    }

    /// With the Origin hidden by the app's preference (no choice kept in the design), the Origin
    /// counts as hidden, so a swap shows it.
    #[test]
    fn swap_visibility_shows_an_origin_the_preference_hides() {
        let mut s = Session::default();
        two_boxes(&mut s);
        assert!(s.visibility.origin_hidden.is_none());
        run(&mut s, "browser.swap_visibility", json!({"origin_shown": false}));
        assert_eq!(s.visibility.origin_hidden, Some(false), "the folder opens");
        assert!(crate::origins::ITEMS.iter().all(|o| !s.visibility.hidden_origin.iter().any(|h| h == o)), "and its items show");
        assert!(s.execute("browser.swap_visibility", &json!({"origin_shown": 1})).is_err());
    }

    /// Opening a sketch between two swaps changes neither the design nor the view, but a swap
    /// leaves an open sketch as it is: the second swap works the view out again instead of
    /// putting back the first view's eye on the open sketch.
    #[test]
    fn swap_visibility_after_opening_a_sketch_leaves_it_alone() {
        let mut s = Session::default();
        two_boxes(&mut s);
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.line", json!({"points": [[20, 0], [30, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        assert!(crate::view::sketch_shown(&s, sketch));
        run(&mut s, "browser.swap_visibility", json!({}));
        assert!(s.visibility.hidden_sketches.contains(&sketch), "the shown sketch is hidden");
        run(&mut s, "sketch.edit", json!({"sketch": sketch}));
        run(&mut s, "browser.swap_visibility", json!({}));
        assert!(s.visibility.hidden_sketches.contains(&sketch), "the open sketch keeps its hidden eye");
        assert_eq!(shown_bodies(&s), ["A", "B"], "the rest swaps back");
    }

    /// A construction plane may be named like an Origin item, with which it shares its hidden
    /// entry; the plane wins it, so a swap hides the shown plane whatever the Origin does.
    #[test]
    fn swap_visibility_hides_a_plane_named_like_an_origin_item() {
        let mut s = Session::default();
        two_boxes(&mut s);
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "O"}));
        assert!(s.construction_visible("O"));
        run(&mut s, "browser.swap_visibility", json!({"origin_shown": false}));
        assert!(!s.construction_visible("O"), "the plane is hidden");
        assert!(s.visibility.hidden_origin.iter().all(|h| h != "XY"), "the hidden Origin shows");
    }

    /// A part with a body and a sketch, placed twice: in the first the body is hidden and the
    /// sketch shows, the second is hidden whole. A swap shows both bodies and the second copy of
    /// the sketch, and hides the first copy, though the sketch has one eye for both.
    #[test]
    fn swap_visibility_flips_sketch_copies_beside_bodies() {
        let mut s = Session::default();
        let own = run(&mut s, "component.create", json!({"name": "Part"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "P"}));
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.line", json!({"points": [[20, 0], [30, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let copy = run(&mut s, "occurrence.copy", json!({"occurrence": own, "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
        let bodies = shown_bodies(&s);
        assert_eq!(bodies.len(), 2, "{bodies:?}");
        let first_body = s.occurrence_bodies(&[own], true).unwrap()[0].clone();
        run(&mut s, "browser.visibility", json!({"items": [first_body.clone()], "visible": false}));
        run(&mut s, "browser.visibility", json!({"paths": [[copy]], "visible": false}));
        assert!(shown_bodies(&s).is_empty());
        assert!(crate::view::sketch_shown(&s, sketch) && !crate::view::sketch_shown_at(&s, sketch, &[copy]));
        let before = s.visibility.clone();
        let r = run(&mut s, "browser.swap_visibility", json!({}));
        assert_eq!(shown_bodies(&s), bodies, "both bodies show");
        assert!(!crate::view::sketch_shown(&s, sketch), "the copy that showed is hidden");
        assert!(crate::view::sketch_shown_at(&s, sketch, &[copy]), "the hidden copy shows");
        assert_eq!(r["changed"].as_u64(), Some(crate::cmd::browser::OwnStates::of(&before).changed(&s.visibility) as u64), "{r}");
    }

    #[test]
    fn swap_visibility_moving_a_sketch_path_preserves_a_concurrent_hide() {
        let mut start = solidcraft_doc::Visibility::default();
        start.hidden_sketch_copies.entry(3).or_default().insert(vec![1, 2]);
        let mut worker = start.clone();
        worker.hidden_sketch_copies.insert(3, [vec![4, 2]].into());
        let mut live = start.clone();
        crate::merge_view(&mut live, &start, worker.clone());
        assert_eq!(live, worker);
        live.hidden_sketches.push(3);
        live.hidden_sketch_copies.clear();
        crate::merge_view(&mut live, &start, worker);
        assert!(live.hidden_sketches.contains(&3) && live.hidden_sketch_copies.is_empty());
    }

    /// Two placements of the same assembly share their child occurrence id. One placement
    /// shows just the rectangle and the other is hidden whole (#36863).
    #[test]
    fn swap_visibility_flips_mixed_sketches_in_repeated_assemblies() {
        let mut s = Session::default();
        let parent = run(&mut s, "component.create", json!({"name": "Assembly"}))["occurrence"].as_u64().unwrap();
        let child = run(&mut s, "component.create", json!({"name": "Part"}))["occurrence"].as_u64().unwrap();
        let rect = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-12, -8], "p1": [12, 8]}));
        run(&mut s, "sketch.finish", json!({}));
        let circle = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let copy = run(&mut s, "occurrence.copy", json!({"occurrence": parent, "translate": [36, 0, 0]}))["occurrence"].as_u64().unwrap();
        let shown = |s: &Session, id| [crate::view::sketch_shown(s, id), crate::view::sketch_shown_at(s, id, &[copy, child])];
        run(&mut s, "browser.visibility", json!({"items": [circle], "visible": false}));
        run(&mut s, "browser.visibility", json!({"paths": [[copy]], "visible": false}));
        assert_eq!(shown(&s, rect), [true, false]);
        assert_eq!(shown(&s, circle), [false, false]);
        let before = s.visibility.clone();
        let result = run(&mut s, "browser.swap_visibility", json!({}));
        assert_eq!(shown(&s, rect), [false, true]);
        assert_eq!(shown(&s, circle), [true, true]);
        assert!(!crate::view::sketch_shown_at(&s, rect, &[parent, child]));
        let swapped = s.visibility.clone();
        assert_eq!(result["visibility"], json!(swapped));
        // A build that knows only the shared eyes may omit the last visibility setting
        // on save. It keeps unknown top-level fields, so the hidden rectangle must survive.
        let mut file: serde_json::Value = serde_json::from_str(&s.design().to_json()).unwrap();
        assert_eq!(file["hidden_sketch_copies"], json!(swapped.hidden_sketch_copies));
        assert!(file["visibility"].get("hidden_sketch_copies").is_none());
        file.as_object_mut().unwrap().remove("visibility");
        let kept = Session::new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap());
        assert_eq!(shown(&kept, rect), [false, true]);
        let mut opened = reopen(&s);
        // The border's mark is not saved with the design; everything else is.
        assert!(swapped.swapped && !opened.visibility.swapped);
        assert_eq!(opened.visibility, solidcraft_doc::Visibility { swapped: false, ..swapped.clone() });
        assert_eq!(shown(&opened, rect), [false, true]);
        run(&mut opened, "browser.swap_visibility", json!({}));
        assert_eq!(shown(&opened, rect), [true, false]);
        assert_eq!(shown(&opened, circle), [false, false]);
        run(&mut s, "browser.swap_visibility", json!({}));
        assert_eq!(s.visibility, before);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility, swapped);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.visibility, before);

        run(&mut s, "browser.swap_visibility", json!({}));
        let r = run(&mut s, "browser.visibility", json!({"items": [rect], "visible": true}));
        assert_eq!(r["changed"], 1);
        assert_eq!(shown(&s, rect), [true, true]);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(shown(&s, rect), [false, true]);
        run(&mut s, "browser.show_all", json!({}));
        assert_eq!(shown(&s, rect), [true, true]);
    }

    #[test]
    fn unbuilt_pattern_chain_and_swap_preserve_copy_overrides() {
        // A -> B with B -> C, then A <-> B, over an unbuilt pattern of both: each copy follows its
        // own source once, and the overrides kept under its name go with it.
        for (second, names) in [("C", ["B (2)", "C (3)"]), ("A", ["B (2)", "A (3)"])] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [30, 10]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "new", "name": "BaseExt"}));
            run(&mut s, "body.rename", json!({"body": "Body1", "name": "A"}));
            run(&mut s, "body.rename", json!({"body": "Body2", "name": "B"}));
            let ext_id = s.doc.find_feature("BaseExt").unwrap().id;

            run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["A"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 40, "name": "Pat"}));
            let pat_id = s.doc.find_feature("Pat").unwrap().id;
            assert_eq!(s.doc.feature(pat_id).unwrap().body_names, ["A (2)"]);

            // Roll back so `Pat` is unbuilt, add `"B"` as a source with a copy of its own, and set an
            // override on each copy.
            run(&mut s, "timeline.rollback", json!({"position": 2}));
            if let solidcraft_doc::FeatureKind::Pattern { bodies, .. } = &mut s.doc_mut().feature_mut(pat_id).unwrap().kind {
                bodies.push(solidcraft_doc::BodyName::from("B"));
            }
            s.doc_mut().feature_mut(pat_id).unwrap().body_names.push("B (3)".into());
            s.doc_mut().materials.insert("A (2)".into(), "Aluminum".into());
            s.doc_mut().materials.insert("B (3)".into(), "Copper".into());
            let st = s.model.state();
            let pairs = vec![("A".to_string(), "B".to_string()), ("B".to_string(), second.to_string())];
            let renames: std::collections::BTreeMap<String, String> = pairs.iter().cloned().collect();
            super::apply_feature_body_renames(&mut s, "body.rename", ext_id, &pairs, &renames, &st).unwrap();
            assert_eq!(s.doc.feature(pat_id).unwrap().body_names, names, "each copy follows its own source once");
            assert_eq!(s.doc.materials.get(names[0]).map(String::as_str), Some("Aluminum"));
            assert_eq!(s.doc.materials.get(names[1]).map(String::as_str), Some("Copper"));
            assert!(!s.doc.materials.contains_key("A (2)") && !s.doc.materials.contains_key("B (3)"));
        }
    }
}

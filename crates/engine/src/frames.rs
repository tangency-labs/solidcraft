//! Component frames for picks. The viewport shows the placed model (`Session::world_state`):
//! a component's bodies and sketches moved by its occurrence (and pasted instances moved by
//! theirs). Features are made and kept in their component's own frame. So a command's picked
//! points and directions, given in the world, are mapped into the frame of the body they lie on
//! (through the inverse of that body's placement), and points that create geometry into the
//! active component's frame, before the command runs. Instance body names ("Body1 (Occ:2)")
//! become the component's body name.
//!
//! Nothing changes while every placement is the identity (the common case, and every design
//! without moved components).

use std::collections::{BTreeMap, VecDeque};

use cad_values::Vec3;
use serde_json::{Map, Value};
use solidcraft_doc::{Mat, apply_point, apply_vector, is_identity, map_dir_expr, map_point_expr, map_vector_expr, mat_inverse};
use solidcraft_geom::Vec3Geom;

use crate::Session;

/// How a parameter is mapped.
#[derive(Clone, Copy, PartialEq)]
enum K {
    /// A point on a body (a pick): into that body's frame.
    Pick,
    /// A list of picks: `[[x,y,z]…]` or `[{point|face|edge: [x,y,z], body?}…]`.
    Picks,
    /// A list of picks on the body `tool.body` names, not `body`: Split Body's other tool faces
    /// lie on its tool, and `body` is what it cuts (#9305).
    ToolPicks,
    /// A trim's tool face `{body, point}` or curves `{sketch, curves, direction}`, which the trim
    /// reads in its own component's frame: the point into the active component's frame, a
    /// direction `[x, y, z]` turned with it (one given by name stays).
    ActiveTool,
    /// A point that places new geometry: into the active component's frame.
    Make,
    /// A point on the object an extrude or a revolve runs to or from: as `Make`, after a point
    /// on a part whose move is not captured goes from where the part is shown to where the design
    /// has it ([`pending_pick_frame`]), which is where the feature measures to it.
    Object,
    /// A point on a sheet, or a list of them, that the feature reads in its own component's frame
    /// and takes into its sheet's component itself, as the design places the two (a fold's or a
    /// jog's line and fixed point, `relative_transform` in the doc): into the frame of the body
    /// under it, where it is shown, then from that body's component into the active one as the
    /// design places them, so a placement not captured yet or a pose counts once.
    SheetPoints,
    /// Split Face's tool face, `{body, point}`: the point read in the frame of the faces the
    /// command splits, the body by its own name (`Mapper::tool_face`).
    ToolFace,
    /// A direction turned with the active component's frame, not with the command's first pick
    /// as `Dir`: Split Face's sweep, which its 3D-curve branch takes from the feature's component
    /// into the frame of the body it splits itself.
    ActiveDir,
    /// A direction: turned with the command's frame.
    Dir,
    /// A primitive's axis: a direction as `Dir` (including X, Y or Z by name, #21098), or
    /// `[x, y, z]` / `{x, y, z}` with unitless expressions (#18822), turned with the command's frame
    /// and kept as expressions.
    PrimitiveAxis,
    /// A displacement with length expressions: turned without the frame's translation.
    Delta,
    /// A point the command's bodies move about: into the frame of those bodies (the command's
    /// frame, as its directions are).
    Moved,
    /// An arbitrary axis object in the authoring frame: {origin, dir}.
    Axis,
    /// A point or plane that limits or cuts the command's bodies (a thread's `from` and `up_to`, a
    /// draft's neutral plane, a split plane): a point `[x, y, z]`, `{x, y, z}` or `{point}`, a
    /// plane object (`{face}`, `{origin, normal}`, `{origin, x_dir, y_dir}`; an origin may be
    /// length expressions) or a plane name. It goes into the frame of the command's first pick
    /// (else of the body it names), whether or not it lies on a body: a point in the air or a
    /// plane origin off the surface has no body under it to find the frame by.
    Plane,
    /// What a surface extension runs up to (`surface.extend`'s `up_to`), which it reads in its
    /// sheet's frame (#32918): a plane given by its place, as [`K::Plane`] (into the frame of the
    /// first pick, the sheet's edge); a plane the design names, by its name (the extension finds
    /// it again each time in its component, following its edits, and takes it into the sheet's
    /// frame); a face `{body, point}`, the point a pick on that body, into its own frame
    /// (the extension moves the body into the sheet's frame itself); a whole body `{body}`, by its
    /// own name, neither of them a further placement of its part (refused: it would be read at
    /// the first). `"bounds"` and `"each_other"` stay: they are no plane names.
    UpTo,
    /// A body name, or a list of them.
    Body,
    /// Points on a combine's tools (one, or a list): into the frame of the body `target` names
    /// (else the first of `tools`, for a Boundary Fill's cells), where it is shown. The combine moves its tools into its target's frame before it grows
    /// the faces picked on them.
    TargetPoints,
    /// A position in the named body's frame, independent of the frame of any tool picks.
    BodyPoint,
    /// A point (or a list of picks) for the sketch being made or edited: into that sketch's
    /// component frame, whichever component the geometry under it belongs to (a sketch in the
    /// root on a moved component's face finds the face where it is shown).
    Here,
    /// A plane object for a new sketch or canvas (or a mirror's copies): into the active
    /// component's frame.
    HerePlane,
    /// A list of picks a new feature of the active component keeps and finds again in its own
    /// frame (a cylinder's or a cone's reference edges): into the active component's frame,
    /// whichever body is under them, as the feature's `base` and `axis` go.
    ActivePicks,
    /// Points on bodies that the feature reads in the world and the active component's frame
    /// takes in whole afterwards (a sweep's or a pipe's `path_edges`): only a pick on a part
    /// whose move is not captured goes from where the part is shown to where the design has it
    /// ([`pending_pick_frame`]).
    PendingPicks,
    /// A sweep's orientation: the points on its `faces`, as [`K::PendingPicks`]. Any other stays.
    PendingFaces,
    /// Ordered trim planes, each authored in the active component's frame.
    HerePlanes,
    /// A direction `[x, y, z]` for the sketch being made or edited (an isoparametric curve's):
    /// turned into that sketch's component frame, as its `Here` points go. A direction by name
    /// (`u`, `v`, `sketch`, `curve`) stays as it is.
    HereDir,
}

use K::*;

/// What `timeline.redefine` maps for a surface revolve, which no command is called.
const SURFACE_REVOLVE_EDIT: &str = "surface.revolve (edit)";
const TRANSFORM_FACE: &str = "solid.transform_face";

/// What `timeline.redefine` maps for a box: Edit Feature gives back the sizes the box saved, in
/// its component's frame, so only a new corner or centre is a world point (`Mapper::world_box`
/// is for a new box).
const BOX_EDIT: &str = "solid.box (edit)";

/// The construction planes made of picks alone (`cmd::picked_plane`): their references are
/// parsed and mapped as a whole, saved forms included, rather than key by key (#12022).
const PICKED_PLANES: [&str; 4] =
    ["construct.plane.axis_point", "construct.plane.two_edges", "construct.plane.three_points", "construct.plane.perpendicular"];

/// The construction axes (`cmd::picked_axis`), every one of them made of picks alone: an Edit
/// Feature of an axis maps its references as a whole, as the picked planes do (#28024).
const PICKED_AXES: [&str; 5] = [
    "construct.axis.through_cylinder",
    "construct.axis.normal_to_face",
    "construct.axis.two_planes",
    "construct.axis.two_points",
    "construct.axis.edge",
];

/// The construction points (`cmd::picked_point`): an Edit Feature of a point maps its references
/// as a whole, as the picked planes and axes do.
const PICKED_POINTS: [&str; 7] = [
    "construct.point.vertex",
    "construct.point.two_edges",
    "construct.point.three_planes",
    "construct.point.center",
    "construct.point.edge_plane",
    "construct.point.along_path",
    "construct.point.average",
];

/// Commands of which [`table`] maps only the face picks: the rest of their geometry goes into the
/// active component's frame with the feature, as for a command with no entry.
const FACE_PICKS_ONLY: [&str; 2] = ["solid.pattern.rectangular", "solid.pattern.circular"];

/// The keys whose values name bodies, wherever they are in a command's params: a body name given
/// with spaces around it is looked up without them. Every `Body` key of `table` is here.
pub(crate) const BODY_NAME_KEYS: &[&str] = &[
    "against",
    "as_mesh",
    "bodies",
    "body",
    "exclude_pairs",
    "face_bodies",
    "face_body",
    "ignore",
    "keep_body",
    "part",
    "participants",
    "path_body",
    "slot_plate",
    "slot_plates",
    "source_body",
    "tab_plate",
    "tab_plates",
    "target",
    "target_bodies",
    "target_body",
    "targets",
    "tool",
    "tool_bodies",
    "tools",
];

/// The parameters each command takes in world coordinates.
fn table(id: &str) -> &'static [(&'static str, K)] {
    match id {
        "solid.extrude" => &[
            ("face", Pick),
            ("faces", Picks),
            ("face_body", Body),
            ("from", Object),
            ("to", Object),
            ("to2", Object),
            ("targets", Body),
            ("participants", Body),
        ],
        "solid.revolve" => &[("face", Pick), ("axis", Axis), ("to", Object), ("targets", Body), ("participants", Body)],
        // A sweep profile given as a body face: the face point, in the frame of the body under it.
        // The sweep's own geometry (its path on a body's edges, the direction its profile follows)
        // stays in the world, and goes into the active component's frame
        // (`to_active_frame_geometry`).
        "solid.sweep" => &[("face", Pick), ("face_body", Body), ("path_edges", PendingPicks), ("orientation", PendingFaces)],
        // These keep the rest of their geometry in the world for `to_active_frame`.
        "surface.sweep" => &[("path_edges", PendingPicks), ("orientation", PendingFaces)],
        "solid.pipe" => &[("path_edges", PendingPicks)],
        // A loft section given as a body face, `{face, body?}`: each in the frame of its body.
        "solid.loft" => &[("sections", Picks)],
        // Edit Feature of a surface revolve (`map_local`): its `{origin, dir}` axis. A new surface
        // revolve has no entry, so it is taken into the active frame whole (`to_active_frame`),
        // picked edge and face axes too.
        SURFACE_REVOLVE_EDIT => &[("axis", Axis)],
        // A new box's corner or centre and its sizes are along the world axes (`Mapper::world_box`).
        "solid.box" | BOX_EDIT | "solid.sphere" | "solid.wedge" => &[("corner", Make), ("center", Make)],
        "solid.cylinder" | "solid.torus" | "solid.cone" => &[("base", Make), ("center", Make), ("axis", PrimitiveAxis), ("references", ActivePicks)],
        // Coil's axis may also be a reference (a named axis, an edge, `{origin, dir}`); `Axis`
        // turns a bare direction (including X, Y or Z by name, #21098) as `PrimitiveAxis` does.
        "solid.coil" => &[("base", Make), ("center", Make), ("axis", Axis)],
        // A fillet by faces picks faces; a variable or spline fillet's `start` lies near an end of
        // its edges, in their frame; a corner setback's `vertex` is a corner of the body.
        "solid.fillet" => &[("edges", Picks), ("faces", Picks), ("between_faces", Picks), ("start", Plane), ("setbacks", Picks), ("body", Body)],
        "solid.chamfer" => &[("edges", Picks), ("body", Body)],
        "solid.vertex_chamfer" => &[("vertices", Picks), ("body", Body)],
        // Press-in hardware drills its mounting hole as a hole does (`features::hole_with`).
        "solid.hole" | "sheet.hardware" => {
            &[("position", Pick), ("references", Picks), ("direction", PrimitiveAxis), ("body", Body), ("targets", Body), ("participants", Body)]
        }
        // The point a scale grows about, in the frame of the bodies it scales, as a move's pivot; a
        // vertex, face or edge it grows about, in the frame of the body picked, where it is looked for.
        "solid.scale" => &[("origin", Moved), ("about", Picks), ("bodies", Body)],
        "solid.offset_face" | "solid.shell" | "face.delete" => &[("faces", Picks), ("body", Body)],
        // A pattern of faces. Its directions and axes stay in the world for `to_active_frame`
        // (`FACE_PICKS_ONLY`).
        "solid.pattern.rectangular" | "solid.pattern.circular" => &[("faces", Picks), ("body", Body)],
        // Split Face finds its faces where they are shown, and its plane in the frame of the faces
        // picked. Its tool face's point goes into that frame too: the split cuts with the tool's
        // surface as the tool body has it, so a tool face is found only on a body placed with the
        // faces (a tool on a part placed apart is refused, as it was, rather than cutting where
        // that part was made). The sketch it may split with is read in the sketch's own
        // component.
        "solid.split_face" => {
            &[("faces", Picks), ("face_bodies", Body), ("plane", Plane), ("tool", ToolFace), ("direction", ActiveDir), ("body", Body)]
        }
        TRANSFORM_FACE => &[("face", Pick), ("body", Body), ("translate", Delta), ("axis", Dir), ("origin", Moved)],
        "solid.thread" => &[("face", Pick), ("faces", Picks), ("from", Plane), ("up_to", Plane)],
        "shaft_spline.insert" => &[("shaft_face", Pick), ("shaft_start", Pick), ("bore_face", Pick), ("bore_start", Pick)],
        "solid.emboss" => &[("face", Make)],
        "solid.dome" => &[("face", Pick), ("body", Body)],
        "solid.draft" => &[("faces", Picks), ("neutral", Plane), ("pull", Dir), ("body", Body)],
        "solid.parting_draft" => &[("plane", Plane), ("exclude", Picks), ("body", Body)],
        "solid.press_pull" => &[("face", Pick), ("edges", Picks), ("body", Body), ("face_body", Body)],
        "solid.replace_face" => &[("faces", Picks), ("target_face", Pick), ("target", Plane), ("body", Body)],
        // A dogbone's edges, its faces and the bit's axis, all in the frame of the body picked.
        "solid.dogbone" => &[("edges", Picks), ("faces", Picks), ("along", Dir), ("body", Body)],
        // Align finds its picks where they are shown and takes both ends into the moved bodies'
        // frame itself: a pick mapped into the frame of the body under it would put the two ends
        // in different frames when they lie on separately placed components.
        "solid.align" => &[("bodies", Body)],
        // Midsurface finds its own pairs of faces in the solid's frame: picked pairs go there,
        // and the command is not taken whole into the active component's frame on top.
        "surface.midsurface" => &[("pairs", Picks), ("exclude", Picks), ("body", Body)],
        // Rebuild Surface refits its faces, and Convert to NURBS converts them, in their body's own
        // frame, as Offset Faces does.
        "surface.rebuild" | "surface.convert_to_nurbs" => &[("faces", Picks), ("body", Body)],
        // Edit Face moves its face's points in their body's own frame, as Rebuild Surface does.
        "surface.edit_face" => &[("face", Pick), ("body", Body)],
        // Convert to Freeform opens its face's net in that body's frame, as Edit Face reads it.
        "form.edit_face" => &[("face", Pick), ("body", Body)],
        // A trim cuts its sheet in the sheet's own frame: the points to keep go there (a mutual
        // trim's on the other sheet too: it is cut where the first one is), and so does a cutting
        // plane given by points.
        // Its tool face and curves it reads in its own component, as the whole trim was taken.
        "surface.trim" => &[("keep", Picks), ("keep_with", Picks), ("plane", Plane), ("tool", ActiveTool), ("curves", ActiveTool)],
        // Each of the two faces is kept on its own body, so it stays on it when a part moves (#37978).
        "surface.fillet" | "surface.chamfer" => &[("a", Picks), ("b", Picks)],
        // An extension grows its sheet in the sheet's own frame, as a trim cuts it (#32918): the
        // edges go there, and what it runs up to is read from there (`K::UpTo`).
        "surface.extend" => &[("edges", Picks), ("body", Body), ("up_to", UpTo)],
        // A mirror keeps the placement its bodies were picked at (`cmd::features::placed_bodies`);
        // its plane is in the active component, where the copies go.
        "solid.mirror" => &[("plane", HerePlane)],
        // Split Body's other surface bodies keep the names of further placements, as a combine's
        // tools do (#20040).
        "solid.split_body" => &[
            ("plane", Plane),
            ("trim_planes", HerePlanes),
            ("tool", Picks),
            ("tool_faces", ToolPicks),
            ("bodies", Body),
            ("body", Body),
            ("keep_name_at", BodyPoint),
        ],
        "plastic.boss" | "plastic.snap_fit" | "plastic.rest" => {
            &[("position", Pick), ("direction", Dir), ("hook", Dir), ("along", Dir), ("body", Body)]
        }
        "plastic.lip" => &[("face", Pick), ("body", Body)],
        "sheet.convert" => &[("face", Pick), ("faces", Picks), ("skip", Picks), ("engrave", Picks), ("bends", Picks), ("body", Body)],
        "sheet.recognize" => &[("face", Pick), ("skip", Picks), ("bends", Picks), ("body", Body)],
        "sheet.flange" | "sheet.hem" => &[("edges", Picks), ("body", Body)],
        // A fold's line and fixed point are read in the fold's own component, which takes them
        // into its sheet's frame itself (as it does a sketch line): left in the sheet's frame
        // here, a fold made with the root active would be moved twice.
        "sheet.fold" | "sheet.jog" => &[("points", SheetPoints), ("fixed", SheetPoints), ("body", Body)],
        // The panel that stays is found on the sheet as it is stored.
        "sheet.unfold" => &[("fixed", Pick), ("body", Body)],
        "sheet.path_flange" => &[("edge", Pick), ("body", Body)],
        "sheet.perforate" | "sheet.tab" | "sheet.bead" => &[("body", Body)],
        "solid.cell_grid" | "solid.living_hinge" => &[("anchor", Make), ("targets", Body), ("participants", Body)],
        "solid.tab_slot" => &[("tab_plates", Body), ("slot_plates", Body), ("participants", Body)],
        "sketch.create" | "sketch.redefine" => &[("plane", HerePlane)],
        // Its planes are sketched as `sketch.create`'s, and measured against the body first.
        "mesh.section_stack" => &[("plane", HerePlane)],
        // Exact face capture reads world picks in `sketch_face::capture_with` (#27739).
        "canvas.decal" => &[("at", Make)],
        "canvas.insert" => &[("plane", HerePlane), ("at", Make)],
        "sketch.project" | "sketch.intersect" | "sketch.include_3d" | "sketch.repair_link" => &[("refs", Here), ("ref", Here)],
        "sketch.project_to_surface" => &[("face", Here), ("faces", Here), ("direction", HereDir)],
        "sketch.isoparametric_curve" => &[("face", Here), ("direction", HereDir)],
        // A helix's face and its start and end points (`{point}`; an `{angle}` stays as it is).
        "sketch.helix" => &[("face", Here), ("start", Here), ("end", Here)],
        "sketch.intersection_curve" => &[("a", Here), ("b", Here)],
        "surface.offset_curve" => &[("face", Here), ("from", Here)],
        // A fastener's `at` picks locate host occurrences and feed joint.create in world
        // coordinates. Only free placement belongs in the active component's frame.
        "parts.insert" | "parts.fastener" => &[("point", Make), ("direction", Dir)],
        // Paste Look assigns the copied look to the targets `appearance.assign` takes, picked
        // where they are shown.
        "appearance.assign" | "appearance.paste" => &[("faces", Picks), ("bodies", Body), ("body", Body)],
        "solid.move" => &[("bodies", Body), ("translate", Delta), ("axis", Dir), ("origin", Moved)],
        // A combine's tools keep the names of further placements (`Drill (Hinge:2)`): each cuts
        // where its own occurrence puts it, not at the component's first placement (#20040). So
        // does its target: the combine itself makes that placement independent, which needs to
        // know which placement it is, and takes the model's name for it otherwise. The tool faces
        // an offset grows are found on the tools moved into the target's frame.
        "solid.combine" => &[("offset_faces", TargetPoints)],
        // A box is around each body where its own occurrence puts it, as a combine's tools cut, so
        // `bodies` keeps the names of further placements too. Those inside the placement being
        // edited the command names itself (`from_first_placement`).
        "solid.bounding_solid" => &[],
        // Its cells are points in space, picked where the tools are shown: the feature keeps them
        // in the first tool's frame, so they move with that tool's part.
        "solid.boundary_fill" => &[("cells", TargetPoints), ("tools", Body)],
        "solid.remove" | "material.assign" => &[("bodies", Body)],
        _ => &[],
    }
}

/// Commands with no row in [`table`] that keep picks, points or directions in the feature:
/// Edit Feature gives them back as they are shown (in the world), and the constructor takes them
/// into the feature's component, as it does for a new one (`component::to_active_frame`). Marking
/// the redefine as mapped would keep them in the world, where the rebuild looks for the face or
/// edge at the wrong point.
pub(crate) fn picks_stay_world(id: &str) -> bool {
    matches!(
        id,
        "surface.offset"
            | "surface.sweep"
            | "surface.ruled"
            | "surface.match"
            | "surface.fair"
            | "surface.morph"
            | "surface.untrim"
            | "surface.inset"
            | "surface.blend"
            | "surface.patch"
            | "surface.loft"
            | "surface.boundary"
            | "surface.unstitch"
            | "surface.reverse_normal"
            | "surface.extrude"
            | "solid.pipe"
            | "solid.rib"
            | "solid.web"
            | "construct.plane.tangent"
            | "construct.plane.midplane"
            | "construct.plane.along_path"
            | "construct.plane.square_to_line"
    )
}

/// The placements that take a point saved in `feature` to where Edit Feature shows it. A pick
/// saved `on_body` is in the frame of the body it is on (`body`, else any body), one frame per
/// placement of that body, which is looked for in the model before the feature: a later one may
/// have removed it. The feature's own component's frame comes last there, for a command given the
/// point as it is saved. Any other pick is in the component's frame alone.
///
/// `named` is what the edit calls that body. Where it is one of its placements by its world name
/// (`Sheet`, `Sheet (Part:2)`), the edit's picks are read there and nowhere else ([`frame_at`]),
/// so that placement is the only one, without the component's either: a point can be one pick
/// through it and another through the next.
///
/// Without `body`, the body `first`, the feature's first saved pick, lies on comes before the others,
/// at the placement its component is edited in: the feature found its body by that pick, and an edit
/// that keeps none of the picks has nothing else to tell the placements apart by.
pub(crate) fn saved_pick_frames(
    s: &Session,
    feature: &solidcraft_doc::Feature,
    body: Option<&str>,
    first: Option<Vec3>,
    named: Option<&str>,
    on_body: bool,
) -> Vec<Mat> {
    let mut frames: Vec<Mat> = Vec::new();
    if on_body {
        let before = s.model.state_before(feature.id);
        let mut placed = s.placed_document().body_frames_with_source(&before);
        placed.retain(|(world, own, ..)| body.is_none_or(|body| body == own || body == world));
        if let Some((.., m)) = placed.iter().find(|(world, ..)| Some(world.as_str()) == named) {
            return vec![*m];
        }
        if body.is_none()
            && let Some(first) = first
        {
            let active = s.active_path();
            let holds: std::collections::BTreeSet<&str> =
                before.bodies.iter().filter(|b| body_distance(b, first).is_some()).map(|b| b.definition_name()).collect();
            placed.sort_by_key(|(_, own, component, path, _)| (!holds.contains(own.as_str()), *component != s.active_component || *path != active));
        }
        for (.., m) in placed {
            if !frames.contains(&m) {
                frames.push(m);
            }
        }
    }
    let m = component_frame(s, feature.component);
    if !frames.contains(&m) {
        frames.push(m);
    }
    frames
}

/// Where `component` is shown: at the placement it is edited in while it is the active one, else
/// at its first.
pub fn component_frame(s: &Session, component: u64) -> Mat {
    if component == s.active_component { s.active_component_frame() } else { s.placed_document().component_transform(component) }
}

/// Which saved pick each given pick is ([`match_saved_picks`]).
pub(crate) struct KeptPicks {
    /// For each given pick, the index of the saved pick it is; `None` for a new one. No saved
    /// pick is named twice.
    pub from: Vec<Option<usize>>,
    /// The placement the saved picks are shown through: a point saved with them is shown at
    /// `apply_point(&frame, point)`.
    pub frame: Mat,
}

/// Match the picks an edit gives, as shown in the world, to the feature's saved ones, one to one
/// and by point, so that what was set on a pick (a distance of its own) stays with it when picks
/// are added, taken away or reordered. `frames` are the placements the saved points may be shown
/// through ([`saved_pick_frames`]): the one under which most picks are found is taken, the first
/// of equals, never one for one pick and another for the next.
///
/// Two points are one pick when they differ by no more than the rounding of taking a point into
/// a frame and back: each coordinate is a sum of four products, so a trip loses a few
/// `f64::EPSILON` of the sizes added, and 64 of them bound the trips there are (saved, shown by
/// the window, shown here); never less than 1e-9 mm. The nearest pair is matched first, so saved
/// picks close together each keep their own.
pub(crate) fn match_saved_picks(given: &[Vec3], saved: &[Vec3], frames: &[Mat]) -> KeptPicks {
    let mut best: Option<(usize, KeptPicks)> = None;
    for m in frames {
        let shown: Vec<Vec3> = saved.iter().map(|p| apply_point(m, *p)).collect();
        let from = if given == shown.as_slice() { (0..given.len()).map(Some).collect() } else { nearest_picks(given, saved, &shown, m) };
        let found = from.iter().flatten().count();
        if best.as_ref().is_none_or(|(most, _)| found > *most) {
            best = Some((found, KeptPicks { from, frame: *m }));
        }
        if found == given.len().min(saved.len()) {
            break;
        }
    }
    best.map_or_else(|| KeptPicks { from: vec![None; given.len()], frame: solidcraft_doc::IDENTITY }, |(_, kept)| kept)
}

/// [`match_saved_picks`] with the saved picks `shown` through `m`: the pairs within rounding,
/// nearest first, each pick in one pair. Picks at the very same point are matched together, in
/// order: a point picked thousands of times costs what one does.
///
/// Two points that are each other's nearest are a pair whatever becomes of the rest. They are found by
/// going from a point to its nearest, from there to that one's nearest and so on, each time to a
/// nearer pair, until one leads back. A pair taken leaves the way to it standing, so the searches are
/// as many as the points, however many of them are near one another.
fn nearest_picks(given: &[Vec3], saved: &[Vec3], shown: &[Vec3], m: &Mat) -> Vec<Option<usize>> {
    let placed = Vec3::new(m[3][0], m[3][1], m[3][2]).len();
    let (given_points, mut given_left) = picks_by_point(given);
    let (saved_points, mut saved_left) = picks_by_point(saved);
    // where each saved point is shown, and its reach
    let places: Vec<(Vec3, f64)> = saved_points
        .iter()
        .zip(&saved_left)
        .map(|(p, picks)| {
            let q = picks.front().and_then(|k| shown.get(*k)).copied().unwrap_or(*p);
            (q, (64.0 * f64::EPSILON * (p.len() + q.len() + placed)).max(1e-9))
        })
        .collect();
    // both by x: a point is compared only with those near it along x (twice the reach, so that
    // rounding leaves out no pair from one side alone)
    let given_by_x = sorted_by_x(given_points.iter().map(|p| p.x));
    let saved_by_x = sorted_by_x(places.iter().map(|(q, _)| q.x));
    let window = 2.0 * places.iter().map(|(_, reach)| *reach).fold(0.0, f64::max);
    // Given point `j` and saved point `i` as a pair, the nearest first. Distances are not negative,
    // so their bits sort as they do.
    let pair = |j: usize, i: usize| -> Option<(u64, usize, usize)> {
        let (p, (q, reach)) = (given_points.get(j)?, places.get(i)?);
        Some(q.dist(*p)).filter(|d| d <= reach).map(|d| (d.to_bits(), j, i))
    };
    let mut from = vec![None; given.len()];
    for start in 0..given_points.len() {
        // a given point, its nearest saved one, that one's nearest given one, …
        let mut way = vec![start];
        while let Some(&end) = way.last() {
            let from_given = way.len() % 2 == 1;
            let (here, there, there_by_x) =
                if from_given { (&given_left, &saved_left, &saved_by_x) } else { (&saved_left, &given_left, &given_by_x) };
            let left = |picks: &[VecDeque<usize>], k: usize| picks.get(k).is_some_and(|picks| !picks.is_empty());
            let x = if from_given { given_points.get(end).map(|p| p.x) } else { places.get(end).map(|(q, _)| q.x) };
            let nearest = x.filter(|_| left(here, end)).and_then(|x| {
                let first = there_by_x.partition_point(|(there, _)| *there < x - window);
                let near = there_by_x.iter().skip(first).take_while(|(there, _)| *there <= x + window).map(|(_, k)| *k);
                near.filter(|k| left(there, *k)).filter_map(|k| if from_given { pair(end, k) } else { pair(k, end) }).min()
            });
            // only where it starts: any further point has the one before it
            let Some((_, j, i)) = nearest else { break };
            let next = if from_given { i } else { j };
            if way.len().checked_sub(2).and_then(|before| way.get(before)) != Some(&next) {
                way.push(next);
                continue;
            }
            way.truncate(way.len() - 2);
            if let (Some(new), Some(old)) = (given_left.get_mut(j), saved_left.get_mut(i)) {
                while let (Some(&a), Some(&b)) = (new.front(), old.front()) {
                    if let Some(slot) = from.get_mut(a) {
                        *slot = Some(b);
                    }
                    new.pop_front();
                    old.pop_front();
                }
            }
            // picks left over once that saved point's are taken go to the next nearest
            if way.is_empty() {
                way.push(start);
            }
        }
    }
    from
}

/// Each of `xs` with its place among them, sorted by x.
fn sorted_by_x(xs: impl Iterator<Item = f64>) -> Vec<(f64, usize)> {
    let mut sorted: Vec<_> = xs.enumerate().map(|(k, x)| (x, k)).collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    sorted
}

/// The points of `picks`, each once, in the order they first come, and the picks at each.
fn picks_by_point(picks: &[Vec3]) -> (Vec<Vec3>, Vec<VecDeque<usize>>) {
    let mut seen: BTreeMap<[u64; 3], usize> = BTreeMap::new();
    let (mut points, mut at) = (Vec::new(), Vec::<VecDeque<usize>>::new());
    for (k, p) in picks.iter().enumerate() {
        let i = *seen.entry([p.x, p.y, p.z].map(f64::to_bits)).or_insert(points.len());
        match at.get_mut(i) {
            Some(here) => here.push_back(k),
            None => {
                points.push(*p);
                at.push(VecDeque::from([k]));
            }
        }
    }
    (points, at)
}

/// Whether world points `a` and `b` pick one face of `body` (any placement of it), or without a
/// body named, of a body both lie on. `world` is the placed model of `s`.
pub(crate) fn on_one_face(s: &Session, world: &solidcraft_doc::ModelState, body: Option<&str>, a: Vec3, b: Vec3) -> bool {
    let frames = s.body_frames();
    let picked = |wb: &solidcraft_doc::ModelBody| match body {
        Some(body) => wb.name == body || frames.iter().any(|(world, own, _)| *world == wb.name && own == body),
        None => body_distance(wb, a).is_some() && body_distance(wb, b).is_some(),
    };
    let face = |wb: &solidcraft_doc::ModelBody, p: Vec3| solidcraft_doc::appearance::one_face_at(wb, p).ok();
    world.bodies.iter().filter(|wb| picked(wb)).any(|wb| face(wb, a).is_some_and(|f| face(wb, b) == Some(f)))
}

/// The world placement of bodies (name → frame), with moves not captured yet.
struct Frames {
    /// Worked out on first use: most commands pick no body, and a large assembly's frames cost
    /// a walk of every body on every command.
    bodies: std::cell::OnceCell<crate::BodyFrames>,
    active: Mat,
    /// The frame of the sketch being edited (its component), else the active component's.
    sketch: Mat,
}

fn frames(s: &Session) -> Frames {
    let sketch_comp = s.active_sketch.and_then(|id| s.doc.feature(id)).map(|f| f.component).unwrap_or(s.active_component);
    let active = s.active_component_frame();
    let sketch = if sketch_comp == s.active_component { active } else { s.placed_document().component_transform(sketch_comp) };
    Frames { bodies: std::cell::OnceCell::new(), active, sketch }
}

impl Frames {
    /// World name, the component's own body name, and its frame, for every body.
    fn bodies(&self, s: &Session) -> &[(String, String, Mat)] {
        self.bodies.get_or_init(|| s.body_frames())
    }
}

/// The matrix that takes a point picked where the model is shown to where a construction made now
/// reads it (`None`: the same place). A construction's references are found where the design
/// places the bodies, without the moves not captured yet, and `component::to_active_frame` takes
/// its picks into the active component's frame as it is shown. So a pick on a body whose
/// placement is not captured, or on another component than the active one while the active one's
/// is not, goes from where that body is shown to where the design has it, read through the active
/// component's shown frame: `active shown * inverse(active designed) * body designed *
/// inverse(body shown)`. Nothing changes while no move is pending, nor for a pick on the active
/// component's own body (its shown and designed frames cancel).
pub(crate) fn pending_pick_frame(s: &Session, p: Vec3) -> Option<Mat> {
    if s.pending_moves.is_empty() {
        return None;
    }
    let world = s.world_state().ok()?;
    let f = frames(s);
    let mut placements = Vec::new();
    let (shown, _) = frame_at(s, &world, &f, p, None, Some(&mut placements))?;
    let name = placements.first()?;
    let designed = s.doc.body_frames_with_source(&s.model.state()).into_iter().find(|(world, ..)| world == name).map(|(.., m)| m)?;
    pending_frame_between(s, &f.active, &shown, &designed)
}

/// [`pending_pick_frame`] for a world point given in the air, on no body, or for a plane: it goes
/// with the sketch the feature extends or turns, whose component is `owner`. Evaluation places
/// that sketch through the lowest common ancestor of `owner` and the active component, which it
/// takes where it is shown, and reads `owner` within it where the design has it. So the point goes
/// `ancestor shown * owner designed within it * inverse(owner shown within it) * inverse(ancestor
/// shown)`. `None` for a sketch of the active component and while no move is pending.
fn pending_component_frame(s: &Session, owner: u64) -> Option<Mat> {
    if s.pending_moves.is_empty() || owner == s.active_component {
        return None;
    }
    let placed = s.placed_document();
    let lca = placed.common_ancestor(s.active_component, owner);
    let ancestor = if lca == s.active_component { s.active_component_frame() } else { crate::cmd::active_ancestor_frame(s, &placed, lca) };
    let shown = placed.component_transform_in(owner, lca);
    let designed = s.doc.component_transform_in(owner, lca);
    let mul = solidcraft_doc::mat_mul;
    let m = mul(&mul(&mul(&ancestor, &designed), &mat_inverse(&shown)?), &mat_inverse(&ancestor)?);
    (!is_identity(&m)).then_some(m)
}

/// Whether an extrude, a revolve or a sweep with `params` takes a body face, or edges round one
/// (`surface.sweep`), as its profile. It captures the positions of the face's part before it reads
/// the points it runs to or from, or its path, so those stay where they are shown.
fn face_profile(params: &Map<String, Value>) -> bool {
    ["face", "faces", "profile_edges"].iter().any(|k| params.get(*k).is_some_and(|v| !v.is_null()))
}

/// The component of the sketch an extrude or a revolve with `params` takes its profile from, by
/// the constructor's own rule ([`crate::cmd::feature_sketch`]: the one named, else the active,
/// the just finished or the last one). `None` when the profile is a face.
fn sketch_component(s: &Session, params: &Map<String, Value>) -> Option<u64> {
    if face_profile(params) {
        return None;
    }
    let sketch = crate::cmd::feature_sketch(s, &Value::Object(params.clone()), "").ok()?;
    s.doc.feature(sketch).map(|f| f.component)
}

/// World names of the bodies whose pending moves a face-profile extrude, revolve or sweep captures
/// before reading its Object points or its path (the face body's occurrence path and the active author path), or
/// `None` when the profile is not a face. A point on another body whose move stays pending still
/// goes through [`pending_pick_frame`].
fn face_captured_bodies(
    s: &Session,
    world: &solidcraft_doc::ModelState,
    f: &Frames,
    params: &Map<String, Value>,
) -> Option<std::collections::BTreeSet<String>> {
    if !face_profile(params) {
        return None;
    }
    if s.pending_moves.is_empty() {
        return Some(std::collections::BTreeSet::new());
    }
    let placed = s.placed_document();
    let records = placed.body_frames_with_source(&s.model.state());
    let author_path = s.active_occurrence_path.clone().unwrap_or_else(|| placed.first_path(s.active_component));
    let mut captured: std::collections::BTreeSet<u64> = author_path.into_iter().collect();
    let face_point = params
        .get("face")
        .and_then(crate::params::vec3)
        .or_else(|| ["faces", "profile_edges"].iter().find_map(|k| params.get(*k)?.as_array()?.first().and_then(crate::params::vec3)));
    let face_body = ["face_body", "profile_body"].iter().find_map(|k| params.get(*k)?.as_str());
    if let Some(p) = face_point {
        let mut shown = Vec::new();
        frame_at(s, world, f, p, face_body, Some(&mut shown));
        for name in shown {
            if let Some((_, _, _, path, _)) = records.iter().find(|(world, ..)| world == &name) {
                captured.extend(path.iter().copied());
            }
        }
    } else if let Some(body) = face_body
        && let Some((_, _, _, path, _)) = records.iter().find(|(world, own, ..)| world.as_str() == body || own.as_str() == body)
    {
        captured.extend(path.iter().copied());
    }
    Some(
        records
            .into_iter()
            .filter(|(_, _, _, path, _)| path.iter().filter(|id| s.pending_moves.contains_key(id)).all(|id| captured.contains(id)))
            .map(|(world, ..)| world)
            .collect(),
    )
}

/// `active shown * inverse(active designed) * designed * inverse(shown)`, `None` for the identity.
fn pending_frame_between(s: &Session, active_shown: &Mat, shown: &Mat, designed: &Mat) -> Option<Mat> {
    let active_designed = if s.active_component == 0 { solidcraft_doc::IDENTITY } else { s.doc.path_placement(&s.active_path())?.1 };
    let mul = solidcraft_doc::mat_mul;
    let m = mul(&mul(&mul(active_shown, &mat_inverse(&active_designed)?), designed), &mat_inverse(shown)?);
    (!is_identity(&m)).then_some(m)
}

/// Does world geometry or its instance naming differ from source components?
pub fn placed(s: &Session) -> bool {
    let mut components = std::collections::BTreeSet::new();
    !s.pending_moves.is_empty()
        || !s.doc.body_offsets.is_empty()
        || s.doc.occurrences.iter().any(|o| !is_identity(&o.transform) || !components.insert(o.component))
}

/// A point written `{x, y, z}` as the array `[x, y, z]`; None for anything else.
fn xyz_array(v: &Value) -> Option<Value> {
    let o = v.as_object()?;
    Some(Value::Array(vec![o.get("x")?.clone(), o.get("y")?.clone(), o.get("z")?.clone()]))
}

fn vec3(v: &Value) -> Option<Vec3> {
    let a = v.as_array()?;
    if a.len() != 3 {
        return None;
    }
    let c = |i: usize| a.get(i).and_then(Value::as_f64).filter(|x| x.is_finite());
    Some(Vec3::new(c(0)?, c(1)?, c(2)?))
}

/// The world axis an `axis` parameter names, and its direction: X, Y or Z, or
/// `{type: world, axis: X|Y|Z}` as `timeline.inspect` prints it.
pub(crate) fn named_world_axis(v: &Value) -> Option<(&'static str, Vec3)> {
    let name = if v.get("type").and_then(Value::as_str) == Some("world") { v.get("axis")? } else { v };
    match name.as_str()? {
        "X" => Some(("X", Vec3::X)),
        "Y" => Some(("Y", Vec3::Y)),
        "Z" => Some(("Z", Vec3::Z)),
        _ => None,
    }
}

fn pt(p: Vec3) -> Value {
    serde_json::json!([p.x, p.y, p.z])
}

/// A coordinate less a length, each a number or an expression: a number when both are, else an
/// expression that keeps following their parameters. A size that defines a parameter (`l = 20`)
/// takes its value, as the parameter doesn't exist while the command runs; the second text names
/// the parameter instead, for [`name_box_corner`] once it exists.
fn minus(a: &Value, b: &Value) -> Option<(Value, Option<String>)> {
    if let (Some(x), Some(y)) = (a.as_f64(), b.as_f64()) {
        return serde_json::Number::from_f64(x - y).map(|n| (Value::Number(n), None));
    }
    let text = |v: &Value| match v {
        Value::Number(n) => crate::params::number_text(n),
        Value::String(t) => Some(solidcraft_doc::expr::without_formula_marker(t).trim().to_string()),
        _ => None,
    };
    let a = text(a)?;
    let Some((name, rhs)) = b.as_str().and_then(solidcraft_doc::expr::definition) else {
        return Some((Value::String(format!("({a}) - ({})", text(b)?)), None));
    };
    Some((Value::String(format!("({a}) - ({})", rhs.trim())), Some(format!("({a}) - ({})", name.trim()))))
}

/// After a new box's definitions are stored (`Document::define_inline`), its corner names the
/// parameters its sizes defined where `Mapper::world_box` shifted it by them, so the corner
/// follows a later change of the parameter (#22426). The box is the newest one, and a coordinate
/// is renamed only while it is still the text the command was given.
pub(crate) fn name_box_corner(doc: &mut solidcraft_doc::Document) {
    let names = BOX_NAMES.with(|n| std::mem::take(&mut *n.borrow_mut()));
    if names.is_empty() {
        return;
    }
    let newest = doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).map(|f| f.id).max();
    let Some(solidcraft_doc::FeatureKind::Box { corner, .. }) = newest.and_then(|id| doc.feature_mut(id)).map(|f| &mut f.kind) else {
        return;
    };
    for (i, given, named) in names {
        if let Some(e) = corner.get_mut(i)
            && e.as_str() == given
        {
            *e = solidcraft_doc::Expr::new(named);
        }
    }
}

/// The frame of the body a world point lies on (the nearest), or of the named body, with the
/// bodies whose faces meet there: the first is the body under the point, and more than one
/// means the pick is ambiguous. `shown`, when asked for, takes the same bodies by the names the
/// world gives their placements (`Arm (hinge:2)`): a body placed twice is one body, and two
/// placements.
fn frame_at(
    s: &Session,
    world: &solidcraft_doc::ModelState,
    f: &Frames,
    p: Vec3,
    body: Option<&str>,
    shown: Option<&mut Vec<String>>,
) -> Option<(Mat, Vec<String>)> {
    if let Some(b) = body
        && let Some((name, own, m)) = f.bodies(s).iter().find(|(w, _, _)| w == b)
    {
        if let Some(shown) = shown {
            shown.push(name.clone());
        }
        return Some((*m, vec![own.clone()]));
    }
    let mut best: Option<(f64, Mat, Vec<String>)> = None;
    // The placements as near the point as the nearest one, kept when `shown` asks for them.
    let mut placements: Vec<String> = Vec::new();
    for wb in &world.bodies {
        let Some((_, own, m)) = f.bodies(s).iter().find(|(w, _, _)| *w == wb.name) else { continue };
        let Some(d) = body_distance(wb, p) else { continue };
        // Bodies whose faces are as near the point as the nearest one meet there: two of them
        // make the pick ambiguous. The same body placed twice is one body, not a tie.
        let as_near = best.as_ref().is_some_and(|(bd, _, _)| (d - *bd).abs() <= 1e-8);
        if as_near {
            if shown.is_some() {
                placements.push(wb.name.clone());
            }
            if let Some((_, _, names)) = &mut best
                && !names.contains(own)
            {
                names.push(own.clone());
            }
        } else if best.as_ref().is_none_or(|(bd, _, _)| d < *bd) {
            if shown.is_some() {
                placements = vec![wb.name.clone()];
            }
            best = Some((d, *m, vec![own.clone()]));
        }
    }
    if let Some(shown) = shown {
        *shown = placements;
    }
    best.map(|(_, m, names)| (m, names))
}

/// How far `p` is from the faces of `b`, when it lies on them: within a thousandth of the body's
/// size (at least 1 µm). A B-rep body's distance is to its exact trimmed faces, never to its
/// display mesh; a mesh body has no exact faces, so its nearest facet answers. `None` when the
/// point is further, outside the body's box grown by that much, or not finite.
fn body_distance(b: &solidcraft_doc::ModelBody, p: Vec3) -> Option<f64> {
    if !p.is_finite() {
        return None;
    }
    let bb = b.body.exact_bounds().ok()?;
    let tol = (bb.diagonal() * 1e-3).max(1e-3);
    if p.x < bb.min.x - tol || p.y < bb.min.y - tol || p.z < bb.min.z - tol || p.x > bb.max.x + tol || p.y > bb.max.y + tol || p.z > bb.max.z + tol {
        return None;
    }
    let d = if b.body.is_mesh() { crate::cmd::nearest_facet(b, p)?.1 } else { b.body.face_and_dist_at(p, tol)?.0 };
    (d <= tol).then_some(d)
}

struct Mapper<'a> {
    /// The session the body frames are read from (only when a pick needs them).
    s: &'a Session,
    /// The placed model the picks are on.
    world: &'a solidcraft_doc::ModelState,
    f: Frames,
    /// The frame of the command's first pick (its directions turn with it).
    first: Option<Mat>,
    changed: bool,
    /// Picks go into the sketch's frame (`Here`), not the frame of the body under them.
    here: bool,
    /// For an extrude or a revolve whose sketch is in a part with moves not captured: where a
    /// point in the air or a plane goes from where the part is shown to where the design has it.
    design: Option<Mat>,
    /// For a face-profile extrude or revolve: the bodies whose pending moves its capture clears,
    /// whose Object points stay where shown. `None` for every other command.
    face_captured_bodies: Option<std::collections::BTreeSet<String>>,
}

impl Mapper<'_> {
    /// A picked world point as the command is to see it: in the frame of the body under it (the
    /// body named, when one is; the active component's frame when none is there), or in the
    /// sketch's frame for `Here`. `None` when `v` is not a point or stays as it is.
    fn pick(&mut self, v: &Value, body: Option<&str>) -> Option<Value> {
        // `[x, y, z]` or `{x, y, z}`: a direction given with it then turns with the picked body.
        // `{point: [x, y, z]}` (a thread face) maps that inner point and keeps sibling keys.
        // A value that is already a point is not unwrapped again.
        let Some(p) = crate::params::vec3(v) else {
            let point = v.get("point").filter(|point| crate::params::vec3(point).is_some())?;
            let mapped = self.pick(point, body)?;
            let mut object = v.as_object()?.clone();
            object.insert("point".into(), mapped);
            // A body named with the point is the component's own name for it, as in `picks`.
            if let Some(own) = v.get("body").and_then(Value::as_str).and_then(|b| self.own_name(b)) {
                object.insert("body".into(), Value::String(own));
            }
            return Some(Value::Object(object));
        };
        let under = if self.here { None } else { frame_at(self.s, self.world, &self.f, p, body, None) };
        let m = if self.here { self.f.sketch } else { under.as_ref().map(|(m, _)| *m).unwrap_or(self.f.active) };
        self.first.get_or_insert(m);
        let out = self.local_point(&m, p);
        // The command sees the pick in the frame of the body under it. Remember where it was
        // picked and the bodies whose faces meet there, so a face of that body is found and a
        // body that only shares its place in the model does not make the pick ambiguous (#419).
        if !self.here {
            remember(out.as_ref().and_then(vec3).unwrap_or(p), p, under.map(|(_, names)| names).unwrap_or_default(), m);
        }
        out
    }

    fn local_point(&mut self, m: &Mat, p: Vec3) -> Option<Value> {
        if is_identity(m) {
            return None;
        }
        let inv = mat_inverse(m)?;
        self.changed = true;
        Some(pt(apply_point(&inv, p)))
    }

    /// A point on a body whose pending move a face-profile capture clears stays where it is shown.
    fn on_face_captured_body(&self, p: Vec3) -> bool {
        let Some(captured) = &self.face_captured_bodies else { return false };
        let mut placements = Vec::new();
        frame_at(self.s, self.world, &self.f, p, None, Some(&mut placements));
        !placements.is_empty() && placements.iter().all(|name| captured.contains(name))
    }

    /// [`K::Object`]: a point on a body goes to where the design has it, then as [`Self::make`].
    /// For a face profile, a point on a body its capture clears stays where it is shown.
    fn object_point(&mut self, v: &Value, face: bool) -> Option<Value> {
        let xyz = xyz_array(v);
        let at = vec3(xyz.as_ref().unwrap_or(v));
        if face && at.is_some_and(|p| self.on_face_captured_body(p)) {
            return self.make(v);
        }
        let Some((p, m)) = at.and_then(|p| Some((p, pending_pick_frame(self.s, p)?))) else { return self.make(v) };
        let q = pt(apply_point(&m, p));
        self.changed = true;
        Some(self.make_in(&q, false).unwrap_or(q))
    }

    fn make(&mut self, v: &Value) -> Option<Value> {
        self.make_in(v, true)
    }

    /// [`Self::make`]; `design` false leaves a point in the air where it is, for one already
    /// taken to where the design has the part.
    fn make_in(&mut self, v: &Value, design: bool) -> Option<Value> {
        // A plane an extrude or revolve ends on, given as a plane object (`{plane: {origin,
        // normal}}`, #8527): the plane into the active component's frame, as a new sketch's plane
        // goes. A plane name stays: the command reads it in the active component.
        if let Some(plane) = v.get("plane").filter(|p| p.is_object()) {
            let moved = self.design_plane(plane);
            let mapped = self.active_plane(moved.as_ref().unwrap_or(plane)).or_else(|| moved.clone())?;
            let mut out = v.as_object()?.clone();
            out.insert("plane".into(), mapped);
            return Some(Value::Object(out));
        }
        let m = self.f.active;
        // A point written `{x, y, z}` (as `point_param` reads it) maps like `[x, y, z]`.
        let xyz = xyz_array(v);
        let v = xyz.as_ref().unwrap_or(v);
        let Some(p) = vec3(v) else { return self.map_expr(&m, v, map_point_expr) };
        // A point in the air goes where the design has the sketch's part, as a plane does.
        if let Some(design) = self.design.filter(|_| design)
            && frame_at(self.s, self.world, &self.f, p, None, None).is_none()
        {
            self.changed = true;
            return Some(pt(apply_point(&mat_inverse(&m)?, apply_point(&design, p))));
        }
        self.local_point(&m, p)
    }

    /// [`K::PendingPicks`]: each point of a list. A point on a body that the capture of a face
    /// profile clears stays where it is shown.
    fn pending_points(&mut self, v: &Value) -> Option<Value> {
        let mut any = false;
        let moved: Vec<Value> = v
            .as_array()?
            .iter()
            .map(|x| {
                match crate::params::vec3(x).filter(|p| !self.on_face_captured_body(*p)).and_then(|p| Some((p, pending_pick_frame(self.s, p)?))) {
                    Some((p, m)) => {
                        any = true;
                        pt(apply_point(&m, p))
                    }
                    None => x.clone(),
                }
            })
            .collect();
        any.then(|| {
            self.changed = true;
            Value::Array(moved)
        })
    }

    /// [`K::PendingFaces`]: the points of `faces`, which a saved orientation has one level down.
    fn pending_faces(&mut self, v: &Value) -> Option<Value> {
        let faces = v.get("faces")?;
        let moved = if faces.is_object() { self.pending_faces(faces)? } else { self.pending_points(faces)? };
        let mut out = v.as_object()?.clone();
        out.insert("faces".into(), moved);
        Some(Value::Object(out))
    }

    /// A plane object an extrude or a revolve ends on, where the design has the sketch's part
    /// ([`Mapper::design`]); `None` when it stays or is a plane of a face.
    fn design_plane(&mut self, plane: &Value) -> Option<Value> {
        let design = self.design?;
        let o = plane.as_object()?;
        if o.contains_key("face") {
            return None;
        }
        let mut out = o.clone();
        // A plane without an origin passes through the world's, which the design has elsewhere.
        let origin = o.get("origin").cloned().unwrap_or_else(|| pt(Vec3::ZERO));
        if let Some(origin) = self.designed_point(&origin) {
            out.insert("origin".into(), origin);
        }
        for k in ["normal", "x_dir", "y_dir"] {
            if let Some(d) = o.get(k).and_then(crate::params::vec3) {
                out.insert(k.into(), pt(apply_vector(&design, d)));
            }
        }
        self.changed = true;
        Some(Value::Object(out))
    }

    /// A point in any form a plane's or an axis' origin takes (`[x, y, z]` or `{x, y, z}`, of
    /// numbers or length expressions, which stay expressions), through [`Mapper::design`];
    /// `None` when there is nothing to do or it is not a point.
    fn designed_point(&mut self, v: &Value) -> Option<Value> {
        let design = self.design?;
        let xyz = xyz_array(v);
        let v = xyz.as_ref().unwrap_or(v);
        let Some(p) = vec3(v) else { return self.map_expr(&mat_inverse(&design)?, v, map_point_expr) };
        self.changed = true;
        Some(pt(apply_point(&design, p)))
    }

    /// [`K::SheetPoints`]: one point, or each point of a list.
    fn sheet_points(&mut self, v: &Value, body: Option<&str>) -> Option<Value> {
        match v.as_array() {
            Some(items) if items.iter().any(|x| x.is_array() || x.is_object()) => {
                Some(Value::Array(items.iter().map(|x| self.sheet_point(x, body).unwrap_or_else(|| x.clone())).collect()))
            }
            _ => self.sheet_point(v, body),
        }
    }

    /// A point on a sheet where it is shown, in the active component's frame as the design places
    /// the sheet's component (see [`K::SheetPoints`]). Off every body: into the active component's
    /// frame, as `Make`.
    fn sheet_point(&mut self, v: &Value, body: Option<&str>) -> Option<Value> {
        let p = crate::params::vec3(v)?;
        let Some((shown, names)) = frame_at(self.s, self.world, &self.f, p, body, None) else { return self.make(v) };
        let state = self.s.model.state();
        let Some(component) = names.first().and_then(|n| state.body(n)).map(|b| self.s.doc.model_body_component(b)) else {
            return self.make(v);
        };
        let doc = &self.s.doc;
        let into_active = mat_inverse(&doc.component_transform(self.s.active_component))?;
        let m = solidcraft_doc::mat_mul(&solidcraft_doc::mat_mul(&into_active, &doc.component_transform(component)), &mat_inverse(&shown)?);
        if is_identity(&m) {
            return None;
        }
        self.changed = true;
        Some(pt(apply_point(&m, p)))
    }

    /// A point (`[x, y, z]`, `{x, y, z}` or `{point}`), or each point of a list, into `frame`. A
    /// face given by name stays as it is.
    fn points_in(&mut self, frame: &Mat, v: &Value) -> Option<Value> {
        if let Some(p) = crate::params::vec3(v) {
            return self.local_point(frame, p);
        }
        match v {
            Value::Array(items) => Some(Value::Array(items.iter().map(|x| self.points_in(frame, x).unwrap_or_else(|| x.clone())).collect())),
            Value::Object(o) => {
                let point = self.local_point(frame, o.get("point").and_then(crate::params::vec3)?)?;
                let mut out = o.clone();
                out.insert("point".into(), point);
                Some(Value::Object(out))
            }
            _ => None,
        }
    }

    /// [`K::ActiveDir`]: a direction turned with the active component's frame.
    fn active_dir(&mut self, v: &Value) -> Option<Value> {
        let frame = self.f.active;
        self.local_dir(&frame, v)
    }

    /// [`K::ActiveTool`]: a trim's tool face or curves, read in the active component's frame.
    fn active_tool(&mut self, v: &Value) -> Option<Value> {
        let o = v.as_object()?;
        let frame = self.f.active;
        let mut out = o.clone();
        let mut changed = false;
        if let Some(mapped) = o.get("point").and_then(crate::params::vec3).and_then(|p| self.local_point(&frame, p)) {
            out.insert("point".into(), mapped);
            changed = true;
        }
        if let Some(turned) = o.get("direction").filter(|d| d.is_array() || d.is_object()).and_then(|d| self.local_dir(&frame, d)) {
            out.insert("direction".into(), turned);
            changed = true;
        }
        changed.then_some(Value::Object(out))
    }

    /// A new box, given along the world axes (its corner or centre, its length along X, width
    /// along Y and height along Z), into the active component's frame (#22426). A frame turned by
    /// quarter turns lays each world axis along one of the component's axes: the sizes go to the
    /// axes they lie along, and the corner becomes the box's lowest corner in the component.
    /// False (the corner or centre is then mapped as a point, the sizes stay along the component's
    /// own axes) when the frame turns otherwise, as a box can't lie askew in its component, or
    /// when no corner or centre is given: the box then sits at the component's origin, along its
    /// axes.
    fn world_box(&mut self, obj: &Map<String, Value>, out: &mut Map<String, Value>) -> bool {
        const SIZES: [&str; 3] = ["length", "width", "height"];
        let frame = self.f.active;
        if is_identity(&frame) {
            return false;
        }
        let Some(inv) = mat_inverse(&frame) else { return false };
        // For each of the component's axes, the world axis it lies along and whether it points
        // the other way.
        let mut along = [(0_usize, false); 3];
        for (row, slot) in along.iter_mut().enumerate() {
            let mut found = None;
            for col in 0..3 {
                let c = inv.get(col).and_then(|column| column.get(row)).copied().unwrap_or(0.0);
                if (c.abs() - 1.0).abs() <= 1e-9 && found.is_none() {
                    found = Some((col, c < 0.0));
                } else if c.abs() > 1e-9 {
                    return false;
                }
            }
            let Some(axis) = found else { return false };
            *slot = axis;
        }
        if along[0].0 == along[1].0 || along[1].0 == along[2].0 || along[0].0 == along[2].0 {
            return false;
        }
        let size = |k: &str| obj.get(k).filter(|v| v.is_number() || v.is_string()).cloned();
        let Some(sizes) = SIZES.iter().map(|k| size(k)).collect::<Option<Vec<Value>>>() else { return false };
        let (key, given) = match (obj.get("corner"), obj.get("center")) {
            (Some(c), _) => ("corner", c),
            (None, Some(c)) => ("center", c),
            (None, None) => return false,
        };
        let Some(Value::Array(mut point)) = self.make(given) else { return false };
        for (i, (world, reversed)) in along.iter().enumerate() {
            let Some(s) = sizes.get(*world) else { return false };
            // The corner is the lowest one: along an axis that points the other way, the box
            // reaches back from the mapped corner by its size there.
            if key == "corner" && *reversed {
                let Some(c) = point.get_mut(i) else { return false };
                let Some((lowest, named)) = minus(c, s) else { return false };
                if let (Some(named), Some(given)) = (named, lowest.as_str()) {
                    let given = given.to_string();
                    BOX_NAMES.with(|n| n.borrow_mut().push((i, given, named)));
                }
                *c = lowest;
            }
            if let Some(k) = SIZES.get(i) {
                out.insert((*k).to_string(), s.clone());
            }
        }
        // A centre given beside the corner goes into the component with it, so the command
        // compares the two in one frame.
        if key == "corner"
            && let Some(centre) = obj.get("center")
            && let Some(centre) = self.make(centre)
        {
            out.insert("center".to_string(), centre);
        }
        out.insert(key.to_string(), Value::Array(point));
        true
    }

    /// Coordinates such as `["w / 2", 0, 0]`, mapped without evaluating their expressions.
    fn map_expr(&mut self, m: &Mat, v: &Value, map: fn(&Mat, &mut solidcraft_doc::PointExpr)) -> Option<Value> {
        let a = v.as_array().filter(|a| a.len() == 3)?;
        let c = |i: usize| match a.get(i)? {
            Value::Number(n) => n.as_f64().filter(|x| x.is_finite()).map(|x| solidcraft_doc::Expr::new(format!("{x}"))),
            Value::String(e) => Some(solidcraft_doc::Expr::new(e.as_str())),
            _ => None,
        };
        let mut p = [c(0)?, c(1)?, c(2)?];
        if is_identity(m) {
            return None;
        }
        let inv = mat_inverse(m)?;
        map(&inv, &mut p);
        self.changed = true;
        Some(serde_json::json!(p))
    }

    fn dir(&mut self, v: &Value) -> Option<Value> {
        // `[x, y, z]` or `{x, y, z}`, or X|Y|Z, as commands read a direction.
        let d = crate::params::vec3(v).or_else(|| match v.as_str().map(str::trim).map(str::to_ascii_uppercase).as_deref() {
            Some("X") => Some(Vec3::X),
            Some("Y") => Some(Vec3::Y),
            Some("Z") => Some(Vec3::Z),
            _ => None,
        })?;
        let m = self.first.unwrap_or(self.f.active);
        if is_identity(&m) {
            return None;
        }
        let inv = mat_inverse(&m)?;
        self.changed = true;
        Some(pt(apply_vector(&inv, d)))
    }

    /// A list of picks (points, or objects holding one).
    fn picks(&mut self, v: &Value, body: Option<&str>) -> Option<Value> {
        match v {
            Value::Array(a) if vec3(v).is_some() && a.iter().all(Value::is_number) => self.pick(v, body),
            Value::Array(a) => {
                let out: Vec<Value> = a.iter().map(|x| self.picks(x, body).unwrap_or_else(|| x.clone())).collect();
                Some(Value::Array(out))
            }
            // A point written `{x, y, z}` among the picks, as one written `[x, y, z]`.
            Value::Object(o) if ["x", "y", "z"].iter().all(|k| o.contains_key(*k)) => self.pick(v, body),
            Value::Object(o) => {
                let b = o.get("body").and_then(Value::as_str).map(str::to_string);
                let mut m = o.clone();
                for k in ["point", "face", "edge", "vertex", "at", "circle"] {
                    if let Some(x) = o.get(k)
                        && let Some(y) = self.pick(x, b.as_deref().or(body))
                    {
                        m.insert(k.into(), y);
                    }
                }
                // A sketch's view of the model holds a further placement by the name the world
                // gives it (`with_placed_copies`), so that name stays (#9957).
                if let Some(bn) = &b
                    && !self.here
                    && let Some(own) = self.own_name(bn)
                {
                    m.insert("body".into(), Value::String(own));
                }
                Some(Value::Object(m))
            }
            _ => None,
        }
    }

    /// [`K::ToolFace`]: `{body, point}`, the point into the frame of the faces the command splits
    /// (their first pick's, else the body it names), the body by its own name. With neither (faces
    /// given by name alone) the point stays as given, so a tool moved from where it was made is
    /// not found there, as before picks were mapped.
    fn tool_face(&mut self, v: &Value, body: Option<&str>) -> Option<Value> {
        let o = v.as_object()?;
        let tool = o.get("body").and_then(Value::as_str);
        let mut out = o.clone();
        if let (Some(at), Some(frame)) = (o.get("point").and_then(crate::params::vec3), self.limit_frame(body)) {
            if !is_identity(&frame) && mat_inverse(&frame).is_none() {
                refuse("a component placement cannot be inverted, so the tool point cannot be mapped into its frame");
                return None;
            }
            if let Some(mapped) = self.local_point(&frame, at) {
                out.insert("point".into(), mapped);
            }
        }
        if let Some(own) = tool.and_then(|b| self.own_name(b)) {
            out.insert("body".into(), Value::String(own));
        }
        Some(Value::Object(out))
    }

    /// The frame a limit point or plane goes into: that of the command's first pick, else of the
    /// body the command names.
    fn limit_frame(&mut self, body: Option<&str>) -> Option<Mat> {
        if self.first.is_none() {
            let m = body.and_then(|b| self.f.bodies(self.s).iter().find(|(w, own, _)| w == b || own == b).map(|(.., m)| *m));
            self.first = m;
        }
        self.first
    }

    /// A direction in `frame`'s local axes.
    fn local_dir(&mut self, frame: &Mat, v: &Value) -> Option<Value> {
        let d = crate::params::vec3(v)?;
        if is_identity(frame) {
            return None;
        }
        let Some(inv) = mat_inverse(frame) else {
            refuse("a component placement cannot be inverted, so a direction cannot be mapped into its frame");
            return None;
        };
        self.changed = true;
        Some(pt(apply_vector(&inv, d)))
    }

    /// A point of a limit (see [`K::Plane`]): `[x, y, z]`, `{x, y, z}`, `{point}`, or coordinates
    /// that are length expressions.
    fn limit_point(&mut self, v: &Value, frame: Option<Mat>, body: Option<&str>) -> Option<Value> {
        if let Some(p) = crate::params::vec3(v) {
            return match frame {
                Some(m) => self.local_point(&m, p),
                None => self.pick(v, body),
            };
        }
        if let Some(inner) = v.get("point").filter(|inner| inner.is_array() || inner.is_object()) {
            let mapped = self.limit_point(inner, frame, body)?;
            let mut object = v.as_object()?.clone();
            object.insert("point".into(), mapped);
            return Some(Value::Object(object));
        }
        self.map_expr(&frame.unwrap_or(self.f.active), v, map_point_expr)
    }

    /// A plane given by name, in the frame it is read in: a construction plane in its own
    /// component's frame, an origin plane in the active component's. Where that is not the
    /// frame of the command's bodies, the plane goes in as an explicit plane in that frame.
    fn named_plane(&mut self, v: &Value, frame: Option<Mat>) -> Option<Value> {
        let name = match v {
            Value::String(n) => n.trim().to_string(),
            Value::Number(n) => n.to_string(),
            _ => return None,
        };
        let target = frame.unwrap_or(self.f.active);
        let alike = |a: &Mat, b: &Mat| a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() <= 1e-9);
        // The plane the command reads by this name (`plane_param`): the active component's own
        // first (#11258), never the first plane of that name in the timeline. A name several
        // planes share is left for the command to refuse.
        let is_plane = |f: &solidcraft_doc::Feature| matches!(f.kind, solidcraft_doc::FeatureKind::ConstructionPlane { .. });
        let named = match self.s.doc.find_one_feature_in(&name, Some(self.s.active_component), is_plane) {
            Ok(Some(f)) => Some(f),
            Ok(None) => self.s.doc.find_feature(&name),
            Err(_) => return None,
        };
        let (source, plane) = match named {
            Some(f) if is_plane(f) => {
                let source =
                    if f.component == self.s.active_component { self.f.active } else { self.s.placed_document().component_transform(f.component) };
                if alike(&source, &target) {
                    return None;
                }
                let state = self.s.model.state();
                let found = state.construct.iter().find(|c| c.feature == f.id).and_then(|c| match &c.geom {
                    solidcraft_doc::construct::ConstructGeom::Plane(p) => Some(*p),
                    _ => None,
                });
                match found {
                    Some(p) => (source, p),
                    None => {
                        refuse(format!(
                            "plane `{name}` is not built yet, so it cannot be mapped into the frame of a placed part; use an explicit {{origin, normal}} plane"
                        ));
                        return None;
                    }
                }
            }
            // Not a plane: the command refuses it.
            Some(_) => return None,
            None => match cad_values::Plane::named(&name) {
                Some(p) => {
                    if alike(&self.f.active, &target) {
                        return None;
                    }
                    (self.f.active, p)
                }
                None => {
                    // A component origin plane key (`o:N/origin/XY`) names a plane of that
                    // occurrence's component, placed by its occurrence: read from the root it is
                    // a world plane, so it is mapped into the frame of the command's bodies
                    // (for the part's own body that is the part's plane, at its local position).
                    let doc = self.s.placed_document();
                    let datum = solidcraft_doc::construct::DatumRef::parse_key(&name);
                    // A name of no plane at all is the command's to refuse, as on any part.
                    match solidcraft_doc::construct::resolve_datum(&doc, &datum?) {
                        Ok(solidcraft_doc::construct::ConstructGeom::Plane(p)) => (solidcraft_doc::IDENTITY, p),
                        Ok(_) => return None,
                        Err(_) => {
                            refuse(format!(
                                "plane `{name}` cannot be mapped into the frame of a placed part; use an explicit {{origin, normal}} plane"
                            ));
                            return None;
                        }
                    }
                }
            },
        };
        let local = mat_inverse(&target).and_then(|inv| solidcraft_doc::map_plane(&inv, &solidcraft_doc::map_plane(&source, &plane)?));
        let Some(local) = local else {
            refuse(format!("plane `{name}` cannot be mapped into the frame of a placed part"));
            return None;
        };
        self.changed = true;
        Some(serde_json::json!({"origin": pt(local.origin), "x_dir": pt(local.x), "y_dir": pt(local.y)}))
    }

    /// A limit point or plane (see [`K::Plane`]).
    fn limit(&mut self, v: &Value, body: Option<&str>) -> Option<Value> {
        if self.here {
            return self.plane(v);
        }
        let frame = self.limit_frame(body);
        if frame.is_some_and(|m| !is_identity(&m) && mat_inverse(&m).is_none()) {
            refuse("a component placement cannot be inverted, so a limit point or plane cannot be mapped into its frame");
            return None;
        }
        if matches!(v, Value::String(_) | Value::Number(_)) {
            return self.named_plane(v, frame);
        }
        let is_plane = v.as_object().is_some_and(|o| ["face", "origin", "normal", "x_dir", "y_dir"].iter().any(|k| o.contains_key(*k)));
        if !is_plane {
            return self.limit_point(v, frame, body);
        }
        let o = v.as_object()?;
        let mut m = o.clone();
        if let Some(x) = o.get("face").and_then(|x| self.pick(x, None)) {
            m.insert("face".into(), x);
        }
        match (o.get("origin"), frame) {
            (Some(origin), _) => {
                if let Some(x) = self.limit_point(origin, frame, body) {
                    m.insert("origin".into(), x);
                }
            }
            // The command puts a plane without an origin through the world's origin.
            (None, Some(f)) if !o.contains_key("face") => {
                if let Some(x) = self.local_point(&f, Vec3::ZERO) {
                    m.insert("origin".into(), x);
                }
            }
            (None, _) => {}
        }
        for k in ["normal", "x_dir", "y_dir"] {
            let new = match (o.get(k), frame) {
                (Some(x), Some(f)) => self.local_dir(&f, x),
                (Some(x), None) => self.dir(x),
                _ => None,
            };
            if let Some(x) = new {
                m.insert(k.into(), x);
            }
        }
        Some(Value::Object(m))
    }

    /// [`K::UpTo`]: what a surface extension runs up to.
    fn up_to(&mut self, v: &Value, body: Option<&str>) -> Option<Value> {
        let o = match v {
            Value::String(word) if matches!(word.trim(), "bounds" | "each_other") => return None,
            // A plane the design names stays its name: a copy of where it is now would not follow it.
            Value::String(_) | Value::Number(_) => return None,
            Value::Object(o) if o.contains_key("body") => o,
            _ => return self.limit(v, body),
        };
        let target = o.get("body").and_then(Value::as_str)?.to_string();
        // The extension reads the target where it is shown from the sheet, through their
        // components' placements: a further placement of either (`Stop (Part:2)`) would be read
        // at its component's first one.
        let further = |m: &Self, name: &str| m.f.bodies(m.s).iter().any(|(world, own, _)| world == name && own != name);
        if further(self, &target) || body.is_some_and(|sheet| further(self, sheet)) {
            refuse(
                "a surface extends up to a body or face only between the first placements of their parts: pick the sheet and the target on those, or extend by a distance or up to a plane",
            );
            return None;
        }
        if o.get("point").is_some_and(|p| !p.is_null()) {
            // A pick on the target's face: into the target's frame, its name the component's own.
            return self.picks(v, Some(&target));
        }
        let own = self.own_name(&target)?;
        let mut out = o.clone();
        out.insert("body".into(), Value::String(own));
        Some(Value::Object(out))
    }

    fn plane(&mut self, v: &Value) -> Option<Value> {
        // A point where a plane may be given (a thread's `up_to`): a pick.
        // `{x, y, z}` is that point, as an array is. A plane (`{origin, normal}` or
        // `{origin, x_dir, y_dir}`) is not: `vec3` is none for it.
        if v.is_array() {
            return self.pick(v, None);
        }
        if crate::params::vec3(v).is_some() {
            return self.pick(v, None);
        }
        // A name, and among them a component origin key (`o:…/origin/XY`) in particular, passes
        // through untouched: the command's resolver applies the one order - a feature of the same
        // name first, then the datum - and saves the reference that follows what it names (#7313),
        // instead of the plane being frozen where it was picked.
        let o = v.as_object()?;
        let mut m = o.clone();
        if let Some(x) = o.get("face").and_then(|x| self.pick(x, None)) {
            m.insert("face".into(), x);
        }
        if let Some(x) = o.get("origin").and_then(|x| self.pick(x, None)) {
            m.insert("origin".into(), x);
        }
        for k in ["normal", "x_dir", "y_dir"] {
            if let Some(x) = o.get(k).and_then(|x| self.dir(x)) {
                m.insert(k.into(), x);
            }
        }
        Some(Value::Object(m))
    }

    /// A plane object into the active component's frame: its face pick, origin and directions
    /// all there, whatever frame the command's other picks are in.
    fn active_plane(&mut self, v: &Value) -> Option<Value> {
        let (sketch, first) = (self.f.sketch, self.first.take());
        self.f.sketch = self.f.active;
        self.here = true;
        // An origin written `{x, y, z}` with length expressions maps as `[x, y, z]` does.
        let normalized = v.get("origin").and_then(xyz_array).map(|origin| {
            let mut plane = v.clone();
            plane["origin"] = origin;
            plane
        });
        let v = normalized.as_ref().unwrap_or(v);
        let expressed = v.get("origin").and_then(Value::as_array).is_some_and(|a| a.iter().any(Value::is_string));
        let r = if expressed {
            // A sketch's plane has no normal; a plane a feature ends on may.
            let normal = v.get("normal").and_then(|n| self.dir(n));
            self.expressed_plane(v).map(|mut p| {
                if let (Some(n), Some(o)) = (normal, p.as_object_mut()) {
                    o.insert("normal".into(), n);
                }
                p
            })
        } else {
            self.plane(v)
        };
        self.here = false;
        (self.f.sketch, self.first) = (sketch, first);
        r
    }

    /// An explicit plane whose `origin` has length expressions: the origin (kept as expressions)
    /// and the directions in the active frame, none of them evaluated.
    fn expressed_plane(&mut self, v: &Value) -> Option<Value> {
        let o = v.as_object()?;
        let mut m = o.clone();
        if let Some(x) = o.get("origin").and_then(|x| self.make(x)) {
            m.insert("origin".into(), x);
        }
        for k in ["x_dir", "y_dir"] {
            if let Some(x) = o.get(k).and_then(|x| self.dir(x)) {
                m.insert(k.into(), x);
            }
        }
        Some(Value::Object(m))
    }

    /// The component's body name for a world (instance) body name.
    fn own_name(&mut self, world: &str) -> Option<String> {
        let own = self.f.bodies(self.s).iter().find(|(w, _, _)| w == world).map(|(_, own, _)| own.clone())?;
        (own != world).then(|| {
            self.changed = true;
            own
        })
    }

    /// Scale's `bodies`: a part placed more than once is one body, so its other placements stand
    /// for the body listed already. A name given again stays, for the command to refuse. One name
    /// can be given without a list.
    fn scaled_bodies(&mut self, v: &Value) -> Option<Value> {
        let Some(names) = v.as_array() else { return self.body(v) };
        let mut out: Vec<Value> = Vec::with_capacity(names.len());
        let mut given: Vec<&Value> = Vec::with_capacity(names.len());
        for name in names {
            let own = self.body(name).unwrap_or_else(|| name.clone());
            if given.contains(&name) || !out.contains(&own) {
                out.push(own);
            } else {
                self.changed = true;
            }
            given.push(name);
        }
        Some(Value::Array(out))
    }

    fn body(&mut self, v: &Value) -> Option<Value> {
        match v {
            Value::String(n) => self.own_name(n).map(|own| {
                NAMED.with(|named| named.replace(Some((own.clone(), n.clone()))));
                Value::String(own)
            }),
            Value::Array(a) => {
                let out: Vec<Value> = a.iter().map(|x| self.body(x).unwrap_or_else(|| x.clone())).collect();
                Some(Value::Array(out))
            }
            // A body with a point that chooses on it (a Tab and Slot plate's `{body, near}`): the
            // point into that body's frame.
            Value::Object(o) => {
                let b = o.get("body").and_then(Value::as_str)?.to_string();
                let mut m = o.clone();
                if let Some(near) = o.get("near")
                    && let Some(p) = self.pick(near, Some(&b))
                {
                    m.insert("near".into(), p);
                }
                if let Some(own) = self.own_name(&b) {
                    m.insert("body".into(), Value::String(own));
                }
                Some(Value::Object(m))
            }
            _ => None,
        }
    }
}

thread_local! {
    /// Why the running command's coordinates cannot be mapped (the command is then refused).
    static REFUSAL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    static DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The outermost command's coordinates were mapped here (its table lists them).
    static MAPPED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The outermost command is `solid.move`, whose parameters stay in the world when its bodies
    /// lie in differently turned frames (`split_move`).
    static OUTER_MOVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The picks of the running command.
    static PICKS: std::cell::RefCell<Vec<Pick>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The placement the running command's `body` named, where that isn't the part's own name:
    /// (the part's own name, which the command is given, the placement's), for [`named_placement`].
    static NAMED: std::cell::RefCell<Option<(String, String)>> = const { std::cell::RefCell::new(None) };
    /// A new box's corner coordinates shifted by a size that defines a parameter: (axis, the text
    /// given, the text naming the parameter), for [`name_box_corner`].
    static BOX_NAMES: std::cell::RefCell<Vec<(usize, String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Record that a coordinate of the running command cannot be mapped into its component's frame:
/// `to_local` refuses the command with this reason rather than pass the coordinate through
/// unmapped, which would silently use the wrong place.
fn refuse(reason: impl Into<String>) {
    REFUSAL.with(|r| {
        r.borrow_mut().get_or_insert_with(move || reason.into());
    });
}

/// A pick of the running command.
struct Pick {
    /// The point the command sees.
    local: Vec3,
    /// Where it was picked.
    world: Vec3,
    /// The bodies whose faces meet there: the first is the body under it, more than one means
    /// the pick is ambiguous, and none that no face is under it.
    bodies: Vec<String>,
    /// The frame the pick was taken into (the placement of the body under it).
    frame: Mat,
}

/// How many picks of one command are remembered (a command takes few; a rebuild takes at most
/// this many faces, so each of its picks is remembered).
pub(crate) const MAX_PICKS: usize = 4096;
/// How many bodies may meet at one pick (an ambiguous pick names them).
const MAX_PICK_BODIES: usize = 64;

/// Remember where a pick was made and the bodies whose faces meet there, against the point the
/// command sees.
fn remember(local: Vec3, world: Vec3, names: Vec<String>, frame: Mat) {
    let bodies: Vec<String> = names.into_iter().take(MAX_PICK_BODIES).collect();
    PICKS.with(|picks| {
        let mut picks = picks.borrow_mut();
        if picks.len() < MAX_PICKS {
            picks.push(Pick { local, world, bodies, frame });
        }
    });
}

/// The bodies whose faces meet at `point`, when the running command picked it on a face: the
/// first is the body under the pick, and more than one means the pick is ambiguous.
pub(crate) fn picked(point: Vec3) -> Option<Vec<String>> {
    PICKS.with(|picks| picks.borrow().iter().find(|p| p.local == point && !p.bodies.is_empty()).map(|p| p.bodies.clone()))
}

/// The bodies whose faces meet at the running command's `nth` pick seen at `point` (counting from
/// 0, as [`picked_world`] does), when it was picked on a face.
pub(crate) fn picked_nth(point: Vec3, nth: usize) -> Option<Vec<String>> {
    PICKS.with(|picks| picks.borrow().iter().filter(|p| p.local == point).nth(nth).filter(|p| !p.bodies.is_empty()).map(|p| p.bodies.clone()))
}

/// The frame the running command's pick seen at `point` was taken into, when it was picked on a
/// face: other world points that go with the pick (a hole's To Object point) go into it too.
pub(crate) fn picked_frame(point: Vec3) -> Option<Mat> {
    PICKS.with(|picks| picks.borrow().iter().find(|p| p.local == point && !p.bodies.is_empty()).map(|p| p.frame))
}

/// The frame the running command's `nth` pick seen at `point` was taken into (counting from 0, as
/// [`picked_world`] does), when it was picked on a face.
pub(crate) fn picked_frame_nth(point: Vec3, nth: usize) -> Option<Mat> {
    PICKS.with(|picks| picks.borrow().iter().filter(|p| p.local == point).nth(nth).filter(|p| !p.bodies.is_empty()).map(|p| p.frame))
}

/// Where the running command's `nth` pick seen at `point` was picked (counting from 0: two picks
/// on parts placed apart can be the same point in their own frames).
pub(crate) fn picked_world(point: Vec3, nth: usize) -> Option<Vec3> {
    PICKS.with(|picks| picks.borrow().iter().filter(|p| p.local == point).nth(nth).map(|p| p.world))
}

/// The placement (`Panel (Part:2)`) the running command named where it is given the part's own name
/// `own` (`Panel`). `None` where it was called by that name, which is also every placement's.
pub(crate) fn named_placement(own: &str) -> Option<String> {
    NAMED.with(|named| named.borrow().as_ref().filter(|(o, _)| o == own).map(|(_, placement)| placement.clone()))
}

/// `world`, a point where the model shows it, in the frame of the placed body `body` (its world
/// name), as a pick on that body is read: the frame `Mapper::pick` takes a pick into when that
/// body is the one under it. For a command that chooses among the bodies under a pick itself (a
/// shown one, say), so the point is read in the frame of the body it chose. `None` for a body
/// with no frame.
pub(crate) fn in_body_frame(s: &Session, body: &str, world: Vec3) -> Option<Vec3> {
    let frames = s.body_frames();
    let (_, _, m) = frames.iter().find(|(w, _, _)| w == body)?;
    if is_identity(m) {
        return Some(world);
    }
    Some(apply_point(&mat_inverse(m)?, world))
}

/// Start a command with picks from the viewport and map them into their components' frames.
pub(crate) fn prepare_world_picks(s: &Session, id: &str, params: &Value) -> crate::Result<Option<Value>> {
    PICKS.with(|picks| picks.borrow_mut().clear());
    NAMED.with(|named| named.take());
    BOX_NAMES.with(|names| names.borrow_mut().clear());
    // A place on a named face is where the face is shown now.
    let followed = crate::cmd::named_picks::follow(s, id, params)?;
    let params = followed.as_ref().unwrap_or(params);
    refuse_posed_picks(s, id, params)?;
    Ok(to_local(s, id, params)?.or(followed))
}

/// Did this module map the running command's coordinates? (Otherwise a new feature's geometry
/// goes into the active component's frame as a whole.)
pub fn mapped() -> bool {
    MAPPED.with(std::cell::Cell::get)
}

thread_local! {
    static COPY_FRAMES: std::cell::RefCell<Option<Value>> = const { std::cell::RefCell::new(None) };
}

/// Keep captured placements outside the public command parameters while the command runs.
/// Split moves pass their own captures directly to the body handler instead.
pub(crate) fn copy_context(id: &str, mapped: Option<&mut Value>) -> CopyContext {
    let frames = mapped.and_then(|p| {
        let p = match id {
            "solid.move" => p,
            "timeline.redefine" if p.get("command").and_then(Value::as_str) == Some("solid.move") => p.get_mut("params")?,
            _ => return None,
        };
        p.as_object_mut()?.remove("_copy_frames")
    });
    CopyContext(COPY_FRAMES.with(|slot| slot.replace(frames)))
}

pub(crate) struct CopyContext(Option<Value>);

impl Drop for CopyContext {
    fn drop(&mut self) {
        COPY_FRAMES.with(|slot| slot.replace(self.0.take()));
    }
}

pub(crate) fn take_copy_frames() -> Option<Value> {
    COPY_FRAMES.with(|slot| slot.borrow_mut().take())
}

/// Author generated geometry directly in the active component's local frame.
/// Restores the enclosing command's mapping state, including on an error.
pub(crate) fn local_geometry() -> GeometryMapping {
    GeometryMapping(MAPPED.with(|m| m.replace(true)))
}

/// Let a nested constructor map world geometry itself, as it does when run directly.
pub(crate) fn world_geometry() -> GeometryMapping {
    GeometryMapping(MAPPED.with(|m| m.replace(false)))
}

pub(crate) struct GeometryMapping(bool);

impl Drop for GeometryMapping {
    fn drop(&mut self) {
        MAPPED.with(|m| m.set(self.0));
    }
}

thread_local! {
    /// Whether an undoable command run inside the current outermost one changed the design.
    static INNER_UNDOABLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A new outermost command starts with no undoable inner change.
pub fn reset_inner_undoable() {
    INNER_UNDOABLE.with(|c| c.set(false));
}

/// An undoable command run inside another changed the design: the outer one saves the step.
pub fn note_inner_undoable() {
    INNER_UNDOABLE.with(|c| c.set(true));
}

/// Whether [`note_inner_undoable`] was called since the outermost command began.
pub fn inner_undoable() -> bool {
    INNER_UNDOABLE.with(std::cell::Cell::get)
}

thread_local! {
    /// Only the next host command maps world picks; its own nested calls use local picks.
    static HOST_WORLD_PICKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn take_host_world_picks() -> bool {
    HOST_WORLD_PICKS.with(|v| v.replace(false))
}

/// A host call supplies fresh world coordinates even inside `plugin.run`.
/// Keep its mapping state separate from the command that invoked the guest.
pub(crate) fn host_call() -> HostCall {
    HostCall {
        world_picks: HOST_WORLD_PICKS.with(|v| v.replace(true)),
        mapped: MAPPED.with(|v| v.replace(false)),
        outer_move: OUTER_MOVE.with(|v| v.replace(false)),
        refusal: REFUSAL.with(|v| v.take()),
        picks: PICKS.with(|v| v.take()),
        named: NAMED.with(|v| v.take()),
        box_names: BOX_NAMES.with(|v| v.take()),
        copy_frames: COPY_FRAMES.with(|v| v.take()),
    }
}

pub(crate) struct HostCall {
    world_picks: bool,
    mapped: bool,
    outer_move: bool,
    refusal: Option<String>,
    picks: Vec<Pick>,
    named: Option<(String, String)>,
    box_names: Vec<(usize, String, String)>,
    copy_frames: Option<Value>,
}

impl Drop for HostCall {
    fn drop(&mut self) {
        HOST_WORLD_PICKS.with(|v| v.set(self.world_picks));
        MAPPED.with(|v| v.set(self.mapped));
        OUTER_MOVE.with(|v| v.set(self.outer_move));
        REFUSAL.with(|v| v.replace(self.refusal.take()));
        PICKS.with(|v| v.replace(std::mem::take(&mut self.picks)));
        NAMED.with(|v| v.replace(self.named.take()));
        BOX_NAMES.with(|v| v.replace(std::mem::take(&mut self.box_names)));
        COPY_FRAMES.with(|v| v.replace(self.copy_frames.take()));
    }
}

/// A command running inside another (its parameters are already in component frames).
pub struct Nested;

/// How many commands are running on this thread: 0 outside any, 1 inside a command asked for
/// directly, more inside a command that command runs for itself.
pub(crate) fn depth() -> u32 {
    DEPTH.with(std::cell::Cell::get)
}

impl Nested {
    /// Enter command `id`; true when it is the outermost one.
    pub fn enter(id: &str) -> (Nested, bool) {
        let outer = DEPTH.with(|d| {
            let n = d.get();
            d.set(n + 1);
            n == 0
        });
        if outer || HOST_WORLD_PICKS.with(std::cell::Cell::get) {
            let inner = if id == "timeline.redefine" { None } else { Some(id) };
            let maps = |i: &str| !FACE_PICKS_ONLY.contains(&i) && table(i).iter().any(|(_, k)| !matches!(k, PendingPicks | PendingFaces));
            MAPPED.with(|m| m.set(inner.is_none_or(maps)));
            OUTER_MOVE.with(|m| m.set(id == "solid.move"));
        }
        (Nested, outer)
    }
}

impl Drop for Nested {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// The plural picks of a new or redefined Thread, before world coordinates are mapped.
fn grouped_thread_faces<'a>(id: &str, params: &'a Value) -> Option<&'a [Value]> {
    let params = match id {
        "solid.thread" => params,
        "timeline.redefine" if params.get("command").and_then(Value::as_str) == Some("solid.thread") => params.get("params")?,
        _ => return None,
    };
    let faces = params.get("faces")?.as_array()?;
    // Malformed or oversized inputs are refused by the constructor without geometric queries.
    (params.get("face").is_none() && (1..=1024).contains(&faces.len())).then_some(faces.as_slice())
}

/// The model the feature `id` is made on, which an edit's picks are read on. Where the history marker
/// is further back, it is built up to the feature: in the model as the marker leaves it, a body made
/// after the marker has no place, and a pick on it would stay in world coordinates (#29622).
fn edit_input(s: &Session, id: u64) -> std::sync::Arc<solidcraft_doc::ModelState> {
    crate::cmd::built_to(s, id).map_or_else(|| s.model.state_before(id), |built| built.model.state_before(id))
}

/// `bodies` as a feature of the active component names them when it sees every body from its
/// component's first placement (a Bounding Solid): a body picked inside the placement being edited
/// goes by its name inside the first one, since the feature is in both. `P (Part:2)` is `P` with
/// the second placement active. A body outside that placement keeps its name.
pub(crate) fn from_first_placement(s: &Session, bodies: Vec<solidcraft_doc::BodyName>) -> Vec<solidcraft_doc::BodyName> {
    let edited = s.redefining.and_then(|id| s.doc.feature(id));
    let here = s.active_path();
    let first = s.doc.first_path(s.active_component);
    // A feature of another component is not seen from the active one's placement.
    if here == first || bodies.is_empty() || edited.is_some_and(|f| f.component != s.active_component) {
        return bodies;
    }
    let st = edited.map_or_else(|| s.model.state(), |f| edit_input(s, f.id));
    let names = solidcraft_doc::WorldNames::new(&s.doc, &st);
    let owners = s.doc.model_body_components(&st);
    let mut own = std::collections::HashMap::new();
    for (component, path, _) in s.doc.placements_as_designed() {
        let Some(inside) = path.strip_prefix(here.as_slice()) else { continue };
        let at_first = [first.as_slice(), inside].concat();
        for (b, _) in st.bodies.iter().zip(&owners).filter(|(_, owner)| **owner == component) {
            own.insert(names.name(&b.name, component, &path), names.name(&b.name, component, &at_first));
        }
    }
    bodies.into_iter().map(|name| own.get(name.0.as_str()).map_or(name, |at_first| solidcraft_doc::BodyName(at_first.clone()))).collect()
}

/// The feature an edit (`timeline.redefine`) names, by the name/id precedence the edit has.
fn edit_target<'a>(s: &'a Session, params: &Value) -> Option<&'a solidcraft_doc::Feature> {
    match params.get("feature")? {
        Value::String(name) => s.doc.resolve_feature_name_in(name, s.active_component).ok(),
        value => value.as_u64().and_then(|id| s.doc.feature(id)),
    }
}

/// The bodies an edit reads its picks on: those its feature is made on, each where it is shown.
/// None when it names no feature.
pub(crate) fn edited_world(s: &Session, params: &Value) -> crate::Result<Option<std::sync::Arc<solidcraft_doc::ModelState>>> {
    let Some(feature) = edit_target(s, params) else { return Ok(None) };
    let input = edit_input(s, feature.id);
    if !placed(s) {
        return Ok(Some(input));
    }
    Ok(Some(std::sync::Arc::new(solidcraft_doc::world_state(&s.placed_document(), &input)?)))
}

/// Normalize a grouped Thread's explicit body identities before the existing frame mapper.
/// The records come from the command's input prefix, never from geometry or the final model.
fn thread_body_picks(s: &Session, input: &solidcraft_doc::ModelState, faces: &[Value]) -> crate::Result<Vec<Value>> {
    let records = s.placed_document().body_frames_with_source(input);
    let mut owner = None;
    let mut normalized = Vec::with_capacity(faces.len());
    for value in faces {
        let name = value
            .get("body")
            .and_then(Value::as_str)
            .ok_or_else(|| crate::params::bad("solid.thread", "each entry of `faces` must be {body, point}"))?;
        let mut exact = records.iter().filter(|(world, _, _, _, _)| world == name);
        let record = match (exact.next(), exact.next()) {
            (Some(record), None) => Some(record),
            (None, None) => {
                let mut definitions = records.iter().filter(|(_, definition, _, _, _)| definition == name);
                match (definitions.next(), definitions.next()) {
                    (Some(record), None) => Some(record),
                    _ => None,
                }
            }
            _ => None,
        }
        .ok_or_else(|| crate::params::bad("solid.thread", format!("Thread target body `{name}` is missing or ambiguous")))?;
        if owner.is_some_and(|owner| owner != record.2) {
            return Err(crate::params::bad(
                "solid.thread",
                "all faces of one Thread feature must belong to the same component; create a separate Thread feature for each component",
            ));
        }
        owner = Some(record.2);
        let mut pick = value.clone();
        pick["body"] = Value::String(record.0.clone());
        normalized.push(pick);
    }
    Ok(normalized)
}

/// A face transform is expressed in the world, including its default axis. Resolve the
/// owner there before mapping any motion. A named face stays named for the constructor.
fn transform_face_local(s: &Session, params: &Value, prefix: Option<std::sync::Arc<solidcraft_doc::ModelState>>) -> crate::Result<Value> {
    let face = params.get("face").ok_or_else(|| crate::params::bad(TRANSFORM_FACE, "`face` must be a point or a face name"))?;
    let explicit =
        params.get("body").map(|v| v.as_str().ok_or_else(|| crate::params::bad(TRANSFORM_FACE, "`body` must be a body name"))).transpose()?;
    let (translate, axis, origin, _) = crate::cmd::transform_face_motion(s, params)?;
    let placed = placed(s);
    let world = match (placed, &prefix) {
        (true, Some(input)) => std::sync::Arc::new(solidcraft_doc::world_state(&s.placed_document(), input)?),
        (true, None) => s.world_state()?,
        (false, Some(input)) => input.clone(),
        (false, None) => s.model.state(),
    };
    let pick = crate::cmd::face_ref_form(face).map_err(|why| crate::params::bad(TRANSFORM_FACE, why))?;
    // Selection can distinguish touching bodies or two occurrences whose faces have the
    // same name. An unrelated selection never changes the meaning of a scripted command.
    let selected = match (explicit, s.selection.as_slice()) {
        (None, [crate::Sel::Face { body, index, point }]) => {
            let matches = match &pick {
                crate::cmd::FaceRefForm::Point(p) => p == point,
                crate::cmd::FaceRefForm::Name(n) => world.body(body).is_some_and(|b| solidcraft_doc::naming::face_has_name(b, *index, n)),
            };
            matches.then_some(body.as_str())
        }
        _ => None,
    };
    let owner = crate::cmd::transform_face_owner(&world, face, explicit.or(selected))?;
    let mut out = params.clone();
    out["body"] = Value::String(owner.name.clone());
    if let crate::cmd::FaceRefForm::Point(p) = pick {
        out["face"] = pt(p);
    }
    if !placed {
        return Ok(out);
    }
    out["axis"] = pt(axis.0);
    // Expand point objects, preserving the meaning of bare lengths before the affine
    // conversion combines them with other expressions or with a placement measured in mm.
    let lengths = |p: solidcraft_doc::PointExpr| serde_json::json!(p.map(|e| s.doc.with_design_unit(&e, solidcraft_doc::expr::Kind::Length)));
    if params.get("translate").is_some() {
        out["translate"] = lengths(translate);
    }
    if let Some(origin) = origin {
        out["origin"] = lengths(origin);
    }
    map_local_with_input(s, &world, TRANSFORM_FACE, &out, prefix.as_deref(), None)
        .ok_or_else(|| crate::params::bad(TRANSFORM_FACE, format!("could not map the placement of `{}`", owner.name)))
}

/// What a command is told when a pick it would keep as a reference is on a body that the world
/// shows in a pose.
pub(crate) const POSED_PICK: &str = "that pick is on a component inside a flexible occurrence of a linked subassembly that does not stand as its design has it: make the occurrence rigid (component.link_mode) first";

/// A pick a feature keeps as a reference, as the command gives it in the world: the point and
/// the body named with it.
type KeptPick<'a> = (Vec3, Option<&'a str>);

/// The keys a reference to the model is wrapped in: `{face: [x, y, z]}` and so on.
const WRAPPED: [&str; 4] = ["face", "edge", "vertex", "on_edge"];

/// The commands whose wrapped picks become references of a feature: construction geometry,
/// sketches, solids and surfaces. Joints, measurements and appearances take wrapped picks too,
/// and are right to find a posed part where it is shown.
const KEEPING: [&str; 4] = ["construct.", "sketch.", "solid.", "surface."];

/// How deep a command's parameters are searched for picks (a reference is a few levels down).
const MAX_PICK_DEPTH: usize = 8;

/// The parameters that are a bare point on the object a feature runs to or from (To Object,
/// From Object).
fn object_points(id: &str) -> &'static [&'static str] {
    match id {
        "solid.extrude" => &["to", "from"],
        "solid.revolve" => &["to"],
        _ => &[],
    }
}

/// The wrapped picks in `value`, at any depth: an object's `face`, `edge`, `vertex` or `on_edge`
/// that holds a point, with the `body` the object names. A reference given back as it was saved
/// (`{type, at, name}`) is not a new pick.
fn wrapped<'a>(value: &'a Value, depth: usize, out: &mut Vec<KeptPick<'a>>) {
    if depth > MAX_PICK_DEPTH || out.len() >= MAX_PICKS {
        return;
    }
    match value {
        Value::Array(items) => {
            for item in items {
                wrapped(item, depth + 1, out);
            }
        }
        Value::Object(fields) => {
            let body = fields.get("body").and_then(Value::as_str);
            for (key, inner) in fields {
                match vec3(inner) {
                    Some(p) if WRAPPED.contains(&key.as_str()) => out.push((p, body)),
                    _ => wrapped(inner, depth + 1, out),
                }
            }
        }
        _ => {}
    }
}

/// The picks of command `id` that a feature keeps and reads where the design has the body
/// (`Document::placements_as_designed`), from its parameters as given, in the world:
/// - what a sketch projects, intersects or includes (the table's `Here`), read in the sketch's
///   frame against the model as the design places it;
/// - the object an extrude or a revolve runs to or from ([`object_points`]);
/// - every wrapped reference of a command that makes construction geometry, sketches, solids or
///   surfaces ([`KEEPING`]): construction references, model axes, reference edges.
///
/// Not the picks the table sends into the frame of the body picked (`Pick`, `Picks`, `ToolFace`, `Plane`):
/// those go through the placement shown and are found on the body itself, wherever it stands.
/// Nor the face a sketch or a canvas goes on (`HerePlane`), which is captured exactly and
/// refuses for itself (`cmd::sketch::face::capture`).
fn kept_picks<'a>(id: &str, params: &'a Value, out: &mut Vec<KeptPick<'a>>) {
    let Some(given) = params.as_object() else { return };
    let keys = table(id);
    let keeping = KEEPING.iter().any(|family| id.starts_with(family));
    let body = given.get("body").and_then(Value::as_str);
    for (key, value) in given {
        match keys.iter().find(|(k, _)| *k == key.as_str()).map(|(_, kind)| *kind) {
            Some(Pick | Picks | ToolFace | Plane | UpTo | Body | HerePlane | HerePlanes) => {}
            Some(Here) if id.starts_with("sketch.") => match vec3(value) {
                // A bare point is the pick itself, on the body the command names beside it.
                Some(p) => out.push((p, body)),
                None => wrapped(value, 0, out),
            },
            _ if object_points(id).contains(&key.as_str()) => out.extend(vec3(value).map(|p| (p, None))),
            _ if keeping => wrapped(value, 0, out),
            _ => {}
        }
    }
}

/// Refuse a command that would keep, as a reference, a pick on a body the world shows in a
/// pose. A flexible occurrence of a linked subassembly shows its own copy of the occurrences
/// inside it where its joints stand (`Assembly::poses`), while a feature reads every body where
/// the design has it: the reference would be looked for where the body is not shown, and miss
/// it or find another. Check before mapping the picks, while each still names the shown placement.
///
/// A pick is refused when every placement that has a face there is posed
/// (`Document::path_is_posed`): one that also lies on a body standing as designed means that
/// body to the feature. A model that cannot be placed is the error.
pub fn refuse_posed_picks(s: &Session, id: &str, params: &Value) -> crate::Result<()> {
    // Most designs have no pose: they pay nothing.
    if s.doc.assembly.poses.is_empty() && s.pending_poses.is_none() {
        return Ok(());
    }
    // Edit Feature hands the feature's own command its parameters: those hold the picks. For a
    // feature of the design itself they are in the world; inside a component they are in that
    // component's frame, and are left alone.
    let (edited, given) = if id == "timeline.redefine" {
        let key = params.get("feature").and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|id| id.to_string())));
        let in_root = key.and_then(|key| s.doc.find_feature(&key)).is_some_and(|feature| feature.component == 0);
        match (params.get("command").and_then(Value::as_str), params.get("params")) {
            (Some(command), Some(inner)) if in_root => (command, inner),
            _ => return Ok(()),
        }
    } else {
        (id, params)
    };
    let mut kept = Vec::new();
    kept_picks(edited, given, &mut kept);
    if kept.is_empty() {
        return Ok(());
    }
    let world = s.world_state()?;
    let f = frames(s);
    // The design as it is shown, and every placed body with its occurrence path, worked out for
    // the first pick that is on a body.
    let shown_design = s.placed_document();
    let mut placed = None;
    for (point, body) in kept {
        let mut shown = Vec::new();
        frame_at(s, &world, &f, point, body, Some(&mut shown));
        if shown.is_empty() {
            continue;
        }
        let placed = placed.get_or_insert_with(|| shown_design.body_frames_with_source(&s.model.state()));
        let posed = |name: &String| {
            let path = placed.iter().find(|(shown_as, ..)| shown_as == name).map(|(_, _, _, path, _)| path);
            path.is_some_and(|path| shown_design.path_is_posed(path))
        };
        if shown.iter().all(posed) {
            return Err(crate::params::bad(id, POSED_PICK));
        }
    }
    Ok(())
}
/// `params` with world picks mapped into component frames (`None`: nothing to change). A model
/// that cannot be placed is the error.
pub fn to_local(s: &Session, id: &str, params: &Value) -> crate::Result<Option<Value>> {
    if (id == "solid.move" && params.get("_copy_frames").is_some())
        || (id == "timeline.redefine" && params.get("params").and_then(|p| p.get("_copy_frames")).is_some())
    {
        return Err(crate::params::bad(id, "_copy_frames is internal placement data, not a command parameter"));
    }
    if id == "timeline.redefine" && params.get("params").and_then(|p| p.get(KEPT_VECTORS)).is_some() {
        return Err(crate::params::bad(id, "_kept_vectors is internal placement data, not a command parameter"));
    }
    REFUSAL.with(|r| r.borrow_mut().take());
    let mapped = to_local_unchecked(s, id, params);
    match REFUSAL.with(|r| r.borrow_mut().take()) {
        Some(reason) => Err(crate::params::bad(id, reason)),
        None => mapped,
    }
}

fn to_local_unchecked(s: &Session, id: &str, params: &Value) -> crate::Result<Option<Value>> {
    if id == TRANSFORM_FACE {
        return transform_face_local(s, params, None).map(Some);
    }
    if id == "timeline.redefine" && params.get("command").and_then(Value::as_str).is_some_and(|c| c.trim().eq_ignore_ascii_case(TRANSFORM_FACE)) {
        // The existing transform or a later feature can have moved or removed this face.
        let (Some(feature), Some(inner)) = (edit_target(s, params), params.get("params")) else { return Ok(None) };
        let mut out = params.clone();
        out["params"] = transform_face_local(s, inner, Some(edit_input(s, feature.id)))?;
        if placed(s) {
            let read = read_vectors(s, TRANSFORM_FACE, &feature.kind, params, &s.active_component_frame());
            keep_vectors(&mut out["params"], read);
        }
        return Ok(Some(out));
    }
    // A command with no world picks has nothing to map, and may not need the bodies placed.
    let picks = !table(id).is_empty() || matches!(id, "library.apply" | "timeline.redefine" | "sketch.redefine");
    // Edit Feature of a revolve or coil restores its saved axis (and the origin's expressions) even
    // where nothing is placed (`map_local`).
    let axis_edit = id == "timeline.redefine"
        && matches!(params.get("command").and_then(Value::as_str), Some("solid.revolve" | "surface.revolve" | "solid.coil"));
    let grouped_thread = grouped_thread_faces(id, params);
    let copying = id == "solid.move" && params.get("copy").and_then(Value::as_bool) == Some(true);
    let copy_edit = id == "timeline.redefine" && edited_copy_frames(s, params).is_some();
    if !picks || (!placed(s) && !axis_edit && grouped_thread.is_none() && !copying && !copy_edit) {
        return Ok(None);
    }
    // Commands whose entries only map into the active component's frame (Make, Dir, PrimitiveAxis,
    // ActivePicks) never read world geometry: an identity active frame needs no mapping at all,
    // and a moved active frame needs no `world_state()` build.
    let active_only = !table(id).is_empty()
        && !matches!(id, "library.apply" | "timeline.redefine" | "sketch.redefine" | "solid.move")
        && !PICKED_PLANES.contains(&id)
        && grouped_thread.is_none()
        && table(id).iter().all(|(_, k)| matches!(k, Make | Dir | PrimitiveAxis | ActivePicks));
    if active_only && is_identity(&s.active_component_frame()) {
        return Ok(None);
    }
    // A move of bodies in differently turned frames keeps its world vectors: `solid.move` splits
    // it by frame and maps each part itself (`split_move`). The bodies welded to them move along
    // (`with_welded`), so a weld across frames splits the move too, and is not mapped here first.
    if id == "solid.move" {
        let welded = crate::cmd::with_welded(s, params, "moved").map(|(p, _)| p);
        if split_move(s, welded.as_ref().unwrap_or(params))?.is_some() {
            return Ok(None);
        }
    }
    // Nothing placed: the model is its own world, and only the saved axis is restored.
    let placed = placed(s);
    // An edit chooses its references before the feature it replaces. That feature's own result
    // (a shell's opened face, a hole's mouth) and later cuts and removals must not hide an owner,
    // or force its points into the active component's frame.
    let pick_input = if id == "timeline.redefine" { edit_target(s, params).map(|feature| edit_input(s, feature.id)) } else { None };
    let world = match (placed && !active_only, &pick_input) {
        (true, Some(input)) => std::sync::Arc::new(solidcraft_doc::world_state(&s.placed_document(), input)?),
        (true, None) => s.world_state()?,
        (false, Some(input)) => input.clone(),
        (false, None) => s.model.state(),
    };
    let has_grouped_thread = grouped_thread.is_some();
    let normalized;
    let params = if let Some(faces) = grouped_thread {
        let mut copy = params.clone();
        let input = pick_input.clone().unwrap_or_else(|| s.model.state());
        let faces = Value::Array(thread_body_picks(s, &input, faces)?);
        if id == "timeline.redefine" {
            copy["params"]["faces"] = faces;
        } else {
            copy["faces"] = faces;
        }
        normalized = copy;
        if !placed && !axis_edit && !copying && !copy_edit {
            return Ok(Some(normalized));
        }
        &normalized
    } else {
        if !placed && !axis_edit && !copying && !copy_edit {
            return Ok(None);
        }
        params
    };
    Ok(map_local_with_input(s, &world, id, params, pick_input.as_deref(), None).or_else(|| has_grouped_thread.then(|| params.clone())))
}

/// A `solid.move` of bodies placed in different frames, as one move per frame (#9660). A Move
/// feature moves each of its bodies in the body's own frame, by one vector and one turn: given
/// in the world, they can be mapped into one frame only, so bodies in a frame turned otherwise
/// (a screw inserted lying down, moved with a block of the root) moved along their own axes.
/// Bodies whose frames turn alike share a move (and for a turn, frames that are also in the
/// same place, as its pivot is a point). `None`: the bodies share one frame, or are moved as
/// placements (`placements_moved`), or the move is not the outermost command (run by another,
/// such as Edit Feature, its parameters are already in component frames). `to_local` leaves the
/// parameters of a split move in the world, and `solid.move` asks for the parts. A model that
/// cannot be placed is the error.
/// Whether `params` carries any non-empty `body_features` entries.
fn has_body_features(params: &Value) -> bool {
    params.as_object().is_some_and(has_body_features_map)
}

fn has_body_features_map(obj: &Map<String, Value>) -> bool {
    match obj.get("body_features") {
        None | Some(Value::Null) => false,
        Some(Value::Array(list)) => !list.is_empty(),
        Some(Value::Number(_) | Value::String(_)) => true,
        Some(_) => false,
    }
}

/// The first explicit or feature-resolved live body name in a `solid.move` or `solid.scale` call,
/// used to pick the component frame that world vectors/origins map into.
fn first_moved_body(s: &Session, input: Option<&solidcraft_doc::ModelState>, obj: &Map<String, Value>) -> Option<String> {
    if let Some(first) = crate::params::name_entries(obj.get("bodies")).first().and_then(Value::as_str) {
        return Some(first.to_string());
    }
    let items: Vec<&Value> = match obj.get("body_features") {
        Some(Value::Array(list)) => list.iter().collect(),
        Some(one @ (Value::Number(_) | Value::String(_))) => vec![one],
        _ => return None,
    };
    let live = s.model.state();
    let st = input.unwrap_or(&live);
    for v in items {
        let feat = match v {
            Value::Number(n) => n.as_u64().and_then(|id| s.doc.feature(id)),
            Value::String(name) => s.doc.find_feature(name),
            _ => None,
        };
        if let Some(f) = feat
            && !f.suppressed
            && let Some(first) = st.feature_body_names(f.id).into_iter().next()
        {
            return Some(first.to_string());
        }
    }
    None
}

pub(crate) fn split_move(s: &Session, params: &Value) -> crate::Result<Option<Vec<Value>>> {
    let outermost_move = DEPTH.with(std::cell::Cell::get) == 1 && OUTER_MOVE.with(std::cell::Cell::get);
    if !outermost_move || !placed(s) || placements_moved(s, params).is_some() {
        return Ok(None);
    }
    // A matrix can turn about the world origin, so normalize it before grouping frames.
    let normalized = crate::cmd::move_matrix_params(params)?;
    let params = normalized.as_ref().unwrap_or(params);
    if has_body_features(params) {
        return Ok(None);
    }
    let Some(names) = params.get("bodies").and_then(Value::as_array) else { return Ok(None) };
    let turns = params.get("axis").is_some() || params.get("angle").is_some();
    let alike = |a: &Mat, b: &Mat| {
        let columns = if turns { 4 } else { 3 };
        a.iter().zip(b).take(columns).all(|(x, y)| x.iter().zip(y).take(3).all(|(u, v)| (u - v).abs() <= 1e-9 * (1.0 + u.abs().max(v.abs()))))
    };
    let frames = s.body_frames();
    let mut groups: Vec<(Mat, Vec<Value>)> = Vec::new();
    for name in names {
        // An unknown body is the command's to refuse.
        let Some(b) = name.as_str() else { return Ok(None) };
        let Some(m) = frames.iter().find(|(world, own, _)| world == b || own == b).map(|(.., m)| *m) else { return Ok(None) };
        match groups.iter_mut().find(|(g, _)| alike(g, &m)) {
            Some((_, bodies)) => bodies.push(name.clone()),
            None => groups.push((m, vec![name.clone()])),
        }
    }
    if groups.len() < 2 {
        return Ok(None);
    }
    let world = s.world_state()?;
    let given = params.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty());
    let moves = groups
        .into_iter()
        .enumerate()
        .map(|(k, (_, bodies))| {
            let mut p = params.clone();
            p["bodies"] = Value::Array(bodies);
            // Each move is its own feature: a name given is numbered after the first.
            if let Some(name) = given.filter(|_| k > 0) {
                p["name"] = Value::String(format!("{name} ({})", k + 1));
            }
            // A carried construction is moved once, by the first move: the later moves leave it,
            // or one built on a body they move would follow that body a second time.
            if k > 0
                && let Some(o) = p.as_object_mut()
                && let Some(carried) = o.remove("carry")
                && let Some(carried) = carried.as_array().filter(|c| !c.is_empty())
            {
                let mut leave = o.get("leave").and_then(Value::as_array).cloned().unwrap_or_default();
                leave.extend(carried.iter().filter(|c| !leave.contains(c)).cloned().collect::<Vec<_>>());
                o.insert("leave".into(), Value::Array(leave));
            }
            map_local(s, &world, "solid.move", &p).unwrap_or(p)
        })
        .collect();
    Ok(Some(moves))
}

/// An unchanged copy selection keeps the captured placement even after its source moves.
/// A qualified instance name supplied anew is a new selection and captures that instance.
fn edited_copy_frames<'a>(s: &'a Session, params: &Value) -> Option<&'a [Mat]> {
    if params.get("command")?.as_str()? != "solid.move" {
        return None;
    }
    let key = params.get("feature").and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|id| id.to_string())))?;
    let feature = s.doc.find_feature(&key)?;
    let solidcraft_doc::FeatureKind::Move { bodies, copy_frames, copy: true, .. } = &feature.kind else { return None };
    let inner = params.get("params")?;
    let names = crate::params::name_entries(inner.get("bodies"));
    (inner.get("copy").and_then(Value::as_bool) == Some(true)
        && names.len() == bodies.len()
        && names.iter().zip(bodies).all(|(name, body)| name.as_str() == Some(&**body)))
    .then_some(copy_frames.as_slice())
}

/// [`to_local`] on the placed model `world`.
fn map_local(s: &Session, world: &solidcraft_doc::ModelState, id: &str, params: &Value) -> Option<Value> {
    map_local_with_input(s, world, id, params, None, None)
}

/// An edit (`timeline.redefine`) reads the bodies present at the feature's input.
/// A copied Move keeps the source placements captured by the existing feature.
fn map_local_with_input(
    s: &Session,
    world: &solidcraft_doc::ModelState,
    id: &str,
    params: &Value,
    input: Option<&solidcraft_doc::ModelState>,
    saved_copies: Option<&[Mat]>,
) -> Option<Value> {
    if id == "solid.move" && ["translate", "origin", "axis"].iter().any(|k| params.get(k).is_some_and(Value::is_object)) {
        let mut normalized = params.clone();
        let mut changed = false;
        for key in ["translate", "origin", "axis"] {
            if let Some(o) = params.get(key).and_then(Value::as_object)
                && let Some(coords) = ["x", "y", "z"].iter().map(|k| o.get(*k).cloned()).collect::<Option<Vec<_>>>()
            {
                normalized[key] = Value::Array(coords);
                changed = true;
            }
        }
        if changed {
            return Some(map_local_with_input(s, world, id, &normalized, input, saved_copies).unwrap_or(normalized));
        }
    }
    if id == "solid.move"
        && let Ok(Some(normalized)) = crate::cmd::move_matrix_params(params)
    {
        return Some(map_local_with_input(s, world, id, &normalized, input, saved_copies).unwrap_or(normalized));
    }
    if id == "library.apply" {
        // Library targets are the same world selections as appearance.assign,
        // nested one level down. Convert at the outer boundary exactly once;
        // run_nested subsequently receives the component-local picks and names.
        let targets = map_local(s, world, "appearance.assign", params.get("targets")?)?;
        let mut out = params.clone();
        out["targets"] = targets;
        return Some(out);
    }
    // Several placements of one part moved together are moved as placements, in the world
    // (`placements_moved`), and components copied (`occurrences`) likewise: their names and vectors
    // stay as given. Bodies listed with them are mapped by `copy_components`.
    if id == "solid.move" && (params.get("occurrences").is_some() || placements_moved(s, params).is_some()) {
        return None;
    }
    if id == "timeline.redefine" {
        let cmd = params.get("command")?.as_str()?;
        let key = params.get("feature").and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|id| id.to_string())))?;
        let feature = s.doc.find_feature(&key)?;
        // Edit Feature authors in the existing feature's frame, even when another
        // component is active. Body-relative picks still use the picked body's frame.
        let mut context = s.scratch();
        context.active_component = feature.component;
        context.redefining = Some(feature.id);
        if let solidcraft_doc::FeatureKind::Emboss { face: Some(face), .. } = &feature.kind {
            context.active_occurrence_path = (!face.author_path.is_empty()).then(|| face.author_path.clone());
        }
        // Nothing to map (a surface revolve has no picks; a design with no placed component needs
        // none): an untouched explicit axis is still restored below.
        let stored_axis = match (cmd, &feature.kind) {
            ("solid.revolve", solidcraft_doc::FeatureKind::Revolve { axis: solidcraft_doc::AxisRef::Line { origin, dir }, .. })
            | ("surface.revolve", solidcraft_doc::FeatureKind::SurfaceRevolve { axis: solidcraft_doc::AxisRef::Line { origin, dir }, .. })
            | ("solid.coil", solidcraft_doc::FeatureKind::Coil { axis_ref: Some(solidcraft_doc::AxisRef::Line { origin, dir }), .. }) => {
                Some((origin, dir))
            }
            _ => None,
        };
        let edited = match cmd {
            "surface.revolve" => SURFACE_REVOLVE_EDIT,
            "solid.box" => BOX_EDIT,
            _ => cmd,
        };
        // The vectors sent back as `timeline.inspect` prints them, in the component's coordinates,
        // keep what is saved (#37460). Only a placed design tells the two readings apart.
        let read = if placed(s) { read_vectors(s, cmd, &feature.kind, params, &context.active_component_frame()) } else { ReadVectors::default() };
        let copies = edited_copy_frames(s, params);
        let mapped =
            if placed(s) || copies.is_some() { map_local_with_input(&context, world, edited, params.get("params")?, input, copies) } else { None };
        let mut inner = match mapped {
            Some(inner) => inner,
            None if stored_axis.is_some() || !read.is_empty() || matches!(cmd, "solid.revolve" | "surface.revolve") => params.get("params")?.clone(),
            None => return None,
        };
        // An untouched explicit axis is displayed in world coordinates by Edit
        // Feature. Keep its exact saved values instead of an affine round trip.
        if let Some((origin, dir)) = stored_axis
            && let Ok(at) = s.doc.eval_point(origin)
        {
            let frame = context.active_component_frame();
            // Each half is kept when the dialog gives back what it showed (to float dust), so
            // editing only the direction leaves the origin's expressions alone.
            let given = params.get("params").and_then(|p| p.get("axis"));
            let shown = |key: &str, shown: Vec3| {
                let given = given.and_then(|a| a.get(key)).and_then(Value::as_array)?;
                let [x, y, z] = given.as_slice() else { return None };
                let near = |g: &Value, w: f64| g.as_f64().is_some_and(|g| (g - w).abs() <= 1e-9 * (1.0 + w.abs()));
                (near(x, shown.x) && near(y, shown.y) && near(z, shown.z)).then_some(())
            };
            if let Some(axis) = inner.get_mut("axis").and_then(Value::as_object_mut) {
                if shown("origin", apply_point(&frame, at)).is_some() {
                    // The origin as saved: its expressions stay expressions.
                    axis.insert("origin".into(), placement_point(origin));
                }
                if shown("dir", apply_vector(&frame, dir.0)).is_some() {
                    axis.insert("dir".into(), pt(dir.0));
                }
            }
        }
        // A revolve saved about X, Y or Z turns about its component's own axis, wherever the
        // component is now. An edit takes the saved form (`timeline.inspect`, Edit Feature) as that
        // axis, and keeps the axis for the line it is in the world; X, Y or Z by name is the world's
        // axis (#37646). In a component left in place the two are one axis.
        let saved_axis = match (cmd, &feature.kind) {
            ("solid.revolve", solidcraft_doc::FeatureKind::Revolve { axis, .. })
            | ("surface.revolve", solidcraft_doc::FeatureKind::SurfaceRevolve { axis, .. }) => Some(axis),
            _ => None,
        };
        let given_axis = params.get("params").and_then(|p| p.get("axis"));
        if saved_axis.is_some()
            && let Some((name, _)) = given_axis.filter(|v| v.is_object()).and_then(named_world_axis)
        {
            inner["axis"] = serde_json::json!({"type": "world", "axis": name});
        } else if let Some(solidcraft_doc::AxisRef::World { axis }) = saved_axis
            && let Some(given) = given_axis
            && let saved = serde_json::json!({"type": "world", "axis": axis.to_ascii_uppercase()})
            && let Some((name, dir)) = named_world_axis(&saved)
        {
            let frame = context.active_component_frame();
            // To float dust, as an untouched line is compared above.
            let near = |key: &str, shown: Vec3| {
                let close = |g: f64, w: f64| (g - w).abs() <= 1e-9 * (1.0 + w.abs());
                given.get(key).and_then(crate::params::vec3).is_some_and(|g| close(g.x, shown.x) && close(g.y, shown.y) && close(g.z, shown.z))
            };
            let shown = || !is_identity(&frame) && near("origin", apply_point(&frame, Vec3::ZERO)) && near("dir", apply_vector(&frame, dir));
            let named = is_identity(&frame) && named_world_axis(given).is_some_and(|(given, _)| given == name);
            if named || shown() {
                inner["axis"] = saved;
            }
        }
        let points = match (&feature.kind, cmd) {
            (solidcraft_doc::FeatureKind::Revolve { to, .. }, "solid.revolve") => [("to", *to), ("from", None), ("to2", None)],
            (solidcraft_doc::FeatureKind::Extrude { extent, .. }, "solid.extrude")
            | (solidcraft_doc::FeatureKind::SurfaceExtrude { extent, .. }, "surface.extrude") => {
                [("to", extent.to), ("from", extent.from), ("to2", extent.to2)]
            }
            _ => [("to", None), ("from", None), ("to2", None)],
        };
        for (key, point) in points {
            if let Some(point) = point {
                let displayed = pt(apply_point(&context.active_component_frame(), point.0));
                if params.get("params").and_then(|p| p.get(key)) == Some(&displayed) {
                    inner[key] = pt(point.0);
                }
            }
        }
        // Edit Feature passes a primitive's placement through as saved (it can hold
        // expressions), as `timeline.inspect` reports it: mapping it again would move a
        // primitive in a moved component (#2926).
        for (key, saved) in primitive_placement(&feature.kind, cmd) {
            if params.get("params").and_then(|p| p.get(key)).is_some_and(|given| same_coordinates(given, &saved)) {
                inner[key] = saved;
            }
        }
        // Edit Feature gives a reference edge or circle it finds nowhere in the world back at its
        // saved point (`hole_refs::restore`, `cylinder_references_now`), which is in the feature's
        // own frame already: mapping it again would look for the edge elsewhere.
        let given = params.get("params").and_then(|p| p.get("references")).and_then(Value::as_array);
        for (k, saved) in saved_references(&feature.kind, cmd).iter().enumerate() {
            let at = pt(saved.edge.0);
            // A hole's reference edges were mapped before cylinders' were: only its circle.
            let keys: &[&str] = if cmd == "solid.hole" && saved.circle.is_none() { &[] } else { &["edge", "circle"] };
            for key in keys {
                if given.and_then(|g| g.get(k)).and_then(|r| r.get(*key)).is_some_and(|p| same_coordinates(p, &at))
                    && let Some(r) = inner.get_mut("references").and_then(|r| r.get_mut(k)).and_then(Value::as_object_mut)
                {
                    r.insert((*key).into(), at.clone());
                }
            }
        }
        // The Trim window shows no box for the direction its curves cut along and gives it back as
        // saved, in the feature's frame: turning it again would turn the cut.
        if let (solidcraft_doc::FeatureKind::SurfaceTrim { curves: Some(c), .. }, "surface.trim") = (&feature.kind, cmd)
            && let Some(dir) = c.direction
            && let Some(given) = params.get("params").and_then(|p| p.get("curves")).and_then(|c| c.get("direction"))
            && same_coordinates(given, &pt(dir.0))
            && let Some(curves) = inner.get_mut("curves").and_then(Value::as_object_mut)
        {
            curves.insert("direction".into(), given.clone());
        }
        // A combine's offset faces given back as it saved them (`timeline.inspect`), in its
        // target's frame, stay as they are; picked again, they are points in the world.
        if let (solidcraft_doc::FeatureKind::Combine { offset_faces, .. }, "solid.combine") = (&feature.kind, cmd)
            && let Some(given) = params.get("params").and_then(|p| p.get("offset_faces")).and_then(Value::as_array)
            && given.len() == offset_faces.len()
            && given.iter().zip(offset_faces).all(|(g, saved)| same_coordinates(g, &pt(saved.0)))
        {
            inner["offset_faces"] = Value::Array(given.clone());
        }
        keep_vectors(&mut inner, read);
        let mut out = params.clone();
        out["params"] = inner;
        return Some(out);
    }
    // Exact face capture retains the original world pick and occurrence identity; an explicit
    // plane with `frame: "component"` is already in the component's own coordinates (#6000).
    if id == "solid.mirror" && params.get("plane").and_then(|plane| plane.get("face")).is_some() {
        return None;
    }
    if matches!(id, "sketch.create" | "sketch.redefine" | "mesh.section_stack")
        && (params.get("plane").and_then(|plane| plane.get("face")).is_some() || params.get("frame").and_then(Value::as_str) == Some("component"))
    {
        return None;
    }
    // What an edit's construction picks are named in: the design as it is shown. Where the history
    // marker is further back than the edited feature, that lacks the bodies made in between, and the
    // pick would lose its name or take another face's: then the model the feature is made on (#29622).
    let construction = (PICKED_PLANES.contains(&id) || PICKED_AXES.contains(&id) || PICKED_POINTS.contains(&id)) && placed(s);
    let behind = input.is_some() && s.redefining.and_then(|id| s.doc.feature_index(id)).zip(s.doc.marker).is_some_and(|(at, marker)| marker < at);
    let shown;
    let named_in = if construction && !behind {
        shown = s.world_state().ok()?;
        &*shown
    } else {
        world
    };
    if PICKED_PLANES.contains(&id) && placed(s) {
        // An Edit Feature (`timeline.redefine`) of such a plane: its references include tagged
        // saved forms as well as pick wrappers, so the parsed definition is mapped once here.
        // Its new world picks are named in the world, where they lie, and keep those names.
        // (Run directly, the plane goes into the active frame as a whole: `to_active_frame`.)
        let plane = crate::cmd::picked_plane_in(s, id, params, named_in).ok()??;
        let mut kind = solidcraft_doc::FeatureKind::ConstructionPlane { plane };
        kind.transform_geometry(&mat_inverse(&s.active_component_frame())?);
        let solidcraft_doc::FeatureKind::ConstructionPlane { plane } = &kind else { return None };
        let mut out = params.clone();
        for (key, reference) in crate::cmd::picked_plane_refs(plane)?.1 {
            out[key] = serde_json::to_value(reference).ok()?;
        }
        return Some(out);
    }
    if PICKED_AXES.contains(&id) && placed(s) {
        // An Edit Feature (`timeline.redefine`) of an axis, as of a picked plane: its references
        // include tagged saved forms as well as pick wrappers, so the parsed definition is mapped
        // once here. `timeline.redefine` runs with its picks already mapped, so nothing else would
        // put them into the feature's own frame.
        let def = crate::cmd::picked_axis_in(s, id, params, named_in).ok()??;
        let mut kind = solidcraft_doc::FeatureKind::ConstructionAxis { def, reverse: false };
        kind.transform_geometry(&mat_inverse(&s.active_component_frame())?);
        let solidcraft_doc::FeatureKind::ConstructionAxis { def, .. } = &kind else { return None };
        let mut out = params.clone();
        for (key, reference) in crate::cmd::picked_axis_refs(def).1 {
            out[key] = serde_json::to_value(reference).ok()?;
        }
        return Some(out);
    }
    if PICKED_POINTS.contains(&id) && placed(s) {
        // An Edit Feature (`timeline.redefine`) of a point, as of an axis. Its new world picks are
        // named in the world, where they lie, and keep those names in the component's frame.
        let def = crate::cmd::picked_point_in(s, id, params, named_in).ok()??;
        let mut kind = solidcraft_doc::FeatureKind::ConstructionPoint { def };
        kind.transform_geometry(&mat_inverse(&s.active_component_frame())?);
        let solidcraft_doc::FeatureKind::ConstructionPoint { def } = &kind else { return None };
        let mut out = params.clone();
        match def {
            // The one parameter that is a list.
            solidcraft_doc::construct::PointDef::Average { points } => out["points"] = serde_json::to_value(points).ok()?,
            // Its position and chain are not in the world: they stay as given.
            solidcraft_doc::construct::PointDef::AlongPath { path, .. } => out["path"] = serde_json::to_value(path).ok()?,
            _ => {
                for (key, reference) in crate::cmd::picked_point_refs(def)?.1 {
                    out[key] = serde_json::to_value(reference).ok()?;
                }
            }
        }
        return Some(out);
    }
    let keys = table(id);
    if keys.is_empty() {
        return None;
    }
    let obj = params.as_object()?;
    let mut command_frames = frames(s);
    if let Some(input) = input {
        let bodies = s.placed_document().body_frames_with_source(input).into_iter().map(|(world, own, _, _, m)| (world, own, m)).collect();
        command_frames.bodies = std::cell::OnceCell::from(std::sync::Arc::new(bodies));
    }
    if id == "sketch.redefine" {
        let key = params.get("sketch").and_then(|value| value.as_str().map(str::to_string).or_else(|| value.as_u64().map(|id| id.to_string())))?;
        let feature = s.doc.find_feature(&key)?;
        let path = crate::cmd::author_path_for_rebind(s, feature, params, id).ok()?;
        let frame = solidcraft_doc::EmbossFace::component_frame(&s.placed_document(), feature.component, &path).ok()?;
        command_frames.active = frame;
        command_frames.sketch = frame;
    }
    // A move has no picks: its vector, axis and pivot are in the world and turn with the frame
    // of the bodies it moves (an imported part stood upright moved up goes up, not along its
    // own frame's z). Without `origin` a turn keeps its old default, about the moved body's own
    // frame's origin and, without `axis`, its Z, so moves written before `origin` existed land
    // where they did. A given `origin` (a matrix gives [0, 0, 0]) puts the whole turn in the
    // world: a missing axis is then world Z.
    let first = if id == TRANSFORM_FACE {
        // The exact owner was resolved before this mapping, including for a named face
        // (where `pick` sees no coordinate). Never substitute the active component.
        let name = obj.get("body")?.as_str()?;
        let (_, _, frame) = command_frames.bodies(s).iter().find(|(world, ..)| world == name)?;
        mat_inverse(frame)?;
        Some(*frame)
    } else {
        saved_copies.and_then(|copies| copies.first()).map(|m| solidcraft_doc::mat_mul(&command_frames.active, m)).or_else(|| {
            matches!(id, "solid.move" | "solid.scale")
                .then(|| first_moved_body(s, input, obj))
                .flatten()
                .and_then(|b| command_frames.bodies(s).iter().find(|(world, own, _)| world == &b || own == &b).map(|(.., m)| *m))
        })
    };
    let world_axis;
    let obj = if id == "solid.move" && obj.contains_key("origin") && obj.contains_key("angle") && !obj.contains_key("axis") {
        let mut with_axis = obj.clone();
        with_axis.insert("axis".into(), serde_json::json!([0, 0, 1]));
        world_axis = with_axis;
        &world_axis
    } else {
        obj
    };
    let face_captures = if matches!(id, "solid.extrude" | "solid.revolve" | "solid.sweep" | "surface.sweep") {
        face_captured_bodies(s, world, &command_frames, obj)
    } else {
        None
    };
    let design = if matches!(id, "solid.extrude" | "solid.revolve") && !face_profile(obj) {
        sketch_component(s, obj).and_then(|c| pending_component_frame(s, c))
    } else {
        None
    };
    let mut m =
        Mapper { s, world, f: command_frames, first, changed: id == TRANSFORM_FACE, here: false, design, face_captured_bodies: face_captures };
    let body = obj.get("body").or_else(|| obj.get("face_body")).and_then(Value::as_str).map(str::to_string);
    // Parting Draft with no `body` drafts the only body there is, so its plane goes into that
    // body's frame too.
    let body = body.or_else(|| {
        let only = |state: &solidcraft_doc::ModelState| match state.bodies.as_slice() {
            [b] => Some(b.name.clone()),
            _ => None,
        };
        (id == "solid.parting_draft").then(|| input.map_or_else(|| only(&s.model.state()), only)).flatten()
    });
    let mut out: Map<String, Value> = obj.clone();
    // A literal start in free space belongs to the active component. With a named body, leave
    // the old pick in that body's frame when the position is actually on a placed face.
    let free_hole_position = id == "solid.hole"
        && (obj.get("from_position").and_then(Value::as_bool) == Some(true)
            || (obj.get("direction").is_some_and(|v| !v.is_null())
                && (obj.get("depth").is_some_and(|v| !v.is_null()) || obj.contains_key("to"))
                && obj.get("position").is_some_and(|position| {
                    position.as_array().is_some_and(|coordinates| coordinates.iter().any(Value::is_string))
                        || (body.is_some() && crate::params::vec3(position).is_some_and(|p| frame_at(s, world, &m.f, p, None, None).is_none()))
                })));
    // Two placements of one component have the same definition body. Compare
    // their displayed names before either point is mapped into that definition.
    if id == "solid.fillet"
        && body.is_none()
        && let Some([a, b]) = obj.get("between_faces").and_then(Value::as_array).map(Vec::as_slice)
    {
        let placement = |face: &Value| {
            let Ok(crate::cmd::FaceRefForm::Point(point)) = crate::cmd::face_ref_form(face) else { return None };
            let mut shown = Vec::new();
            frame_at(s, world, &m.f, point, None, Some(&mut shown))?;
            Some(shown)
        };
        if let (Some(first), Some(second)) = (placement(a), placement(b))
            && (first.len() != 1 || first != second)
        {
            refuse("pick both faces on one solid in the same placement or give `body`");
            return None;
        }
    }
    if id == "solid.vertex_chamfer"
        && obj.get("body").is_none_or(Value::is_null)
        && let Some(verts) = obj.get("vertices").and_then(Value::as_array)
        && (1..=1000).contains(&verts.len())
    {
        let mut owners: Vec<String> = Vec::new();
        for item in verts {
            let pick_body = item.get("body").and_then(Value::as_str);
            let Some(p) = crate::params::vec3(item).or_else(|| ["point", "vertex"].iter().find_map(|k| item.get(*k).and_then(crate::params::vec3)))
            else {
                continue;
            };
            let Some((_, names)) = frame_at(s, world, &m.f, p, pick_body, None) else {
                continue;
            };
            if names.len() > 1 {
                let list = crate::cmd::and_list(&names, 4);
                refuse(format!("[{}, {}, {}] lies on {} bodies, {list}: name the one to chamfer with `body`", p.x, p.y, p.z, names.len()));
                return None;
            }
            if let [owner] = names.as_slice()
                && !owners.contains(owner)
            {
                owners.push(owner.clone());
            }
        }
        if owners.len() > 1 {
            let list = crate::cmd::and_list(&owners, 4);
            refuse(format!("the picks lie on {} bodies, {list}: chamfer each body in a command of its own, naming it with `body`", owners.len()));
            return None;
        }
        if let [owner] = owners.as_slice()
            && m.f.bodies(s).len() > 1
        {
            out.insert("body".into(), Value::String(owner.clone()));
            m.changed = true;
        }
    }
    let split_face_bodies = (id == "solid.split_face").then(|| obj.get("face_bodies")?.as_array()).flatten().filter(|bodies| !bodies.is_empty());
    if let Some(targets) = split_face_bodies {
        if obj.get("faces").and_then(Value::as_array).is_some_and(|faces| {
            faces
                .iter()
                .zip(targets)
                .any(|(face, target)| face.get("body").and_then(Value::as_str).is_some_and(|embedded| Some(embedded) != target.as_str()))
        }) {
            refuse("a face pick's body must match its entry in `face_bodies`");
            return None;
        }
        let cutter = obj.get("tool").and_then(|tool| tool.get("body")).and_then(Value::as_str);
        let bodies = m.f.bodies(s);
        for name in targets.iter().filter_map(Value::as_str).chain(cutter) {
            // Only the canonical placement uses the definition's name. Tree traversal can
            // enumerate a nested copy first, while evaluation still uses the canonical path.
            if let Some((world, definition, _)) = bodies.iter().find(|(world, _, _)| world == name)
                && world != definition
            {
                refuse(format!("Split Face on several bodies cannot use `{name}`: select `{definition}` instead"));
                return None;
            }
        }
    }
    let box_done = id == "solid.box" && m.world_box(obj, &mut out);
    if id == "solid.move" && obj.get("copy").and_then(Value::as_bool) == Some(true) {
        let copies = match saved_copies {
            Some(copies) => Some(copies.to_vec()),
            None => match crate::params::name_entries(obj.get("bodies")) {
                bodies if !bodies.is_empty() => {
                    // Looked for here (#41338), while two placements of one body still have their
                    // two names: they can stand in the same place, so their frames may be equal.
                    let mut seen = std::collections::BTreeSet::new();
                    if let Some(twice) = bodies.iter().filter_map(Value::as_str).find(|name| !seen.insert(*name)) {
                        refuse(format!("body `{twice}` was listed more than once"));
                        return None;
                    }
                    let inverse = mat_inverse(&m.f.active)?;
                    Some(
                        bodies
                            .iter()
                            .map(|name| {
                                let name = name.as_str()?;
                                let frame = m.f.bodies(s).iter().find(|(world, own, _)| world == name || own == name).map(|(.., frame)| frame)?;
                                Some(solidcraft_doc::mat_mul(&inverse, frame))
                            })
                            .collect::<Option<Vec<_>>>()?,
                    )
                }
                _ if has_body_features_map(obj) => None,
                _ => return None,
            },
        };
        if let Some(copies) = copies {
            out.insert("_copy_frames".into(), serde_json::json!(copies));
            m.changed = true;
        }
    }
    // Picks first: their frame turns the directions.
    for pass in [true, false] {
        for (k, kind) in keys {
            let Some(v) = obj.get(*k) else { continue };
            // Exact face capture retains world coordinates and occurrence identity (#27739).
            if id == "canvas.insert" && *k == "plane" && v.get("face").is_some() {
                continue;
            }
            // A saved reference to scale about (an object with `type`, as Edit Feature gives it
            // back) holds its point in the body's frame already: it is not a new pick.
            if id == "solid.scale" && *k == "about" && v.get("type").is_some() {
                continue;
            }
            // Split Face ignores its plane when it is given a tool face: that plane must not set
            // the frame the tool face's point is read in.
            if id == "solid.split_face" && *k == "plane" && obj.get("tool").is_some_and(|t| !t.is_null()) {
                continue;
            }
            let is_pick = matches!(kind, Pick | Picks | ToolPicks | ToolFace | Plane | UpTo | Here | HerePlane | ActivePicks);
            if is_pick != pass {
                continue;
            }
            let new = match kind {
                Pick if free_hole_position && *k == "position" => {
                    let local = m.make(v);
                    if let Some(p) = crate::params::vec3(v) {
                        remember(local.as_ref().and_then(vec3).unwrap_or(p), p, Vec::new(), m.f.active);
                    }
                    local
                }
                Pick => m.pick(v, body.as_deref()),
                Picks
                    if let Some(bodies) = split_face_bodies
                        && let Some(faces) = v.as_array()
                        && faces.len() == bodies.len() =>
                {
                    Some(Value::Array(
                        faces.iter().zip(bodies).map(|(face, name)| m.picks(face, name.as_str()).unwrap_or_else(|| face.clone())).collect(),
                    ))
                }
                Picks => m.picks(v, body.as_deref()),
                ToolPicks => m.picks(v, obj.get("tool").and_then(|t| t.get("body")).and_then(Value::as_str)),
                ActiveTool => m.active_tool(v),
                // A new box's corner or centre went with its sizes.
                Make if box_done => None,
                Make => m.make(v),
                Object if face_profile(obj) => m.object_point(v, true),
                Object => m.object_point(v, false),
                SheetPoints => m.sheet_points(v, body.as_deref()),
                ActiveDir => m.active_dir(v),
                PendingPicks => m.pending_points(v),
                PendingFaces => m.pending_faces(v),
                HereDir => {
                    let frame = m.f.sketch;
                    m.local_dir(&frame, v)
                }
                Dir => m.dir(v),
                // An axis holding expressions (#18822), as `[x, y, z]` or `{x, y, z}`, turns with
                // the frame and stays expressions; an axis named X, Y or Z turns like the unit
                // vector it names (#21098). One that comes out as numbers is written as numbers,
                // as `Dir` writes them.
                PrimitiveAxis => m.dir(v).or_else(|| {
                    let frame = m.first.unwrap_or(m.f.active);
                    let d = crate::cmd::axis_expr_form(v).ok()?;
                    let turned = m.map_expr(&frame, &serde_json::json!(d.map(|e| e.to_string())), map_dir_expr)?;
                    let nums: Option<Vec<f64>> =
                        turned.as_array()?.iter().map(|c| c.as_str().and_then(|t| t.trim().parse::<f64>().ok()).filter(|x| x.is_finite())).collect();
                    Some(nums.map_or(turned, |n| serde_json::json!(n)))
                }),
                Delta => m.dir(v).or_else(|| {
                    let frame = m.first.unwrap_or(m.f.active);
                    m.map_expr(&frame, v, map_vector_expr)
                }),
                Moved => {
                    let frame = m.first.unwrap_or(m.f.active);
                    let xyz = xyz_array(v);
                    let v = xyz.as_ref().unwrap_or(v);
                    match vec3(v) {
                        Some(p) => m.local_point(&frame, p),
                        None => m.map_expr(&frame, v, map_point_expr),
                    }
                }
                Axis => {
                    // A revolve's X, Y or Z is the world's axis (#37646). In a component placed
                    // elsewhere that is a line, taken into its frame as an `{origin, dir}` axis is.
                    let world_line = if matches!(id, "solid.revolve" | SURFACE_REVOLVE_EDIT) && (m.design.is_some() || !is_identity(&m.f.active)) {
                        named_world_axis(v).map(|(_, dir)| serde_json::json!({"origin": pt(Vec3::ZERO), "dir": pt(dir)}))
                    } else {
                        None
                    };
                    let v = world_line.as_ref().unwrap_or(v);
                    // A name, including a component origin key (`o:…/origin/X`), passes
                    // through untouched so the command keeps its persistent reference.
                    // Coil takes a bare direction in vector, expression, or letter form (#21098).
                    // Use its parser to distinguish a direction from a saved axis reference.
                    if crate::params::direction3(v).is_some() || (id == "solid.coil" && crate::cmd::axis_dir_form(v).is_ok()) {
                        m.dir(v)
                    } else if id == "solid.coil" && crate::cmd::axis_expr_form(v).is_ok() {
                        let frame = m.first.unwrap_or(m.f.active);
                        let d = crate::cmd::axis_expr_form(v).ok()?;
                        let turned = m.map_expr(&frame, &serde_json::json!(d.map(|e| e.to_string())), map_dir_expr)?;
                        let nums: Option<Vec<f64>> = turned
                            .as_array()?
                            .iter()
                            .map(|c| c.as_str().and_then(|t| t.trim().parse::<f64>().ok()).filter(|x| x.is_finite()))
                            .collect();
                        Some(nums.map_or(turned, |n| serde_json::json!(n)))
                    } else if let Some(axis) = v.as_object() {
                        let mut axis = axis.clone();
                        // An `{origin, dir}` axis without its origin passes through the world's,
                        // which the component may have moved.
                        let origin = axis.get("origin").cloned().or_else(|| axis.contains_key("dir").then(|| pt(Vec3::ZERO)));
                        // The sketch it turns about is read where the design has its part, not
                        // where the part is shown while its moves are not captured.
                        let pending = m.design;
                        let origin = origin.map(|o| m.designed_point(&o).unwrap_or(o));
                        if let (Some(pending), Some(dir)) = (&pending, axis.get("dir").and_then(crate::params::vec3)) {
                            axis.insert("dir".into(), pt(apply_vector(pending, dir)));
                            m.changed = true;
                        }
                        let mapped = origin.as_ref().and_then(|o| m.make_in(o, false));
                        if let Some(origin) = mapped {
                            axis.insert("origin".into(), origin);
                        } else if pending.is_some()
                            && let Some(origin) = origin
                        {
                            axis.insert("origin".into(), origin);
                            m.changed = true;
                        }
                        if let Some(dir) = axis.get("dir").and_then(crate::params::vec3)
                            && !is_identity(&m.f.active)
                            && let Some(inv) = mat_inverse(&m.f.active)
                        {
                            axis.insert("dir".into(), pt(apply_vector(&inv, dir)));
                            m.changed = true;
                        }
                        Some(Value::Object(axis))
                    } else {
                        None
                    }
                }
                // A shared plane is authored once, in the feature frame. A shared tool-face
                // point is likewise kept in its own body's frame for each target's evaluation.
                Plane if split_face_bodies.is_some() => {
                    let first = m.first.replace(m.f.active);
                    let plane = m.limit(v, None);
                    m.first = first;
                    plane
                }
                ToolFace if split_face_bodies.is_some() => {
                    let first = m.first.take();
                    let tool = m.tool_face(v, v.get("body").and_then(Value::as_str));
                    m.first = first;
                    tool
                }
                Plane => m.limit(v, body.as_deref()),
                UpTo => m.up_to(v, body.as_deref()),
                ToolFace => m.tool_face(v, body.as_deref()),
                Body if id == "solid.scale" => m.scaled_bodies(v),
                Body => m.body(v),
                TargetPoints => {
                    // A Boundary Fill has no target: its cells go with its first tool (or first
                    // live body of `tool_features`).
                    let first = obj.get("tools").and_then(|t| if t.is_string() { Some(t) } else { t.get(0) });
                    let target = obj.get("target").or(first).and_then(Value::as_str).map(str::to_string).or_else(|| {
                        let items: Vec<&Value> = match obj.get("tool_features") {
                            Some(Value::Array(list)) => list.iter().collect(),
                            Some(one @ (Value::Number(_) | Value::String(_))) => vec![one],
                            _ => return None,
                        };
                        let live = s.model.state();
                        let st = input.unwrap_or(&live);
                        for v in items {
                            let feat = match v {
                                Value::Number(n) => n.as_u64().and_then(|id| s.doc.feature(id)),
                                Value::String(name) => s.doc.find_feature(name),
                                _ => None,
                            };
                            if let Some(f) = feat
                                && !f.suppressed
                                && let Some(name) = st.feature_body_names(f.id).into_iter().next()
                            {
                                return Some(name.to_string());
                            }
                        }
                        None
                    });
                    let frame =
                        target.as_deref().and_then(|t| m.f.bodies(s).iter().find(|(world, own, _)| world == t || own == t).map(|(.., frame)| *frame));
                    frame.and_then(|frame| m.points_in(&frame, v))
                }
                BodyPoint => body.as_deref().and_then(|name| {
                    let point = crate::params::vec3(v)?;
                    let frame = m.f.bodies(s).iter().find(|(world, _, _)| world == name).map(|(.., frame)| *frame)?;
                    m.local_point(&frame, point)
                }),
                ActivePicks => {
                    // Found as the feature's own picks are, in the active component's frame.
                    let keep = m.f.sketch;
                    m.f.sketch = m.f.active;
                    m.here = true;
                    let r = m.picks(v, None);
                    m.here = false;
                    m.f.sketch = keep;
                    r
                }
                HerePlanes => v.as_array().map(|planes| {
                    Value::Array(
                        planes
                            .iter()
                            .map(|plane| {
                                let Some(fields) = plane.as_object() else { return plane.clone() };
                                if fields.contains_key("saved_plane") {
                                    return plane.clone();
                                }
                                let mut fields = fields.clone();
                                fields.entry("origin").or_insert_with(|| pt(Vec3::ZERO));
                                let explicit = Value::Object(fields);
                                m.active_plane(&explicit).unwrap_or(explicit)
                            })
                            .collect(),
                    )
                }),
                Here | HerePlane => {
                    // A new sketch or canvas goes into the active component.
                    let keep = m.f.sketch;
                    if *kind == HerePlane {
                        m.f.sketch = m.f.active;
                    }
                    m.here = true;
                    // Body names stay: the sketch's view of the model keeps them.
                    // A plane whose origin has length expressions (#8192) is mapped without
                    // evaluating them: the origin stays expressions, written in the frame.
                    let expressed = v.get("origin").and_then(Value::as_array).is_some_and(|a| a.iter().any(Value::is_string));
                    let r = if *kind == HerePlane { if expressed { m.expressed_plane(v) } else { m.plane(v) } } else { m.picks(v, None) };
                    m.here = false;
                    m.f.sketch = keep;
                    r
                }
            };
            if let Some(n) = new {
                out.insert((*k).to_string(), n);
            }
        }
    }
    m.changed.then_some(Value::Object(out))
}

/// The key under which `timeline.redefine`'s mapped params name the saved values to keep (`at`)
/// and say what the reply's `warning` must (`warning`).
pub(crate) const KEPT_VECTORS: &str = "_kept_vectors";

/// The axes, directions, origins and translations of command `cmd` that `timeline.redefine` reads
/// in the world while the feature saves them in its component: where each is in the parameters,
/// where in the saved definition (as `timeline.inspect` prints it), and whether it is a point.
fn world_vectors(cmd: &str) -> &'static [(&'static str, &'static str, bool)] {
    match cmd {
        "solid.revolve" | "surface.revolve" => &[("/axis/origin", "/axis/origin", true), ("/axis/dir", "/axis/dir", false)],
        "solid.coil" => &[("/axis/origin", "/axis_ref/origin", true), ("/axis/dir", "/axis_ref/dir", false)],
        "solid.move" | TRANSFORM_FACE => &[("/translate", "/translate", false), ("/axis", "/rotate_axis", false), ("/origin", "/origin", true)],
        "solid.pattern.circular" => &[("/axis/origin", "/pattern/origin", true), ("/axis/dir", "/pattern/axis", false)],
        "solid.pattern.rectangular" => &[("/dir1", "/pattern/dir1", false), ("/dir2", "/pattern/dir2", false)],
        "solid.hole" | "sheet.hardware" | "solid.split_face" | "surface.ruled" => &[("/direction", "/direction", false)],
        "surface.morph" => &[("/direction", "/projection/dir", false)],
        "solid.sweep" | "surface.sweep" => {
            &[("/orientation", "/orientation/direction", false), ("/orientation/direction", "/orientation/direction", false)]
        }
        "solid.draft" | "solid.rib" | "solid.web" => &[("/pull", "/pull", false)],
        "solid.dogbone" => &[("/along", "/along", false)],
        "plastic.boss" | "plastic.snap_fit" | "plastic.rest" => {
            &[("/direction", "/direction", false), ("/hook", "/hook", false), ("/along", "/along", false)]
        }
        _ => &[],
    }
}

/// A saved value to keep through a redefine: where the parameter is, what the command is given for
/// it, and where the saved definition has it.
struct KeptVector {
    param: &'static str,
    value: Value,
    saved: &'static str,
}

/// What [`read_vectors`] decides: the values to keep, and what to tell the caller.
#[derive(Default)]
struct ReadVectors {
    kept: Vec<KeptVector>,
    warning: Option<String>,
}

impl ReadVectors {
    fn is_empty(&self) -> bool {
        self.kept.is_empty() && self.warning.is_none()
    }
}

/// A point or vector as given or saved, each coordinate a number or an expression.
fn evaluated(s: &Session, v: &Value) -> Option<Vec3> {
    let expr: solidcraft_doc::PointExpr = serde_json::from_value::<[Value; 3]>(v.clone())
        .ok()?
        .map(|c| solidcraft_doc::Expr::new(c.as_str().map_or_else(|| c.to_string(), str::to_string)));
    s.doc.eval_point(&expr).ok()
}

/// Whether `a` and `b` are within 1e-9 of each other.
fn nearly(a: Vec3, b: Vec3) -> bool {
    cad_geom::loop_flatten::within(a, b, 1e-9)
}

/// What the reply says of the vectors whose two readings differ: those `kept` as saved, and those
/// only nearly equal to the saved ones, so `rounded` and read in the world.
fn vectors_warning(kept: &[&str], rounded: &[&str]) -> Option<String> {
    let names = |list: &[&str]| list.iter().map(|p| format!("`{}`", p.trim_start_matches('/').replace('/', "."))).collect::<Vec<_>>().join(", ");
    let kept = (!kept.is_empty()).then(|| {
        format!(
            "Kept as saved, matching the component's coordinates as timeline.inspect prints them: {}. `world: true` reads them in the world",
            names(kept)
        )
    });
    let rounded = (!rounded.is_empty()).then(|| {
        format!(
            "Read in the world, though within 1e-9 of the saved numbers: {}. The exact numbers timeline.inspect prints keep the saved value",
            names(rounded)
        )
    });
    [kept, rounded].into_iter().flatten().reduce(|a, b| format!("{a}. {b}"))
}

/// The vectors of `params` (`timeline.redefine`'s own, unmapped) equal to what `kind` saves, each
/// decided on its own, with a warning where the component's placement makes the choice matter.
/// `world: true` says every value is a world one (the Edit Feature windows).
fn read_vectors(s: &Session, cmd: &str, kind: &solidcraft_doc::FeatureKind, params: &Value, frame: &Mat) -> ReadVectors {
    let rows = world_vectors(cmd);
    if rows.is_empty() || params.get("world").and_then(Value::as_bool) == Some(true) {
        return ReadVectors::default();
    }
    let (Ok(saved), Some(inner)) = (serde_json::to_value(kind), params.get("params")) else { return ReadVectors::default() };
    // The pattern, the sweeps and these surfaces take their vectors from the world into the
    // component themselves, after this mapping.
    let constructor_maps = matches!(cmd, "solid.pattern.rectangular" | "solid.pattern.circular" | "solid.sweep") || picks_stay_world(cmd);
    let mut kept = Vec::new();
    let (mut told, mut rounded) = (Vec::new(), Vec::new());
    for &(param, at, point) in rows {
        let Some(given) = inner.pointer(param) else { continue };
        let given = xyz_array(given).unwrap_or_else(|| given.clone());
        let Some(stored) = saved.pointer(at) else { continue };
        // Where the component's placement takes the saved value: the two readings of the same
        // numbers differ only if that is somewhere else.
        let was = evaluated(s, stored);
        let differs = was.is_some_and(|v| !nearly(v, if point { apply_point(frame, v) } else { apply_vector(frame, v) }));
        if !same_coordinates(&given, stored) {
            if differs && evaluated(s, &given).zip(was).is_some_and(|(g, w)| nearly(g, w)) {
                rounded.push(param);
            }
            continue;
        }
        let value = if !constructor_maps {
            Some(given)
        } else if point {
            was.map(|p| pt(apply_point(frame, p)))
        } else {
            vec3(stored).map(|v| pt(apply_vector(frame, v)))
        };
        let Some(value) = value else { continue };
        if differs {
            told.push(param);
        }
        kept.push(KeptVector { param, value, saved: at });
    }
    ReadVectors { kept, warning: vectors_warning(&told, &rounded) }
}

/// Put the kept values into the mapped `inner` params, and name them for `timeline.redefine`,
/// which keeps the saved definition of each exactly.
fn keep_vectors(inner: &mut Value, read: ReadVectors) {
    if read.is_empty() {
        return;
    }
    let mut names = Vec::new();
    for k in read.kept {
        if let Some(slot) = inner.pointer_mut(k.param) {
            *slot = k.value;
            names.push(Value::from(k.saved));
        }
    }
    if let Some(o) = inner.as_object_mut() {
        o.insert(KEPT_VECTORS.into(), serde_json::json!({"at": names, "warning": read.warning}));
    }
}

/// A placement point as saved: a plain number stays a number, an expression is its text.
fn placement_point(p: &solidcraft_doc::PointExpr) -> Value {
    Value::Array(
        p.iter()
            .map(|e| e.as_str().trim().parse::<f64>().ok().filter(|x| x.is_finite()).map_or_else(|| Value::from(e.as_str()), Value::from))
            .collect(),
    )
}

/// A primitive's saved placement inputs (and the point a Scale grows about), in its
/// component's frame, for redefining it with `cmd`.
fn primitive_placement(kind: &solidcraft_doc::FeatureKind, cmd: &str) -> Vec<(&'static str, Value)> {
    use solidcraft_doc::FeatureKind as Feature;
    let point = placement_point;
    match (kind, cmd) {
        (Feature::Box { corner, centred, .. }, "solid.box") => vec![(if *centred { "center" } else { "corner" }, point(corner))],
        (Feature::Sphere { center, .. }, "solid.sphere") | (Feature::Torus { center, .. }, "solid.torus") => vec![("center", point(center))],
        (Feature::Wedge { corner, .. }, "solid.wedge") => vec![("corner", point(corner))],
        (Feature::Cylinder { base, axis, .. }, "solid.cylinder") => vec![("base", point(base)), ("axis", point(axis))],
        (Feature::Coil { base, axis, .. }, "solid.coil") => vec![("base", point(base)), ("axis", point(axis))],
        // A cell grid's anchor: a point of its component's space, as saved.
        (Feature::CellGrid { anchor: Some(anchor), .. }, "solid.cell_grid") => vec![("anchor", point(anchor))],
        (Feature::Cone { base, axis, .. }, "solid.cone") => vec![("base", point(base)), ("axis", point(axis))],
        // A fold or jog given by two points, as saved in its sheet's frame.
        (Feature::SheetFold { curve: None, a, b, .. }, "sheet.fold") | (Feature::SheetJog { curve: None, a, b, .. }, "sheet.jog") => {
            vec![("points", Value::Array(vec![pt(a.0), pt(b.0)]))]
        }
        // What a Scale grows about when it keeps no reference to follow: its saved point.
        (Feature::Scale { origin, about: None, .. }, "solid.scale") => vec![("origin", pt(origin.0))],
        _ => Vec::new(),
    }
}

/// The reference edges and circles a cylinder, a cone or a hole keeps, as saved, when `cmd`
/// edits it.
fn saved_references<'a>(kind: &'a solidcraft_doc::FeatureKind, cmd: &str) -> &'a [solidcraft_doc::HoleReference] {
    use solidcraft_doc::FeatureKind as Feature;
    match (kind, cmd) {
        (Feature::Cylinder { references, .. }, "solid.cylinder")
        | (Feature::Cone { references, .. }, "solid.cone")
        | (Feature::Hole { references, .. }, "solid.hole") => references,
        _ => &[],
    }
}

/// Do two coordinate lists hold the same values (`0` and `0.0` and `"0"` alike, expressions
/// by their text)?
fn same_coordinates(a: &Value, b: &Value) -> bool {
    // A bare number is millimetres, and a form shows it as `10 mm`: the same value.
    let number = |v: &Value| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().strip_suffix("mm").unwrap_or(s).trim().parse::<f64>().ok()));
    match (a.as_array(), b.as_array()) {
        (Some(a), Some(b)) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|(x, y)| match (number(x), number(y)) {
                    (Some(x), Some(y)) => x == y,
                    _ if x.is_array() => same_coordinates(x, y),
                    _ => x.as_str().map(str::trim).is_some_and(|x| Some(x) == y.as_str().map(str::trim)),
                })
        }
        _ => false,
    }
}

#[cfg(test)]
#[path = "frames_tests.rs"]
mod tests;

/// What a `solid.move` of the placed model moves as placements (#4768). A part placed more than
/// once (an imported assembly's screws or fan corners) is one body: moving it once per placement
/// listed moved it that many times, each placement turning the move its own way, so the copies
/// flew apart. When `bodies` name one part through two or more placements, each listed body's
/// placement is moved instead, in the world, as `occurrence.move` moves it. A placement held by
/// a rigid group (an imported assembly) moves with the outermost placement that holds it, and one
/// inside another placement being moved is not moved again. Bodies of the root component, which
/// have no placement, are moved as bodies (`bodies`). `None`: an ordinary move of bodies (no part
/// named through two placements, or a copy).
pub(crate) struct PlacementMove {
    /// Occurrence paths (root first) to move.
    pub paths: Vec<Vec<u64>>,
    /// Root-component bodies listed, moved as bodies.
    pub bodies: Vec<String>,
}

pub(crate) fn placements_moved(s: &Session, params: &Value) -> Option<PlacementMove> {
    if params.get("copy").and_then(Value::as_bool) == Some(true) || !placed(s) || has_body_features(params) {
        return None;
    }
    let names: Vec<&str> = params.get("bodies")?.as_array()?.iter().filter_map(Value::as_str).collect();
    let st = s.model.state();
    let doc = s.placed_document();
    let frames = doc.body_frames_with_source(&st);
    let listed: Vec<&(String, String, u64, Vec<u64>, Mat)> = names.iter().filter_map(|n| frames.iter().find(|f| f.0 == *n)).collect();
    // One part (a component's body) named through two different placements.
    let repeated = listed.iter().enumerate().any(|(i, a)| listed[..i].iter().any(|b| b.1 == a.1 && b.2 == a.2 && b.3 != a.3));
    if !repeated {
        return None;
    }
    let mut paths: Vec<Vec<u64>> = Vec::new();
    let mut bodies = Vec::new();
    for (world, _, _, path, _) in listed {
        if path.is_empty() {
            bodies.push(world.clone());
            continue;
        }
        // Up through the rigid groups that hold it (as `occurrence.move` asks for).
        let mut k = path.len();
        while k > 1 && path.get(k - 1).is_some_and(|o| s.held_by_rigid_group(*o).is_some()) {
            k -= 1;
        }
        let target = path[..k].to_vec();
        if !paths.contains(&target) {
            paths.push(target);
        }
    }
    // A placement inside another one being moved goes with it.
    let all = paths.clone();
    paths.retain(|p| !all.iter().any(|q| q.len() < p.len() && p.starts_with(q)));
    Some(PlacementMove { paths, bodies })
}

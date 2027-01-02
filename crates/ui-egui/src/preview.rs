//! Live operation previews. While a feature dialog is open, its commands are evaluated on a
//! scratch copy of the session ([`solidcraft_engine::Session::preview`]), off the UI thread
//! where threads exist, and the result is drawn in place of the bodies it changes: new surface
//! tinted (unless Graphics' Tint new surface in a preview is off, when a changed body is drawn
//! as itself), and where material is removed, the faces that cut it in red. The last good
//! preview stays up while the next one computes; once the current inputs make the feature fail,
//! nothing is previewed and the error shows in the dialog (#3254).
//! Nothing here touches the document or the undo history.
//!
//! A feature that adds or removes a tool body (join, cut, intersect) shows only its tool. That
//! is all its preview builds: its boolean, which can take seconds (a text joined onto a part),
//! runs once, on OK, and an error it finds shows then, the dialog staying open. A Join the
//! window's operation check evaluated ahead ([`crate::op_auto`]) shows as the joined body once
//! that is done, taken from that evaluation (no second boolean), and OK takes it too (T-4536).
//! Until then, and again while the Join of inputs since changed runs, the tool shows. The joined
//! body is drawn lit where the view lights the body it stands in for (a Target Body), so the two
//! pictures look alike and the body doesn't flash at every change of the inputs.
//!
//! A combine, whose tools already exist, shows its result selected: a join as the joined body,
//! a cut with its tools red, an intersect with the tools' material it drops yellow.
//! A Mirror shows separate or touching copies as green see-through ghosts. When the plane crosses a body,
//! Join shows the resulting solid, including any recess the union fills.

use cad_geom::det::DetMath;
use solidcraft_engine::geom::prelude::*;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_engine::Session;
use solidcraft_engine::cmd::MirrorContact;
use solidcraft_engine::doc::display_quality::{self, DisplayQuality};
use solidcraft_engine::doc::progress::Progress;
use solidcraft_engine::doc::{IDENTITY, ModelBody, ModelState};
use solidcraft_engine::geom::{Aabb3, Mesh};
use solidcraft_engine::kernel::history::Change;

use crate::SolveApp;
use crate::gpu::{GpuScene, SceneSlot};
use crate::viewport::ShadedEdges;
use solidcraft_theme::Tokens;

#[cfg(any(target_arch = "wasm32", test))]
mod browser_gear;
#[cfg(target_arch = "wasm32")]
pub use browser_gear::{BrowserGearOutcome, BrowserGearPreview};

/// Colours a preview is drawn with (straight sRGBA).
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Colors {
    pub body: [u8; 4],
    /// The tool a join, cut or intersect adds, a datum plane a preview creates, and, where the
    /// preference asks for it (`tint_new`), the surface a feature adds to a body it changes.
    pub added: [u8; 4],
    /// A body the preview creates (New Body), so it doesn't look like a join.
    pub new_body: [u8; 4],
    pub removed: [u8; 4],
    /// The tools' material an intersect drops: the New Body yellow, as see-through as removed
    /// material.
    pub lost: [u8; 4],
    /// A selected body: what a combine makes of its target, which stays picked until OK.
    pub selected: [u8; 4],
    /// A Mirror's copies: the proposed-geometry green, as see-through as removed material.
    pub mirrored: [u8; 4],
    pub edge: [u8; 4],
    /// Whether a moved component's old place is drawn as a ghost (Drive Joints' Show ghost).
    pub ghost: bool,
    /// Whether the surface a feature adds to a body it changes is drawn in the added colour
    /// (Graphics' Tint new surface in a preview). Off: that body is drawn as itself, and which
    /// of its faces are new is never worked out.
    pub tint_new: bool,
    /// Whether removed material is shown in the cut colour (Graphics' Show removed material in
    /// red): the faces a feature cuts into a body it changes, drawn red, and the ghost of a body
    /// it removes. Off: those faces are drawn as the rest of the new surface and the ghost is left
    /// out, so only outlines are drawn. A combine's ghosts always show.
    pub cut_tint: bool,
    /// Whether a body that lost volume shows its new faces in the cut colour, and a body the
    /// preview removes is drawn as a ghost. Off (Scale): only the new body shows, in its own
    /// colour, so a smaller result is never tinted as cut.
    pub replaced_ghost: bool,
    /// Whether bodies the preview creates are drawn see-through, in `new_body` and its alpha
    /// (Ghost Frame Members: this Frame Member's own new members, #15705).
    pub glass_new: bool,
    /// The view's display style (`app.ui.visual_style`: 0 shaded with edges, 1 shaded, 2
    /// wireframe, 3 shaded with hidden edges, 4 shaded with sharp edges, 5 shaded with faint tangents).
    /// In wireframe, a Move draws the moving body by its edges alone (`move_preview`),
    /// with no faces (where it has edges) and no ghost, so what is
    /// behind it stays in sight to align with. A part a joint poses is drawn in the style
    /// whatever it is ([`build_motion`]), as the view draws it before and after (#32861).
    pub style: u8,
    /// A posed part's edges in wireframe, and its edges behind the model in shaded with hidden
    /// edges: the colours the view draws bodies' edges in for those styles
    /// (`viewport::body_scene`). Read from the theme here, on the window's thread: the preview is
    /// built on a worker thread, which has the theme's defaults, not the user's theme.
    pub wire_edge: [u8; 4],
    pub hidden_edge: [u8; 4],
}

impl Colors {
    pub fn from_tokens(t: &Tokens) -> Colors {
        let c = |c: egui::Color32| c.to_srgba_unmultiplied();
        Colors {
            body: c(t.body),
            added: c(t.preview_add),
            new_body: c(t.preview_new),
            removed: c(t.preview_cut),
            lost: {
                let ([r, g, b, _], [.., a]) = (c(t.preview_new), c(t.preview_cut));
                [r, g, b, a]
            },
            selected: c(t.body_selected),
            mirrored: {
                let ([r, g, b, _], [.., a]) = (c(t.preview_sketch), c(t.preview_cut));
                [r, g, b, a]
            },
            edge: c(t.body_edge),
            ghost: true,
            tint_new: true,
            cut_tint: true,
            replaced_ghost: true,
            glass_new: false,
            style: 0,
            // The view's side, not `t`'s window text (#34528).
            wire_edge: c(crate::viewport::wire_ink()),
            hidden_edge: c(crate::viewport::wire_ink().gamma_multiply(0.35)),
        }
    }

    /// The view style is wireframe: bodies are drawn by their edges alone.
    pub fn wireframe(&self) -> bool {
        self.style == 2
    }

    /// A preview keeps its outlines, but omits tangent joins when the view shows only sharp edges.
    pub(crate) fn shaded_edges(&self) -> ShadedEdges {
        ShadedEdges::from_style(self.style)
    }

    fn for_tool(t: &Tokens, tab: &str, active: bool) -> Colors {
        let mut colors = Self::from_tokens(t);
        let accent = crate::workspace::tab_accent(t, tab);
        if active && accent.color != t.accent {
            colors.added = accent.color.to_srgba_unmultiplied();
            colors.new_body = t.body.lerp_to_gamma(accent.color, 0.45).to_srgba_unmultiplied();
        }
        // Removed material retains its warning colour and opacity.
        colors
    }
}

/// A construction plane the preview makes or moves (see [`Built::planes`]).
#[derive(Clone, Debug)]
pub struct PreviewPlane {
    /// The plane's feature: an edited plane keeps the size it was given.
    pub feature: u64,
    pub plane: cad_values::Plane,
    /// The rectangle, in the plane's own coordinates, that covers the face it is made from.
    pub face: Option<solidcraft_engine::geom::Aabb2>,
    pub color: [u8; 4],
    /// The view draws the plane itself while the preview is shown, if it is not hidden: see
    /// [`mark_drawn_planes`].
    pub drawn: bool,
}

pub struct SketchPreview {
    pub sketch: std::sync::Arc<solidcraft_engine::doc::SolvedSketch>,
    pub curves: Vec<usize>,
    pub points: Vec<usize>,
    /// The drawn 3D curves that are new or changed (a Fillet on two 3D lines, #21319).
    pub wires: Vec<usize>,
}

/// The two flange panels of a corner in the actual computed preview mesh.
pub struct FlangeCornerFaces {
    pub sources: [solidcraft_engine::doc::SheetEdgeName; 2],
    pub body: String,
    pub mesh: Arc<Mesh>,
    pub faces: [Vec<usize>; 2],
}

/// A computed preview: the scene to draw and the bodies it stands in for.
pub struct Built {
    pub interaction: Option<JointInteraction>,
    pub scene: GpuScene,
    pub sketches: Vec<SketchPreview>,
    pub replaced: Vec<String>,
    /// What hovering a body of `replaced` outlines, by its name: the shape the preview draws for
    /// it. A combine's target (and a join's tools) outline its result; a tool it ghosts, its own
    /// shape. A body with none is not lit, its old faces fighting with the preview.
    pub outlines: Vec<(String, Arc<Mesh>)>,
    /// Why the feature failed, when the scene only shows its tool body.
    pub error: Option<String>,
    /// The faces the feature refused, grouped by why, when `error` is such a refusal: the
    /// dialog lists them and lights the one under the pointer.
    pub refused: Option<Arc<solidcraft_engine::doc::RefusedFaces>>,
    /// What the feature says about itself when it builds without failing (a warning of its
    /// reply): the sheet metal hardware dialog shows it.
    pub warning: Option<String>,
    /// The bodies a Combine that cuts, or a Pattern or Mirror of cuts, leaves a closed cavity in
    /// ([`PreviewState::sealed`]).
    pub sealed: Vec<String>,
    /// What a previewed blind hole says when it goes right through ([`solidcraft_engine::doc::FeatureResult::hole_past_body_note`]),
    /// and what a hole asked to leave a least wall warns of: the Hole window shows it.
    pub hole_past_body: Option<String>,
    /// How a previewed boundary surface meets the faces beside its sides with tangent or curvature
    /// continuity ([`solidcraft_engine::doc::Model::boundary_sides`]): its window shows each.
    pub boundary_sides: Vec<solidcraft_engine::doc::BoundarySide>,
    /// Extent of what the preview shows (the view's depth range must cover it).
    pub bounds: Aabb3,
    /// The smallest and largest radius a fillet used when it reduced one too large for its edges
    /// (`fit: reduce`).
    pub applied: Option<(f64, f64)>,
    /// The radius spline of each edge a fillet tapered (`fit: taper`), with a point on the edge.
    pub tapered: Vec<(Vec3, solidcraft_engine::kernel::Taper)>,
    /// The faces a previewed Delete Face deletes beyond its pick: `scene` marks them on the body
    /// as it was, and the dialog says so.
    pub grown: Option<solidcraft_engine::doc::GrownFaces>,
    /// The reply of a previewed drive that stopped short of the asked values (the dialog says
    /// where and why, in the UI's language).
    pub stopped: Option<serde_json::Value>,
    /// For a Mirror of bodies: whether a copy meets the body it was made from, with the key of
    /// the bodies and plane it was worked out for ([`mirror_key`]).
    pub mirror_meets: Option<(u64, bool)>,
    /// Construction points the previewed feature makes or moves: the view marks each one, sized
    /// to the view like the model's construction points (#17154).
    pub points: Vec<Vec3>,
    /// The construction planes the previewed feature makes or moves: the view draws each where and
    /// as large as it will draw the plane once it is made (#35251), and a plane's dialog draws an
    /// arrow for each, so Reverse normal shows which way it turns it (#30164).
    pub planes: Vec<PreviewPlane>,
    /// The construction axes the previewed feature makes or moves, each as a point on it and its
    /// direction: the view draws each as an axis is drawn, so an axis's dialog shows where its
    /// axis will run, as a plane's shows its plane, with an arrow at its head (#30164).
    pub axes: Vec<(Vec3, Vec3)>,
    /// The reply of a previewed assembly constraint (`dof`, `conflicts`): the Constrain dialog says
    /// how free the part is with the constraint it shows. For a Combine with a placement, how free
    /// it leaves the tool (`{"dof": n}` or `{"error"}`), for the Combine dialog's line.
    pub placed: Option<serde_json::Value>,
    /// Source-rim pairs offered by the evaluated flange command.
    pub flange_corners: Vec<[solidcraft_engine::doc::SheetEdgeName; 2]>,
    /// Current mesh faces for those source-rim pairs.
    pub flange_faces: Vec<FlangeCornerFaces>,
    /// The plate bodies an Endplate Connector's report names, with their preview meshes: hovering
    /// a Member Ends row lights its end's plate.
    pub plates: Vec<(String, Arc<Mesh>)>,
    /// The bodies of a previewed Frame Member, with their member ids and meshes
    /// ([`crate::dialogs_frame::member_bodies`]): a Path row and its member light together.
    pub members: Vec<(String, String, Arc<Mesh>)>,
    /// The reply of a previewed feature whose dialog reports on it (a Tab and Slot's
    /// `plate_joints`, `tabs`, `skipped`): the dialog's summary lines.
    pub report: Option<serde_json::Value>,
    /// Bodies the preview only moves, drawn moved on the GPU instead of built where they land
    /// (a Move). `scene` is not read then.
    pub layer: Option<Layer>,
    /// The joints the preview posed, with their effective values now: the ones it drove and the
    /// ones it moved (a motion link's follower, a joint a closed loop moved). Empty when the
    /// preview posed no joint.
    pub joints: Vec<solidcraft_engine::schema::joints::ReachedJoint>,
    /// The last view command from a previewed plugin run, applied with its first drawn result.
    pub plugin_view: Option<Value>,
    /// An Align's move of its bodies in the world: the preview eases them there (#21331).
    pub align_motion: Option<solidcraft_engine::doc::Mat>,
    /// Each body an Align moves, with its move in the world (`dialogs_align::shown_moves`).
    pub align_moves: Vec<(String, solidcraft_engine::doc::Mat)>,
    /// The box of each body the ground shadow lies under in place of the `replaced` ones
    /// (#40987): the bodies the preview draws, not its ghosts. `None`: the preview doesn't say
    /// (a tool shown alone), and the design's bodies keep their shadows.
    pub casts: Option<Vec<Aabb3>>,
    /// The members of a previewed Frame Member (`dialogs_frame::centrelines`).
    pub centrelines: Vec<crate::dialogs_frame::Centreline>,
    /// Display points of the adapted Surface Loft guide, in each shown placement.
    pub loft_guides: Vec<Vec<Vec3>>,
    /// The cable routes of the solved pose; `None` leaves the model's own lines in view.
    pub routes: Option<Vec<(String, Vec<Vec3>)>>,
    /// The model the preview evaluated, with the commands it ran and the design's revision: OK
    /// takes its build of a round or chamfer and only checks it (#27101).
    pub evaluated: Option<Evaluation>,
    /// The checks of a previewed Joint Plate (`dialogs_frame::joint_plate_checks`).
    pub joint_plate_checks: Option<Vec<solidcraft_engine::doc::joint_plate::Check>>,
    /// The preview plate (and packer) body names of a previewed Joint Plate, grouped by ticked
    /// joint index (`0..n_ticked`). Their meshes live in `plates`.
    pub joint_plate_groups: Vec<(usize, Vec<String>)>,
    /// The preview meshes of frame tubes modified (drilled) by a previewed Joint Plate, so
    /// hovering a Member Reach row can light the live previewed tube.
    pub joint_plate_tubes: Vec<(String, Arc<Mesh>)>,
}

/// A preview's evaluation ([`Built::evaluated`]).
#[derive(Clone, Debug)]
pub struct Evaluation {
    pub cmds: Vec<(String, Value)>,
    pub revision: u64,
    pub model: solidcraft_engine::Evaluated,
    trim_pieces: Vec<TrimPiece>,
    /// The whole computation of `cmds`, checked, for OK to take over ([`PreviewState::ready_for`]).
    ready: Ready,
}

/// A computation OK takes over, once.
#[derive(Clone, Default)]
struct Ready(Arc<Mutex<Option<solidcraft_engine::ComputedCommands>>>);

impl std::fmt::Debug for Ready {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ready")
    }
}

/// Whether the preview of `cmds` runs what OK runs, checks and all, so that OK has nothing left to compute: a weld-on part with its joints and
/// its weld costs far more than the check of its small solid.
fn ready_for_ok(cmds: &[(String, Value)]) -> bool {
    !cmds.is_empty() && cmds.iter().all(|(id, _)| matches!(id.as_str(), "weld.part.place" | "weld.part.edit"))
}

/// An exact trim choice, with display meshes for each placed copy of the piece.
#[derive(Clone, Debug)]
pub(crate) struct TrimPiece {
    pub name: String,
    pub piece: solidcraft_engine::doc::PlaneTrimPiece,
    /// The edited split keeps this piece if its choice is left as it is.
    pub kept: bool,
    bodies: Vec<TrimPieceBody>,
}

#[derive(Clone, Debug)]
struct TrimPieceBody {
    name: String,
    mesh: Arc<Mesh>,
    bounds: Aabb3,
}

/// The solved joint pose a preview shows: the joints it posed, with what posed them and the
/// generation that counts the completed poses.
#[derive(Clone, Debug)]
pub struct JointPose {
    /// What posed it: the command that opened the preview (`None`: nothing named it).
    pub source: Option<&'static str>,
    /// The generation of the completed pose: each pose applied to the preview a new one.
    pub generation: u64,
    /// The joints the pose posed, with their effective values now.
    pub joints: Vec<solidcraft_engine::schema::joints::ReachedJoint>,
}

/// What a preview only moves, as a layer of its own ([`crate::gpu::MovingLayer`]): scenes built
/// once where the bodies stand and one rigid motion, so a change of the motion builds and
/// uploads nothing.
pub struct Layer {
    /// Names the scenes: everything they are built from.
    pub key: u64,
    /// What stays where it is (the ghost of where the bodies were), then what moves; `None`
    /// when the preview already shows the scenes of `key` ([`PreviewState::layer_shown`]).
    pub scenes: Option<(GpuScene, GpuScene)>,
    /// From where the moving scene was built to where it is drawn.
    pub motion: solidcraft_engine::doc::Mat,
}

type Job = Result<Built, String>;

/// What the preview worker sends back: the built scene or error, and whether a refusal came from
/// a fast preview pass that was not retried certified (`EngineError::is_unretried`, #29568), or is
/// final but for a size it can name (`EngineError::is_size_unsearched`, #36093).
pub(crate) struct WorkerResult {
    job: Job,
    unretried: bool,
    size_unsearched: bool,
}

impl WorkerResult {
    fn settled(job: Job) -> Self {
        Self { job, unretried: false, size_unsearched: false }
    }

    fn err(error: solidcraft_engine::EngineError) -> Self {
        Self::refused(Err(error.to_string()), &error)
    }

    /// `job`, which shows the refusal `error`.
    fn refused(job: Job, error: &solidcraft_engine::EngineError) -> Self {
        Self { job, unretried: error.is_unretried(), size_unsearched: error.is_size_unsearched() }
    }
}

/// Set in the keys of the scenes a [`Layer`] moves (see [`PreviewState::moving_layer`]).
const LAYER_KEYS: u64 = 1 << 63;

/// How many obsolete preview jobs may still run, left behind for newer inputs (#7167). Beyond
/// them, a new job waits for the running one as before, so a quick series of picks keeps at
/// most this many kernel computations going beside the current one.
const DETACHED: usize = 2;

/// How long a joint pose for a slider value since moved past may keep computing (#14264), and a
/// loft for a connector or end arrow since dragged on. Past it, the job is cancelled and the
/// latest value starts, so only the latest keeps computing: a loft the kernel takes seconds to
/// refuse (walls that may fold) no longer holds the preview back while the drag goes on.
const STALE_MOTION_MS: f64 = 500.0;

/// How long a plugin dialog's inputs stay unchanged before its preview runs (#22297). A plugin
/// preview runs the whole entry, which can take seconds: a quick series of changes costs one run.
const PLUGIN_QUIET_MS: f64 = 300.0;

/// How long inputs with an unretried fast-preview refusal stay unchanged before the preview
/// retries them certified (#29568): a quick drag or typed prefix skips the second run (T-4536),
/// while inputs that have stood still show what OK builds.
const CERTIFY_QUIET_MS: f64 = 250.0;

/// Picking and feedback use the same placed geometry as the joint preview. The inverse
/// placement maps a primary re-pick back to where the part shows without the preview.
pub struct JointInteraction {
    pub source_revision: u64,
    /// The solver's actual fixed roots, including its implicit root for a floating assembly.
    pub fixed_occurrences: Vec<u64>,
    pub document: std::sync::Arc<solidcraft_engine::doc::Document>,
    pub state: std::sync::Arc<ModelState>,
    pub to_document: std::collections::HashMap<String, solidcraft_engine::doc::Mat>,
}

#[derive(Default)]
struct PreviewWork {
    line_corner: Option<Arc<crate::sketch_line_arc::LineCorner>>,
    progress: Arc<Progress>,
    /// The design's revision the commands run on ([`Evaluation::revision`]).
    revision: u64,
    fallback: Option<Vec<(String, Value)>>,
    /// The commands are a Join the window's check already evaluated: their whole result, not
    /// only the tool, taken from that evaluation ([`joined_ahead`]), with the bodies the view
    /// lights (picked, or the window's Target Bodies), whose stand-ins are drawn lit as well.
    joined: Option<Vec<String>>,
    /// Second pass after an unretried fast-preview refusal, which runs certified directly (#29568),
    /// or after a final one that left out the size it can name, which runs as OK does (#36093).
    second_pass: bool,
}

/// Align's eased move (#21331): its bodies shown going from where they were shown (`from`, a
/// move in the world) to where the preview puts them (`to`), over [`ALIGN_EASE_MS`] from `start`;
/// `built` is the preview shown once there.
struct AlignEase {
    key: u64,
    start: f64,
    from: solidcraft_engine::doc::Mat,
    to: solidcraft_engine::doc::Mat,
    /// The Match frames picks `built` was computed for: the shown ones from its first step on.
    picks: Option<Box<crate::dialogs_align::frames::Picks>>,
    built: Built,
}

/// How long Align's eased move takes: quick, never slow.
const ALIGN_EASE_MS: f64 = 200.0;

#[derive(Default)]
pub struct PreviewState {
    #[cfg(target_arch = "wasm32")]
    browser_gear: browser_gear::State,
    /// Align or Joint's eased move in progress, and the move its bodies are shown at now.
    ease_placement: bool,
    align_ease: Option<AlignEase>,
    align_pose: Option<solidcraft_engine::doc::Mat>,
    /// The move of each body the shown Align moves, for one that is not eased.
    align_moves: Vec<(String, solidcraft_engine::doc::Mat)>,
    pub interaction: Option<JointInteraction>,
    retain_joint_pose: bool,
    frame_picks: Option<Box<crate::dialogs_align::frames::Picks>>,
    shown_frame_picks: Option<Box<crate::dialogs_align::frames::Picks>>,
    /// Key of the commands whose result (or error) is shown.
    shown_key: Option<u64>,
    running: Option<(u64, Receiver<WorkerResult>)>,
    /// Asks the running job to stop between features once it is obsolete.
    running_progress: Option<Arc<Progress>>,
    /// Jobs left behind for inputs that changed to another setup (#7167): asked to stop, their
    /// results are dropped when they come. With [`DETACHED`] of them running, the next obsolete
    /// job is waited for.
    detached: Vec<Receiver<WorkerResult>>,
    /// The running job builds a tool alone (for a join, cut or intersect).
    running_tool: bool,
    /// Inputs of a joint or distance preview, excluding only its driven values.
    running_stream_key: Option<u64>,
    /// The setup ([`stream_key`]) of the inputs last polled: what [`PreviewState::largest_fit`]
    /// answers for.
    stream_now: Option<u64>,
    /// The largest size that fits a blend, as the last refusal in a setup ([`stream_key`]: every
    /// input but the dragged size) named it (#18722). It is kept even when the refusal came for a
    /// size the drag has since left, so a radius arrow can stop there.
    fit: Option<(u64, solidcraft_engine::kernel::BlendFit)>,
    /// The running job is a joint pose (see [`motion_key`]): once obsolete, it gets
    /// [`STALE_MOTION_MS`].
    running_motion: bool,
    /// The running job is a loft (see [`shapes_loft`]), its own body or the tool it joins, cuts
    /// or intersects with: once obsolete, it gets [`STALE_MOTION_MS`] as a joint pose does.
    running_loft: bool,
    /// The key of the inputs last polled ([`PreviewState::answer`] says whether they built).
    polled: Option<u64>,
    /// The inputs whose refusal was dropped when the inputs moved on. [`PreviewState::shown_key`]
    /// still names them, so the last shown result stays while the new inputs compute; a return
    /// to them computes them again, so the refusal neither vanishes nor reads as built.
    dropped_refusal: Option<u64>,
    /// The running job is a plugin dialog's preview: once obsolete, it is cancelled between the
    /// plugin's host calls instead of waited for (#22297).
    running_plugin: bool,
    /// The running job is a certified retry after an unretried fast-preview refusal (#29568):
    /// cancelled at once if inputs change.
    running_certified: bool,
    /// No pointer button is held: the inputs change by typing, not by dragging an arrow. A value
    /// typed on leaves the running job for the one before behind (see [`PreviewState::poll_at`]).
    typing: bool,
    /// The current preview inputs (their key) and when they first appeared (ms), for
    /// [`CERTIFY_QUIET_MS`].
    inputs_since: Option<(u64, f64)>,
    /// Inputs whose fast preview ended with an unretried refusal and are waiting to retry
    /// certified once they stand still (#29568).
    certify_retry: Option<u64>,
    /// Inputs whose refusal is shown and final, but for the size it can name: once they stand still,
    /// a second pass searches for it (#36093).
    size_search: Option<u64>,
    /// A plugin dialog's preview inputs (their key) and when they last changed: its run starts
    /// once they have stood for [`PLUGIN_QUIET_MS`].
    plugin_inputs: Option<(u64, f64)>,
    /// Bodies the preview stands in for (hidden in the model scene).
    pub replaced: Vec<String>,
    /// [`Built::casts`] of the preview shown.
    pub(crate) casts: Option<Vec<Aabb3>>,
    /// What hovering one of them outlines (see [`Built::outlines`]).
    pub outlines: Vec<(String, Arc<Mesh>)>,
    /// The preview scene for the GPU and its key (changes whenever the scene does).
    pub slot: SceneSlot,
    pub key: u64,
    /// Is a preview scene up?
    pub active: bool,
    pub sketches: Vec<SketchPreview>,
    /// Why the current inputs don't make a feature (nothing is previewed then).
    pub error: Option<String>,
    /// The faces behind `error`, when it is a refusal of faces ([`Built::refused`]).
    pub refused: Option<Arc<solidcraft_engine::doc::RefusedFaces>>,
    /// What the previewed feature warns of while it builds (see [`Built::warning`]).
    pub warning: Option<String>,
    /// The bodies the previewed feature leaves a closed cavity in, where the preview runs its cut
    /// (#35111): a tool feature's preview shows its tool alone, and [`crate::op_auto`] runs its Cut.
    /// They stay while the preview of newer inputs is worked out, as that check's do, and go with their
    /// window and design as its do too.
    pub sealed: Vec<String>,
    /// What the previewed hole says of its depth and its wall (see [`Built::hole_past_body`]).
    pub hole_past_body: Option<String>,
    /// How the previewed boundary surface meets its neighbours (see [`Built::boundary_sides`]).
    pub boundary_sides: Vec<solidcraft_engine::doc::BoundarySide>,
    /// A preview is being computed.
    pub busy: bool,
    /// Extent of the preview scene.
    pub bounds: Aabb3,
    /// The view command belonging to the currently shown plugin result.
    plugin_view: Option<Value>,
    /// Time the last preview took (ms), for `ui.inspect`.
    pub ms: f64,
    started: f64,
    /// The smallest and largest radius the previewed fillet used when it reduced the one asked for.
    pub applied: Option<(f64, f64)>,
    /// The reply of a previewed drive that stopped short (see [`Built::stopped`]).
    pub stopped: Option<serde_json::Value>,
    /// The reply of a previewed assembly constraint (see [`Built::placed`]).
    pub placed: Option<serde_json::Value>,
    /// The reply of a previewed feature that reports on itself (see [`Built::report`]); the last
    /// good one stays while the next computes.
    pub report: Option<serde_json::Value>,
    /// The radius splines the previewed fillet tapered its edges with.
    pub tapered: Vec<(Vec3, solidcraft_engine::kernel::Taper)>,
    /// The faces the previewed Delete Face deletes beyond its pick (see [`Built::grown`]).
    pub grown: Option<solidcraft_engine::doc::GrownFaces>,
    /// Whether the previewed Mirror's copy meets its body (see [`Built::mirror_meets`]).
    pub mirror_meets: Option<(u64, bool)>,
    /// The construction points the preview shows (see [`Built::points`]).
    pub points: Vec<Vec3>,
    /// The construction planes the preview shows (see [`Built::planes`]).
    pub planes: Vec<PreviewPlane>,
    /// The construction axes the preview shows (see [`Built::axes`]).
    pub axes: Vec<(Vec3, Vec3)>,
    /// The bodies and plane ([`mirror_key`]) the Mirror dialog last set its operation for: an
    /// operation picked by hand afterwards stays until they change.
    pub mirror_decided: Option<u64>,
    /// The bodies and plane ([`mirror_key`]) for which OK set the Mirror dialog's operation to
    /// one the row did not show, and that operation (Join: `true`): the window stays open saying
    /// why, and the next OK applies it (#34433).
    pub mirror_ok_set: Option<(u64, bool)>,
    /// The members of the previewed Frame Member, for Remove Tube in its dialog.
    pub centrelines: Vec<crate::dialogs_frame::Centreline>,
    /// Display points of the adapted Surface Loft guide, in each shown placement.
    pub loft_guides: Vec<Vec<Vec3>>,
    /// The sampled lines of a joint preview (including an empty set if none resolve).
    pub routes: Option<Vec<(String, Vec<Vec3>)>>,
    /// Flange corners from the successful preview of the current inputs only.
    pub flange_corners: Vec<[solidcraft_engine::doc::SheetEdgeName; 2]>,
    pub flange_faces: Vec<FlangeCornerFaces>,
    pub hovered_corner: Option<usize>,
    /// The plates of an Endplate Connector's preview (see [`Built::plates`]).
    pub plates: Vec<(String, Arc<Mesh>)>,
    /// The members of a Frame Member's preview (see [`Built::members`]).
    pub members: Vec<(String, String, Arc<Mesh>)>,
    /// The boxes of `plates` and `members` by body, worked out once per result: the view tries a
    /// body's mesh under the pointer only where the ray meets its box.
    row_boxes: Vec<(String, Aabb3)>,
    /// The checks of the previewed Joint Plate, for its dialog (see [`Built::joint_plate_checks`]).
    pub joint_plate_checks: Option<Vec<solidcraft_engine::doc::joint_plate::Check>>,
    /// The preview plate body names of a Joint Plate, grouped by ticked joint index.
    pub joint_plate_groups: Vec<(usize, Vec<String>)>,
    /// The preview meshes of frame tubes modified by a previewed Joint Plate.
    pub joint_plate_tubes: Vec<(String, Arc<Mesh>)>,
    straight: crate::extrude_preview::StraightPreview,
    moving: crate::move_preview::MovePreview,
    /// PreviewReselect: Primary held - hide the preview and restore replaced bodies for picks.
    pub rolled_back: bool,
    /// The scene a [`Layer`] moves, for the GPU, and its key (changes whenever the scene does).
    /// The key counts on through [`PreviewState::reset`]: the renderer keeps the scene of the key
    /// it last took, so another design's first layer must not come under that key.
    layer_slot: SceneSlot,
    layer_serial: u64,
    /// The [`Layer::key`] of the scenes shown and their motion; `None`: no layer is drawn. It
    /// holds while the scenes do: `key` names what they are built from (the bodies, the colours,
    /// the ghost), and the renderer keeps the moving one only as long as every frame draws it
    /// ([`PreviewState::layer_not_drawn`]).
    layer: Option<(u64, solidcraft_engine::doc::Mat)>,
    /// The solved joint pose the preview shows: the joints it posed, with what posed them and
    /// the generation that counts the completed poses. `None`: no joint preview is up.
    pub pose: Option<JointPose>,
    /// Counts the completed poses: each pose applied to the preview a new generation, so a
    /// reader can tell one pose from the next. It is not the design's revision.
    generation: u64,
    /// What poses the preview: the command that opened it (`None`: nothing named it).
    source: Option<&'static str>,
    /// The design's public revision (`document.revision`) the preview was computed against: a
    /// pose of another revision is not the pose of this design.
    base_revision: Option<u64>,
    /// The model the shown preview evaluated ([`Built::evaluated`]): OK offers it to its own
    /// evaluation ([`PreviewState::evaluated_for`]).
    evaluated: Option<Evaluation>,
}

impl PreviewState {
    /// Tests: wait until the running preview worker has answered, and leave its result for the
    /// next frame's poll, as a frame drawn once the worker is done would find it. Whether a
    /// result then shows is decided by that poll, as in the app. False when nothing runs.
    #[cfg(test)]
    pub(crate) fn wait_for_worker(&mut self) -> bool {
        let Some((key, rx)) = self.running.take() else { return false };
        let outcome = match rx.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(outcome) => outcome,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => WorkerResult::settled(Err("the preview failed".into())),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("the preview worker did not answer in 60 s"),
        };
        let (tx, done) = std::sync::mpsc::channel();
        let _ = tx.send(outcome);
        self.running = Some((key, done));
        true
    }

    /// Bodies the model scene should hide for the preview (empty while rolled back).
    /// The model the shown preview evaluated for exactly `cmds` on the design of `revision`.
    pub(crate) fn evaluated_for(&self, cmds: &[(String, Value)], revision: u64) -> Option<&solidcraft_engine::Evaluated> {
        self.evaluated.as_ref().filter(|e| e.cmds == cmds && e.revision == revision).map(|e| &e.model)
    }

    /// The computation the shown preview made for exactly `cmds`, where the design is still as it was then. It is taken out: a second OK
    /// computes anew.
    pub(crate) fn ready_for(&self, cmds: &[(String, Value)], session: &Session) -> Option<solidcraft_engine::ComputedCommands> {
        let evaluation = self.evaluated.as_ref().filter(|e| e.cmds == cmds && e.revision == session.revision)?;
        evaluation.ready.0.lock().ok()?.take().filter(|ready| ready.is_current(session))
    }

    pub(crate) fn trim_pieces_for(&self, cmds: &[(String, Value)], revision: u64) -> Option<&[TrimPiece]> {
        self.evaluated.as_ref().filter(|e| e.cmds == cmds && e.revision == revision).map(|e| e.trim_pieces.as_slice())
    }

    pub(crate) fn trim_piece_at_body(&self, cmds: &[(String, Value)], revision: u64, name: &str) -> Option<&TrimPiece> {
        if !self.active || self.rolled_back || self.error.is_some() {
            return None;
        }
        self.trim_pieces_for(cmds, revision)?.iter().find(|piece| piece.bodies.iter().any(|body| body.name == name))
    }

    /// A plugin dialog's preview run has been under way for `ms` or longer (#29076): its dialog
    /// says so, as a slow preview otherwise looks like one that failed.
    pub(crate) fn plugin_working_for(&self, ms: f64) -> bool {
        self.busy && self.running_plugin && self.running.is_some() && crate::now_ms() - self.started >= ms
    }

    /// Tests: a plugin preview run that started `ago_ms` ago and has not answered; the returned
    /// sender ends it.
    #[cfg(test)]
    pub(crate) fn plugin_run_for_tests(&mut self, ago_ms: f64) -> std::sync::mpsc::Sender<WorkerResult> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.running = Some((u64::MAX, rx));
        self.running_plugin = true;
        self.busy = true;
        self.started = crate::now_ms() - ago_ms;
        tx
    }

    /// What the preview of the inputs last polled came to: `None` while it computes them (or
    /// none were polled), else whether they built, and why not. A result shown for inputs a drag
    /// has since left is not their answer.
    pub(crate) fn answer(&self) -> Option<Result<(), &str>> {
        self.polled.filter(|k| self.shown_key == Some(*k))?;
        Some(self.error.as_deref().map_or(Ok(()), Err))
    }

    /// The boxes the ground shadow lies under in place of the replaced bodies ([`Built::casts`]);
    /// `None` where the design's bodies keep their shadows, as before a rolled-back feature.
    pub(crate) fn shadow_casts(&self) -> Option<&[Aabb3]> {
        self.casts.as_deref().filter(|_| self.active && !self.rolled_back)
    }

    pub fn effective_replaced(&self) -> &[String] {
        if self.rolled_back { &[] } else { &self.replaced }
    }

    pub(crate) fn corner_hover(&self) -> Option<&FlangeCornerFaces> {
        if !self.active || self.rolled_back || self.error.is_some() {
            return None;
        }
        self.flange_faces.get(self.hovered_corner?)
    }

    /// The bodies a dialog's rows stand for (an Endplate Connector's plates, a Frame Member's
    /// members) with their preview meshes, while the preview shows without an error.
    pub(crate) fn row_bodies(&self) -> impl Iterator<Item = (&str, &Arc<Mesh>)> {
        let shown = self.active && !self.rolled_back && self.error.is_none();
        let plates = self.plates.iter().map(|(n, m)| (n.as_str(), m));
        plates.chain(self.members.iter().map(|(_, n, m)| (n.as_str(), m))).filter(move |_| shown)
    }

    /// [`PreviewState::row_bodies`] with their boxes: a body whose box is missing is left out.
    pub(crate) fn row_bodies_boxed(&self, pick_trim_piece: bool) -> impl Iterator<Item = (&str, &Arc<Mesh>, &Aabb3)> {
        let rows = self.row_bodies().filter_map(|(n, m)| Some((n, m, self.row_boxes.iter().find(|(b, _)| b == n).map(|(_, bb)| bb)?)));
        rows.chain(pick_trim_piece.then(|| self.trim_bodies()).into_iter().flatten())
    }

    /// The preview mesh of plate, member or placed trim piece `name`.
    pub(crate) fn body_mesh(&self, name: &str) -> Option<&Arc<Mesh>> {
        self.row_bodies().chain(self.trim_bodies().map(|(n, m, _)| (n, m))).find(|(n, _)| *n == name).map(|(_, m)| m)
    }

    fn trim_bodies(&self) -> impl Iterator<Item = (&str, &Arc<Mesh>, &Aabb3)> {
        self.evaluated
            .iter()
            .filter(|_| self.active && !self.rolled_back && self.error.is_none())
            .flat_map(|evaluation| &evaluation.trim_pieces)
            .flat_map(|piece| &piece.bodies)
            .map(|body| (body.name.as_str(), &body.mesh, &body.bounds))
    }

    /// The preview mesh of a frame tube modified by a previewed Joint Plate, while the preview
    /// shows without an error.
    pub(crate) fn joint_plate_tube_mesh(&self, name: &str) -> Option<&Arc<Mesh>> {
        if !self.active || self.rolled_back || self.error.is_some() {
            return None;
        }
        self.joint_plate_tubes.iter().find(|(n, _)| n == name).map(|(_, m)| m)
    }

    /// The key of the [`Layer`] scenes shown: a result for the same key leaves them out.
    pub(crate) fn layer_shown(&self) -> Option<u64> {
        self.layer.map(|(key, _)| key)
    }

    /// The bodies the preview draws moved on the GPU, for this frame; none while the preview is
    /// hidden for a pick (`rolled_back`), as its scene is, and the frame then draws no layer
    /// ([`PreviewState::layer_not_drawn`]).
    pub(crate) fn moving_layer(&mut self) -> Option<crate::gpu::MovingLayer> {
        let Some((_, motion)) = self.layer.filter(|_| self.active && !self.rolled_back) else {
            self.layer_not_drawn();
            return None;
        };
        let transform = std::array::from_fn(|c| std::array::from_fn(|r| motion[c][r] as f32));
        Some(crate::gpu::MovingLayer { key: self.layer_serial, slot: self.layer_slot.clone(), transform })
    }

    /// This frame draws without the preview's layer: the preview is hidden for a pick, or a
    /// component's drag has the renderer's one layer. The renderer lets go of a moving scene it
    /// is not handed, and a frame that hands it the same key again would find no scene to take,
    /// so the moved bodies would stay undrawn. When the renderer has taken the scene, the layer is
    /// therefore forgotten and its preview computed again, which hands the scenes over anew. A
    /// scene still waiting in its slot was never taken and stays.
    pub(crate) fn layer_not_drawn(&mut self) {
        let taken = self.layer.is_some() && self.layer_slot.lock().is_ok_and(|slot| slot.is_none());
        if taken {
            self.layer = None;
            self.shown_key = None;
        }
    }

    /// As if a layer of scenes `key` had been applied and were shown.
    #[cfg(test)]
    pub(crate) fn show_layer_for_tests(&mut self, key: u64) {
        self.active = true;
        self.layer = Some((key, solidcraft_engine::doc::IDENTITY));
    }

    /// The moving scene waiting in the layer's slot for the renderer, if one is.
    #[cfg(test)]
    pub(crate) fn waiting_layer_for_tests(&self) -> Option<GpuScene> {
        self.layer_slot.lock().ok().and_then(|slot| slot.clone())
    }

    /// The renderer takes the scene waiting in the layer's slot, as a frame that draws the layer
    /// does; whether one was waiting.
    #[cfg(test)]
    pub(crate) fn renderer_takes_layer_for_tests(&self) -> bool {
        self.layer_slot.lock().is_ok_and(|mut slot| slot.take().is_some())
    }

    /// Stop drawing a [`Layer`]: its scene goes with it.
    fn drop_layer(&mut self) {
        if self.layer.take().is_some()
            && let Ok(mut slot) = self.layer_slot.lock()
        {
            *slot = None;
        }
    }

    /// Stop drawing the preview scene and give the bodies it stood in for back to the model.
    fn hide_scene(&mut self) {
        self.drop_layer();
        self.interaction = None;
        self.routes = None;
        self.flange_corners.clear();
        self.flange_faces.clear();
        self.hovered_corner = None;
        self.plates.clear();
        self.members.clear();
        self.row_boxes.clear();
        self.joint_plate_groups.clear();
        self.joint_plate_tubes.clear();
        self.casts = None;
        if self.active || !self.replaced.is_empty() {
            self.active = false;
            self.bounds = Aabb3::EMPTY;
            self.replaced.clear();
            self.outlines.clear();
            self.set_scene(GpuScene::default());
        }
    }

    pub(crate) fn clear(&mut self) {
        #[cfg(target_arch = "wasm32")]
        self.browser_gear.clear();
        self.align_ease = None;
        self.align_pose = None;
        self.align_moves.clear();
        self.retain_joint_pose = false;
        self.frame_picks = None;
        self.shown_frame_picks = None;
        self.straight.clear();
        self.moving.clear();
        self.detach();
        self.running_tool = false;
        self.running_stream_key = None;
        self.stream_now = None;
        self.fit = None;
        self.inputs_since = None;
        self.certify_retry = None;
        self.size_search = None;
        self.plugin_inputs = None;
        self.shown_key = None;
        self.polled = None;
        self.dropped_refusal = None;
        self.error = None;
        self.refused = None;
        self.plugin_view = None;
        self.warning = None;
        self.sealed.clear();
        self.hole_past_body = None;
        self.boundary_sides = Vec::new();
        self.applied = None;
        self.stopped = None;
        self.placed = None;
        self.report = None;
        self.tapered.clear();
        self.grown = None;
        self.mirror_meets = None;
        self.mirror_decided = None;
        self.mirror_ok_set = None;
        self.points.clear();
        self.planes.clear();
        self.axes.clear();
        self.centrelines.clear();
        self.loft_guides.clear();
        self.flange_corners.clear();
        self.joint_plate_checks = None;
        self.sketches.clear();
        self.busy = false;
        self.rolled_back = false;
        self.pose = None;
        self.source = None;
        self.base_revision = None;
        self.evaluated = None;
        self.hide_scene();
    }

    /// Drop the preview of a design that leaves the window. Its scene goes too: the viewport
    /// keeps drawing the last scene it took until the slot it reads hands it another, so a fresh
    /// state (another slot, empty) would leave the old preview drawn over the next design.
    pub fn reset(&mut self) {
        self.detach();
        let (slot, key, detached, generation) = (std::mem::take(&mut self.slot), self.key, std::mem::take(&mut self.detached), self.generation);
        *self = PreviewState { slot, key, detached, layer_serial: self.layer_serial, generation, ..PreviewState::default() };
        self.set_scene(GpuScene::default());
    }

    /// The pose the preview shows, when it belongs to the design of `revision`: a pose of
    /// another revision is not the pose of this design, and goes.
    pub(crate) fn pose(&mut self, revision: u64) -> Option<&JointPose> {
        if self.base_revision != Some(revision) {
            self.pose = None;
        }
        self.pose.as_ref()
    }

    /// What poses the preview, and the design it was computed against: a reader of the pose
    /// knows what posed it and which design it belongs to.
    pub(crate) fn set_source(&mut self, source: Option<&'static str>, revision: u64) {
        if self.base_revision != Some(revision) {
            self.pose = None;
        }
        self.source = source;
        self.base_revision = Some(revision);
    }

    fn set_scene(&mut self, sc: GpuScene) {
        if let Ok(mut slot) = self.slot.lock() {
            *slot = Some(sc);
        }
        self.key = self.key.wrapping_add(1);
    }

    pub(crate) fn show_joint_drive(&mut self, key: u64, start: f64, built: Built, source: &'static str, revision: u64) {
        self.started = start;
        self.set_source(Some(source), revision);
        self.apply(key, Ok(built));
    }

    /// The pose a completed preview shows: the joints it posed. A preview that poses no joint
    /// leaves no pose: what it shows is the design as it was.
    fn set_pose(&mut self, joints: Vec<solidcraft_engine::schema::joints::ReachedJoint>) {
        self.pose = self.completed_joint_pose(self.source, joints);
    }

    /// Allocate a completed pose for any preview source, without changing the dialog preview.
    pub(crate) fn completed_joint_pose(
        &mut self,
        source: Option<&'static str>,
        joints: Vec<solidcraft_engine::schema::joints::ReachedJoint>,
    ) -> Option<JointPose> {
        if joints.is_empty() {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        Some(JointPose { source, generation: self.generation, joints })
    }

    /// The move in the world the preview draws an Align's `body` at now, part of the way while it
    /// eases. `None` while no preview shows, or where the move is not known.
    pub(crate) fn align_body_at(&self, body: &str) -> Option<solidcraft_engine::doc::Mat> {
        let known = || self.align_moves.iter().find(|(name, _)| name == body).map(|(_, m)| *m);
        self.align_pose.or_else(known).filter(|_| self.active && !self.rolled_back)
    }

    /// [`PreviewState::align_body_at`] of all the bodies an Align moves, when they move as one.
    pub(crate) fn align_all_at(&self) -> Option<solidcraft_engine::doc::Mat> {
        let mut at = self.effective_replaced().iter().map(|body| self.align_body_at(body));
        let first = at.next()??;
        at.all(|m| m.is_some_and(|m| crate::dialogs_align::near_pose(&m, &first))).then_some(first)
    }

    /// The Match frames picks the shown Align was computed for.
    pub(crate) fn shown_align_picks(&self) -> Option<&crate::dialogs_align::frames::Picks> {
        self.shown_frame_picks.as_deref()
    }

    fn apply(&mut self, key: u64, job: Job) {
        // The picks of the result on screen.
        let before = self.shown_frame_picks.clone();
        self.note_fit(self.stream_now, &job);
        // An Align result is accepted only for its own command key. Its
        // animation can still paint after the user picks a different frame.
        // Those later paints must not associate the old pose with the new picks.
        if job.is_ok() {
            self.shown_frame_picks = self.frame_picks.clone();
        }
        // An enabled placement preview eases from where its bodies are shown (`step_align`).
        if self.ease_placement
            && let Ok(b) = &job
            && b.error.is_none()
            && let Some(to) = b.align_motion
            && let Ok(built) = job
        {
            // From where the same bodies are shown; other bodies start where they stand.
            let same = self.align_ease.as_ref().map_or(&self.replaced, |e| &e.built.replaced) == &built.replaced;
            let from = self.align_pose.filter(|_| same).unwrap_or(solidcraft_engine::doc::IDENTITY);
            self.shown_key = Some(key);
            // This frame still shows the result before it: the new picks go with the ease.
            let picks = std::mem::replace(&mut self.shown_frame_picks, before);
            self.align_ease = Some(AlignEase { key, start: crate::now_ms(), from, to, picks, built });
            return;
        }
        // Anything else ends an eased move, and the part is shown where it stands again, unless
        // it stays up where it is for a refused change.
        self.align_ease = None;
        if job.is_ok() || !self.keep_pose() {
            self.align_pose = None;
        }
        self.show(key, job);
    }

    /// Schedule another frame for either an active placement animation or a pending worker.
    fn request_frame(&self, ctx: &egui::Context) {
        if self.align_ease.is_some() {
            ctx.request_repaint();
        } else if self.busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    /// Whether Align's eased move is under way, and the move in the world its bodies are shown at.
    #[cfg(test)]
    pub(crate) fn align_ease(&self) -> (bool, Option<solidcraft_engine::doc::Mat>) {
        (self.align_ease.is_some(), self.align_pose)
    }

    fn keep_pose(&self) -> bool {
        (self.retain_joint_pose && self.interaction.is_some())
            || (self.active && self.frame_picks.is_some() && self.frame_picks == self.shown_frame_picks)
    }

    fn show(&mut self, key: u64, job: Job) {
        self.shown_key = Some(key);
        self.dropped_refusal = None;
        self.ms = crate::now_ms() - self.started;
        match job {
            Ok(b) => {
                self.evaluated = b.evaluated;
                self.interaction = b.interaction;
                self.align_moves = b.align_moves;
                self.routes = b.routes;
                self.sketches = b.sketches;
                self.replaced = b.replaced;
                self.casts = b.casts;
                self.outlines = b.outlines;
                self.bounds = b.bounds;
                self.plugin_view = b.plugin_view;
                self.active = true;
                self.error = b.error;
                self.refused = b.refused;
                self.warning = b.warning;
                self.sealed = b.sealed;
                self.hole_past_body = b.hole_past_body;
                self.boundary_sides = b.boundary_sides;
                self.applied = b.applied;
                self.stopped = b.stopped;
                self.placed = b.placed;
                self.report = b.report;
                self.tapered = b.tapered;
                self.grown = b.grown;
                self.mirror_meets = b.mirror_meets;
                self.points = b.points;
                self.planes = b.planes;
                self.axes = b.axes;
                self.set_pose(b.joints);
                self.centrelines = b.centrelines;
                self.loft_guides = b.loft_guides;
                self.flange_corners = if self.error.is_none() { b.flange_corners } else { Vec::new() };
                self.flange_faces = if self.error.is_none() { b.flange_faces } else { Vec::new() };
                self.hovered_corner = None;
                self.plates = b.plates;
                self.members = b.members;
                let bodies = self.plates.iter().map(|(n, m)| (n, m)).chain(self.members.iter().map(|(_, n, m)| (n, m)));
                self.row_boxes = bodies.map(|(n, m)| (n.clone(), solidcraft_engine::geom::MeshGeom::bounds(&**m))).collect();
                self.joint_plate_checks = b.joint_plate_checks;
                self.joint_plate_groups = b.joint_plate_groups;
                self.joint_plate_tubes = b.joint_plate_tubes;
                match b.layer {
                    // The scenes of this key are up: only the motion changes, nothing is uploaded.
                    Some(Layer { key, scenes: None, motion }) if self.layer_shown() == Some(key) => self.layer = Some((key, motion)),
                    Some(Layer { key, scenes: Some((still, moving)), motion }) => {
                        self.set_scene(still);
                        if let Ok(mut slot) = self.layer_slot.lock() {
                            *slot = Some(moving);
                        }
                        // Apart from a drag's layer keys, which are hashes: the renderer has one layer.
                        self.layer_serial = self.layer_serial.wrapping_add(1) | LAYER_KEYS;
                        self.layer = Some((key, motion));
                    }
                    // Its scenes left out, but they are not the ones shown: there is nothing to
                    // move, so nothing is drawn rather than another preview's scene moved.
                    Some(Layer { scenes: None, .. }) => {
                        self.drop_layer();
                        self.set_scene(GpuScene::default());
                    }
                    None => {
                        self.drop_layer();
                        self.set_scene(b.scene);
                    }
                }
            }
            // The current inputs make no feature: the last good geometry would contradict
            // them (a 1 mm extrusion still drawn at 0 mm), so nothing is drawn.
            Err(e) => {
                self.evaluated = None;
                if !self.keep_pose() {
                    self.hide_scene();
                }
                self.plugin_view = None;
                self.sketches.clear();
                self.error = Some(e);
                self.refused = None;
                self.warning = None;
                self.sealed.clear();
                self.hole_past_body = None;
                self.boundary_sides = Vec::new();
                self.applied = None;
                self.stopped = None;
                self.placed = None;
                self.report = None;
                self.tapered.clear();
                self.grown = None;
                self.mirror_meets = None;
                self.mirror_decided = None;
                self.mirror_ok_set = None;
                self.points.clear();
                self.planes.clear();
                self.axes.clear();
                self.pose = None;
                self.centrelines.clear();
                self.loft_guides.clear();
                self.joint_plate_checks = None;
            }
        }
    }

    /// Errors validate only the current inputs. Keep the last good geometry while
    /// computing new inputs, but never let an obsolete result block their Apply.
    fn poll(&mut self, key: u64, stream_key: Option<u64>) {
        self.poll_at(key, stream_key, crate::now_ms());
    }

    /// Keeps the largest size that fits a blend when `job`, a preview for the setup `setup`
    /// ([`stream_key`]), was refused with one (#18722). A refusal for a size the inputs have
    /// already left still counts: the size that fits does not depend on the size asked for.
    fn note_fit(&mut self, setup: Option<u64>, job: &Job) {
        let error = match job {
            Ok(b) => b.error.as_deref(),
            Err(e) => Some(e.as_str()),
        };
        // Not a size named only because the blend stays on its faces there: a larger one may build
        // (#36093), so a drag does not stop at it.
        if let (Some(setup), Some(fit)) = (setup, error.and_then(solidcraft_engine::kernel::largest_blend_fit)) {
            self.fit = Some((setup, fit));
        }
    }

    /// The largest size that fits the blend of the current inputs, when a preview in their setup
    /// was refused with one (#18722): a dragged radius or distance stops there.
    pub(crate) fn largest_fit(&self) -> Option<solidcraft_engine::kernel::BlendFit> {
        self.fit.filter(|(setup, _)| self.stream_now == Some(*setup)).map(|(_, fit)| fit)
    }

    /// Notes when the inputs `key` were first seen, on the frame clock `now`, for the quiet waits
    /// of plugin previews and certified retries; `poll_at` keeps this time for the same inputs.
    fn note_inputs(&mut self, key: u64, now: f64) {
        if self.inputs_since.is_none_or(|(k, _)| k != key) {
            self.inputs_since = Some((key, now));
        }
    }

    fn poll_at(&mut self, key: u64, stream_key: Option<u64>, now: f64) {
        self.stream_now = stream_key;
        self.polled = Some(key);
        self.note_inputs(key, now);
        if self.certify_retry.is_some_and(|k| k != key) {
            self.certify_retry = None;
        }
        if self.size_search.is_some_and(|k| k != key) {
            self.size_search = None;
        }
        if self.dropped_refusal == Some(key) && self.shown_key == Some(key) {
            self.shown_key = None;
        }
        if self.shown_key != Some(key) {
            self.sketches.clear();
            if self.error.take().is_some() {
                self.dropped_refusal = self.shown_key;
            }
            self.refused = None;
            self.warning = None;
            self.hole_past_body = None;
            self.boundary_sides = Vec::new();
            self.grown = None;
            // A constraint's reply says how free its part is with the inputs it was for: with other
            // picks it would describe the wrong rule, so the dialog falls back to the saved design.
            self.placed = None;
            if !self.flange_corners.is_empty() || !self.flange_faces.is_empty() {
                self.shown_key = None;
            }
            self.flange_corners.clear();
            self.flange_faces.clear();
            self.hovered_corner = None;
        }
        if let Some((k, rx)) = &self.running {
            let k = *k;
            let outcome = match rx.try_recv() {
                Ok(outcome) => Some(outcome),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(WorkerResult::settled(Err("the preview failed".into()))),
            };
            if let Some(outcome) = outcome {
                self.running = None;
                let was_certified = self.running_certified;
                self.note_fit(self.running_stream_key, &outcome.job);
                let good = matches!(&outcome.job, Ok(b) if b.error.is_none());
                let intermediate = good && (self.running_tool || stream_key.is_some() && self.running_stream_key == stream_key);
                self.running_stream_key = None;
                self.running_tool = false;
                self.running_motion = false;
                self.running_loft = false;
                self.running_plugin = false;
                self.running_certified = false;
                // An unretried fast-preview refusal may still build certified (#29568): hold off
                // on showing a refusal so `update` can run a certified pass once inputs stand still.
                if k == key && outcome.unretried && !was_certified {
                    self.certify_retry = Some(k);
                } else if k == key || intermediate {
                    self.size_search = (k == key && outcome.size_unsearched && !was_certified).then_some(k);
                    // A held slider, a dragged arrow or an animation may advance faster than the
                    // worker. Show completed joint/distance results from the same setup, and tools
                    // built for inputs since changed, then compute the latest. Errors still require
                    // an exact key.
                    self.apply(k, outcome.job);
                    if k != key {
                        if !self.flange_corners.is_empty() || !self.flange_faces.is_empty() {
                            self.shown_key = None;
                        }
                        self.flange_corners.clear();
                        self.flange_faces.clear();
                        self.hovered_corner = None;
                    }
                }
            }
        }
        // A detached job's result is never shown: drop it once it is done.
        self.detached.retain(|rx| matches!(rx.try_recv(), Err(TryRecvError::Empty)));
        // The inputs moved to another setup (another selection, for the features whose distance,
        // radius or pose streams) while a job runs: its result could only be dropped, so stop
        // waiting for it and let the current inputs start now (#7167). A tool, or a value
        // streaming within one setup, still shows each finished result; inputs that don't stream
        // wait as before. At most `DETACHED` jobs are left behind; while they run, the next
        // obsolete one is waited for as before.
        let other_setup = !self.running_tool && stream_key.is_some() && self.running_stream_key.is_some() && self.running_stream_key != stream_key;
        // A joint pose for a value the slider has left, still running after `STALE_MOTION_MS`:
        // stop it and start the latest value (#14264).
        // A loft counts with or without a stream: one that joins, cuts or intersects previews
        // its tool alone, whose inputs have no setup.
        let stale_motion = ((self.running_motion && stream_key.is_some()) || self.running_loft) && now - self.started >= STALE_MOTION_MS;
        // A size typed on within one setup (a radius "1" on the way to "10"): its result would
        // only be replaced, so the latest value starts now instead of after it (T-4536). Dragged
        // (a button held), each finished result still shows while the next computes.
        let typed_over = self.typing && !self.running_tool && !self.running_motion && stream_key.is_some() && self.running_stream_key == stream_key;
        // A plugin preview or certified retry for inputs since changed: its result would only be
        // dropped, so cancel it at once (#22297, #29568).
        if self.running.as_ref().is_some_and(|(k, _)| *k != key)
            && (other_setup || stale_motion || typed_over || self.running_plugin || self.running_certified)
            && self.detached.len() < DETACHED
        {
            self.detach();
        }
    }

    /// Stop waiting for the running job: ask it to stop between features, and count it among the
    /// detached jobs until its thread ends (also when a closed dialog or another design leaves it
    /// behind, so `DETACHED` bounds what runs).
    fn detach(&mut self) {
        if let Some(progress) = self.running_progress.take() {
            progress.cancel();
        }
        if let Some((_, rx)) = self.running.take() {
            self.detached.push(rx);
        }
        self.running_tool = false;
        self.running_stream_key = None;
        self.running_motion = false;
        self.running_loft = false;
        self.running_plugin = false;
        self.running_certified = false;
    }

    /// Whether inputs `key` have stood unchanged for [`CERTIFY_QUIET_MS`] (with no pointer drag
    /// active) so a certified preview retry may start (#29568).
    fn certify_ready(&self, key: u64, now: f64) -> bool {
        self.typing && self.inputs_since.is_some_and(|(k, since)| k == key && now - since >= CERTIFY_QUIET_MS)
    }

    /// Whether the refusal shown for inputs `key` may be worked out again with the size it can name:
    /// at rest, as a certified retry starts (#36093).
    fn size_search_ready(&self, key: u64, now: f64) -> bool {
        self.size_search == Some(key) && self.shown_key == Some(key) && self.certify_ready(key, now)
    }

    /// Whether a plugin preview for inputs `key` may start at `now`: once they have stood for
    /// [`PLUGIN_QUIET_MS`]. Inputs other than the last ones seen start the wait again.
    fn plugin_quiet(&mut self, key: u64, now: f64) -> bool {
        match self.plugin_inputs {
            Some((k, since)) if k == key => now - since >= PLUGIN_QUIET_MS,
            _ => {
                self.plugin_inputs = Some((key, now));
                false
            }
        }
    }
}

/// Joint motion can stream successful intermediate poses while values change. Include
/// every other input, the document revision and colours so a different joint, changed
/// limits, feature dialog or document cannot reuse an obsolete pose.
fn motion_key(cmds: &[(String, Value)], revision: u64, colors: Colors) -> Option<u64> {
    if !cmds.iter().any(|(c, p)| c == "joint.drive" || c == "joint.create" && p.get("values").is_some())
        || !cmds.iter().all(|(c, _)| {
            matches!(
                c.as_str(),
                "joint.drive"
                    | "joint.create"
                    | "joint.as_built"
                    | "joint.edit"
                    | "joint.limits"
                    | "joint.dynamics"
                    | "joint.gear"
                    | "joint.rack_pinion"
                    | "joint.screw"
                    | "joint.cam"
                    | "assembly.constraint.create"
                    | "assembly.constraint.edit"
            )
        })
    {
        return None;
    }
    let mut setup = cmds.to_vec();
    for (command, params) in &mut setup {
        if matches!(command.as_str(), "joint.drive" | "joint.create")
            && let Some(p) = params.as_object_mut()
        {
            p.remove("values");
            if command == "joint.drive" {
                p.remove("value");
            }
        }
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(&setup).ok()?.hash(&mut h);
    revision.hash(&mut h);
    format!("{colors:?}").hash(&mut h);
    Some(h.finish())
}

/// Whether `cmds` make or edit a loft, whose connectors and end arrows stream ([`stream_key`]).
fn shapes_loft(cmds: &[(String, Value)]) -> bool {
    cmds.iter().any(|(command, params)| {
        let command =
            if command == "timeline.redefine" { params.get("command").and_then(Value::as_str).unwrap_or_default() } else { command.as_str() };
        matches!(command, "solid.loft" | "surface.loft")
    })
}

/// Tool previews already stream in `poll`. New-body extrusions, face offsets, fillets,
/// chamfers and drafts instead build their full result; allow successful intermediate distances (a
/// fillet's radii, a chamfer's distances and angle, a draft's angle) only within the same setup. Preserve selections, feature identity, extent mode, revision and colours. The
/// exact job key still ensures the latest distance is computed and errors never go stale.
fn stream_key(cmds: &[(String, Value)], revision: u64, colors: Colors) -> Option<u64> {
    if let Some(key) = motion_key(cmds, revision, colors) {
        return Some(key);
    }
    if cmds.is_empty() || as_new_body(cmds).is_some() {
        return None;
    }
    let several = cmds.len() > 1;
    let mut setup = cmds.to_vec();
    for (command, params) in &mut setup {
        let (command, params) = if command == "timeline.redefine" {
            let command = params.get("command")?.as_str()?.to_string();
            (command, params.get_mut("params")?)
        } else {
            (command.clone(), params)
        };
        let fields: &[&str] = match command.as_str() {
            "solid.extrude" => &["distance", "distance2", "to_offset", "to_offset2"],
            "solid.offset_face" => &["distance"],
            "solid.transform_face" => &["translate", "angle"],
            // A component moved until contact: a drag shows each stop found while the next is
            // looked for, and a distance typed over stops the search for the one before.
            "occurrence.move" => &["translate"],
            // Each size change can show its result while the next computes. A side
            // swap has its own setup, so the previous side's result is discarded.
            "solid.fillet" => &["radius", "radius2", "mid", "distance", "distance2"],
            "solid.chamfer" => &["distance", "distance2", "angle"],
            // An angle typed on the way to another (1 on the way to 15) is dropped as soon as
            // the next is typed, not waited for; other faces or another plane are a new setup.
            "solid.draft" => &["angle"],
            // Every value is its own setup: a count, spacing or extent typed on the way to
            // another (a spacing of 1 on the way to 15 over an 80 mm extent makes 81 copies) is
            // left behind as soon as the next is typed, not waited for (#8523).
            "solid.pattern.rectangular" => &[],
            // A half-typed value that is in range starts a rebuild of every cell; the next one
            // typed leaves it behind, so a refusal of the final value shows at once (#31181).
            "solid.cell_grid" => &[],
            // A connector or an end arrow dragged (#16528): each loft shows while the next
            // computes.
            "solid.loft" | "surface.loft" => &["connectors", "leave"],
            // The sizes of a feature dragged (#37089): what it is made on, its path, axis, type,
            // side, thread and operation are its setup.
            "solid.revolve" => &["angle", "angle2"],
            "solid.hole" => &["diameter", "depth", "cb_diameter", "cb_depth", "cs_diameter", "cs_angle", "tip_angle", "thread_depth"],
            "solid.thread" => &["length", "offset", "clearance", "chamfer_depth", "chamfer_angle"],
            "solid.pipe" => &["diameter", "wall"],
            "solid.sweep" => &["twist", "scale"],
            "solid.rib" | "solid.web" => &["thickness", "depth", "draft"],
            "surface.offset" => &["distance"],
            // The sheet metal sizes dragged (#37089), a flange's own also for each edge, segment,
            // further bend and corner ([`FLANGE_LISTS`]). The edges or bend line picked, the choices
            // (Bend Position, Height From, the relief shapes), the side and the rule are the setup.
            "sheet.flange" => FLANGE_SIZES,
            "sheet.hem" => &["length", "gap"],
            "sheet.jog" => &["offset", "angle", "radius"],
            "sheet.fold" => &["angle", "radius"],
            "sheet.path_flange" => &["radius"],
            "sheet.corner_join" => &["overlap", "gap"],
            // A primitive's sizes dragged (a coil's pitch slider, #34540): each body shows while
            // the next computes. Its placement, axis, section shape, ends and operation are its
            // setup.
            "solid.coil" => &["diameter", "revolutions", "turns", "height", "pitch", "section_size", "start_angle"],
            "solid.box" => &["length", "width", "height"],
            "solid.cylinder" => &["radius", "diameter", "height"],
            "solid.cone" => &["radius", "diameter", "top_radius", "top_diameter", "height"],
            "solid.sphere" => &["radius", "diameter"],
            "solid.torus" => &["major", "minor"],
            "solid.wedge" => &["length", "width", "height", "top_x_min", "top_x_max", "top_z_min", "top_z_max"],
            // The size pulled at the arrow in the model (#41260).
            "solid.shell" => &["thickness"],
            "solid.dome" => &["height"],
            "solid.bounding_solid" => &["margin"],
            // The parameter such a pull sets, before the feature that uses it (#41260, #41262).
            "parameters.change" if several => &["expression"],
            // Edit Feature adds a rename after the redefine when the name changed. The name is
            // part of the setup (another name is another setup), and the values still stream. A
            // rename on its own has nothing to stream.
            "timeline.rename" if several => &[],
            // The total angle turned, or the spacing slid along the path (#41262), with the quantity
            // as it was: each pattern shows while the next computes.
            "solid.pattern.circular" => &["angle"],
            "solid.pattern.path" => &["spacing", "distance"],
            _ => return None,
        };
        let params = params.as_object_mut()?;
        for field in fields {
            // Keep presence: changing extent mode must not reuse the old result.
            if let Some(value) = params.get_mut(*field) {
                *value = Value::Null;
            }
        }
        if command == "sheet.flange" {
            for list in FLANGE_LISTS {
                if let Some(rows) = params.get_mut(list) {
                    blank_sizes(rows, fields);
                }
            }
        }
    }
    Some(job_key(&setup, revision, colors))
}

/// The sizes of a flange that stream ([`stream_key`]), under the names they have on the flange
/// itself and in the rows of its [`FLANGE_LISTS`].
const FLANGE_SIZES: &[&str] = &[
    "distance",
    "height",
    "angle",
    "radius",
    "offset",
    "start_setback",
    "end_setback",
    "start_extension",
    "end_extension",
    "corner_relief",
    // A segment's ends along its edge, and its relief's size.
    "from",
    "to",
    "width",
    "depth",
    // A corner's.
    "overlap",
    "gap",
];

/// A flange's lists whose rows have sizes of their own: its edges (with their segments), its
/// further bends and its corners.
const FLANGE_LISTS: [&str; 3] = ["edges", "then", "corners"];

/// Blanks the values named in `sizes` in `value` and everything it holds. The names stay: a row
/// that gains or loses a size of its own is another setup.
fn blank_sizes(value: &mut Value, sizes: &[&str]) {
    match value {
        Value::Array(rows) => rows.iter_mut().for_each(|row| blank_sizes(row, sizes)),
        Value::Object(row) => {
            for (name, value) in row.iter_mut() {
                if sizes.contains(&name.as_str()) {
                    *value = Value::Null;
                } else {
                    blank_sizes(value, sizes);
                }
            }
        }
        _ => {}
    }
}

/// The colours the open dialog's preview is drawn in.
pub(crate) fn colors(app: &SolveApp) -> Colors {
    let mut colors = Colors::for_tool(&Tokens::get(), &app.ui.tab, app.tool.is_some() || app.dialog.is_some());
    if app.dialog.as_ref().is_some_and(|d| matches!(d.kind, crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Drive { .. }))) {
        colors.ghost = app.preferences.drive_joints_ghost;
    }
    colors.tint_new = app.preferences.preview_tint_new_faces;
    colors.cut_tint = app.preferences.cut_preview_tint;
    colors.style = app.ui.visual_style;
    // Ghost Frame Members: this feature's new members see-through in the new-body tint, apart
    // from the grey other frame members are drawn in (#15705).
    if crate::viewport::frame_ghosting(app) {
        colors.new_body[3] = crate::viewport::frame_ghost_alpha();
        colors.glass_new = true;
    }
    // Scale shows only its result, in the body's own colour: every face of a scaled body is new.
    // Align too: the part itself is shown where it lands, with nothing left where it was.
    if app.dialog.as_ref().is_some_and(|d| matches!(d.kind, crate::dialogs::Kind::Scale { .. } | crate::dialogs::Kind::Align { .. })) {
        colors.replaced_ghost = false;
        colors.tint_new = false;
    }
    if app.dialog.as_ref().and_then(|d| d.command()).is_some_and(rounds_edges) {
        colors.cut_tint = false;
    }
    colors
}

/// A fillet or chamfer previews its result as any other feature does, with no removed material
/// in red: the material it takes off an edge is a thin strip, and drawn red down a long rim it
/// read as a large broken shape.
fn rounds_edges(command: &str) -> bool {
    matches!(command, "solid.fillet" | "solid.chamfer" | "solid.vertex_chamfer")
}

/// Keep the preview in step with the open dialog: start a computation when its inputs changed,
/// take finished results. Called once per frame.
pub fn update(app: &mut SolveApp, ctx: &egui::Context) {
    // Form mode shows its cage as the preview scene (`forms_prototype::view_scene`).
    if crate::forms_prototype::open(app) {
        return;
    }
    crate::control_joint_drive::expire(app);
    if let Some(opened) = app.dialog.as_ref().map(|d| d.opened) {
        crate::op_auto::forget_sealed_of_others(app, opened);
    }
    if app.dialog.as_ref().and_then(crate::dialogs::transform_face::pivot_input).is_some() {
        // Pick on the unchanged model, even while a previous drag's scratch job is in flight.
        app.preview.clear();
        return;
    }
    if app.control_joint_drive.active() || !crate::ui_kit::numeric_preview_ready(ctx) {
        return;
    }
    app.preview.ease_placement = app.dialog.as_ref().is_some_and(|d| {
        matches!(d.kind, crate::dialogs::Kind::Align { .. })
            || matches!(&d.kind, crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Joint(f))
                if f.animate_placement && f.editing.is_none() && !f.as_built)
    });
    step_align(app, ctx);
    #[cfg(target_arch = "wasm32")]
    if browser_gear::update(app, ctx) {
        return;
    }
    // Do not turn a half-typed joint offset into a preview refusal. In particular,
    // drawing the refusal scrolls the form away from the active editor.
    if crate::dialogs_assembly::pending_offset(app, ctx) {
        if app.preview.error.take().is_some() {
            app.preview.shown_key = None;
        }
        return;
    }
    crate::dialogs_assembly::update_alignment_order(app);
    app.preview.frame_picks = crate::dialogs_align::frames::preview_picks(app);
    // Clearing an origin lets the user drag again. Show the parts where the drag will pick them up.
    app.preview.retain_joint_pose = app
        .dialog
        .as_ref()
        .is_some_and(|d| d.preview_enabled && crate::dialogs_assembly::alignment_dialog(d) && !crate::dialogs_assembly::can_drag_part(app, d));
    // A Mirror's operation follows whether a copy meets the body it was made from: Join when one
    // overlaps or touches its body, New Body when none does. It is set once for each pick of
    // bodies and plane, so an operation picked by hand afterwards stays until they change. The
    // check shown stays until the preview of new picks comes in: only one made for the current
    // picks sets the row, so a leftover for earlier picks never replaces a hand pick (#34433).
    if let Some((key, meets)) = app.preview.mirror_meets
        && app.preview.mirror_decided != Some(key)
        && app.dialog.as_ref().and_then(|d| dialog_mirror(app, d)).is_some_and(|p| mirror_key(&p) == key)
        && let Some(d) = app.dialog.as_mut().filter(|d| matches!(d.kind, crate::dialogs::Kind::Mirror))
    {
        d.extra.insert("combine".into(), Value::Bool(meets));
        app.preview.mirror_decided = Some(key);
    }
    // A plugin command's dialog: its run, on a scratch session without the plugin's grants.
    let plugin = crate::plugin_menu::preview_commands(app);
    let review_commands =
        if hole_review_model_view(app) && app.dialog.is_none() && app.tool.is_none() { crate::agent_chat::hole_review_commands(app) } else { None };
    let mut review = false;
    let mut cmds = match app.dialog.as_ref().filter(|d| d.previews() && d.preview_enabled).map(|d| crate::dialogs::preview_commands(app, d)) {
        Some(Ok(c)) if !c.is_empty() => c,
        _ if plugin.is_some() => plugin.as_ref().map(|(_, _, c)| c.clone()).unwrap_or_default(),
        _ if crate::sketch_attachment_ui::commands(app).is_some() => crate::sketch_attachment_ui::commands(app).unwrap_or_default(),
        // A parameter being edited in Change Parameters.
        _ if app.params.as_ref().and_then(|p| p.preview_commands()).is_some() => {
            app.params.as_ref().and_then(|p| p.preview_commands()).unwrap_or_default()
        }
        _ if review_commands.is_some() => {
            review = true;
            review_commands.unwrap_or_default()
        }
        // No dialog, or inputs still missing: nothing to preview, and a pick waiting for one is
        // not checked (`settle_pick` drops it).
        _ => {
            if app.preview.keep_pose() {
                app.preview.detach();
                app.preview.running_stream_key = None;
                app.preview.shown_key = None;
                app.preview.busy = false;
                app.preview.error = app.dialog.as_ref().and_then(|d| crate::dialogs::apply_commands(app, d).err());
                return;
            }
            app.preview.clear();
            crate::dialogs_frame::settle_pick(app);
            return;
        }
    };
    let mut colors = colors(app);
    // Both skins remain in a refined weld. Neither needs a cut or new-face tint.
    if cmds.iter().any(|(command, _)| command == "form.refined_weld") {
        colors.tint_new = false;
        colors.cut_tint = false;
    }
    // A hover is transient: evaluate it off the UI thread and use authored commands as
    // its fallback. Neither rejection nor leaving the candidate can author a reference.
    let candidate = app.dialog.as_ref().and_then(|d| crate::dialogs_assembly::alignment_hover_commands(app, d));
    let fallback = candidate.filter(|candidate| candidate != &cmds).map(|candidate| std::mem::replace(&mut cmds, candidate));
    // A Join the window's check evaluated: its result is shown, from that evaluation.
    let joined = if fallback.is_none() && plugin.is_none() { joined_ahead(app, &cmds) } else { None };
    if let Some((ok, _)) = &joined {
        cmds = ok.clone();
    }
    let mut key = if let Some(base) = &fallback {
        job_key(&[cmds.clone(), base.clone()].concat(), app.session.revision, colors)
    } else {
        job_key(&cmds, app.session.revision, colors)
    };
    // The File Open placement previews the SVG in a new XY sketch, even when another sketch is
    // active. An Insert SVG preview of the same file belongs to the active design instead.
    let opens_drawing = app.dialog.as_ref().is_some_and(|d| matches!(&d.kind, crate::dialogs::Kind::InsertDrawing(p) if p.opens_design()));
    let line_corner = app.dialog.as_ref().and_then(|d| d.line_corner.clone());
    if line_corner.is_some() {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (key, "round last corner").hash(&mut h);
        key = h.finish();
    }
    if opens_drawing {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (key, "open drawing").hash(&mut h);
        key = h.finish();
    }
    // A reopened dialog must not inherit a result (or an in-flight run) from the old dialog.
    if let Some((id, _, _)) = &plugin {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (key, id).hash(&mut h);
        key = h.finish();
    }
    // A Move is drawn as a layer where the view allows it (`move_preview::layered`), and built
    // where it lands where not: when the view changes between the two, it is computed again.
    if crate::move_preview::is_move(&cmds) {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (key, crate::move_preview::layered(app)).hash(&mut h);
        key = h.finish();
    }
    // The joined result and the tool alone are different pictures of the same commands. The
    // joined body stands in for bodies the view may light (a target picked by hand, or taken
    // from the face the sketch is on): it is drawn lit as they are, so the picture doesn't flash
    // between the lit body (with the tool, while the Join of new inputs runs) and an unlit
    // stand-in at every change of the inputs (#26551 in 0.56).
    let lit = joined.as_ref().map(|_| lit_bodies(app));
    if let Some(lit) = &lit {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (key, "joined", lit).hash(&mut h);
        key = h.finish();
    }
    let stream_key = stream_key(&cmds, app.session.revision, colors);
    let tool = as_new_body(&cmds).is_some() && joined.is_none();
    // What poses the preview, and the design it was computed against: a reader of the pose knows
    // what posed it and which design it belongs to.
    let source = if review {
        Some(crate::agent_chat::HOLE_REVIEW_COMMAND)
    } else {
        app.dialog.as_ref().filter(|d| d.previews() && d.preview_enabled).and_then(|d| d.command())
    };
    let revision = app.session.design_revision();
    // A plugin preview waits until its inputs stand still (#22297); a certified retry after an
    // unretried fast refusal waits until the drag ends and inputs stand still (#29568). Both
    // waits, and the time the inputs were last seen to change, run on the clock the frames are
    // drawn on, so a scripted or tested run waits the same number of frames however fast the
    // machine is (#34316). The worker's own running time, and the check that cancels obsolete
    // joint or loft work (`poll`), stay on the wall clock.
    let now = app.status_now_ms();
    let pv = &mut app.preview;
    pv.set_source(source, revision);
    pv.typing = !ctx.input(|i| i.pointer.any_down());
    pv.note_inputs(key, now);
    pv.poll(key, stream_key);
    // The Join is in: a tool still building for these inputs (the window's operation turned to
    // Join as the check came in) is not waited for, the joined body being ready to show.
    if joined.is_some() && pv.running_tool && pv.running.as_ref().is_some_and(|(k, _)| *k != key) && pv.detached.len() < DETACHED {
        pv.detach();
    }
    insert_preview_bounds(app);
    crate::dialogs_assembly::update_alignment_order(app);
    let pv = &mut app.preview;
    // The inputs are noted even when their result is the one shown: a return to them restarts
    // the wait for the next change.
    let waiting_plugin = plugin.is_some() && !pv.plugin_quiet(key, now) && pv.shown_key != Some(key);
    let pending_certify = pv.certify_retry == Some(key);
    let waiting_certify = pending_certify && !pv.certify_ready(key, now);
    let waiting = waiting_plugin || waiting_certify;
    // A refusal shown already, whose size is searched for now that the inputs stand still.
    let searches_size = pv.size_search_ready(key, now);
    if pv.running.is_none() && (pv.shown_key != Some(key) || searches_size) && !waiting {
        let certify = pv.certify_retry.take() == Some(key);
        pv.size_search = None;
        let second_pass = certify || searches_size;
        pv.started = crate::now_ms();
        pv.running_stream_key = stream_key;
        pv.running_motion = motion_key(&cmds, app.session.revision, colors).is_some();
        pv.running_loft = shapes_loft(&cmds);
        let mut job = None;
        if !second_pass && joined.is_none() {
            let mut straight = std::mem::take(&mut app.preview.straight);
            job = straight.compute(app, &cmds, colors);
            app.preview.straight = straight;
            if job.is_none() {
                let mut moving = std::mem::take(&mut app.preview.moving);
                job = moving.compute(app, &cmds, colors);
                app.preview.moving = moving;
            }
        }
        if let Some(job) = job {
            app.preview.apply(key, job);
            app.preview.busy = false;
            app.preview.request_frame(ctx);
            return;
        }
        let mut scratch = if opens_drawing { Session::default() } else { app.session.scratch() };
        if certify {
            scratch.model.set_preview_certified(true);
        } else if searches_size {
            scratch.model.set_preview_at_rest(true);
        }
        if let Some((_, id, _)) = &plugin {
            crate::plugin_menu::dry_run(&mut scratch, id);
        }
        if let Some((_, evaluated)) = &joined {
            scratch.prime(evaluated);
        }
        let revision = app.session.revision;
        spawn(
            &mut app.preview,
            key,
            scratch,
            cmds,
            colors,
            tool,
            PreviewWork { revision, fallback, joined: lit, second_pass, line_corner, ..PreviewWork::default() },
        );
        app.preview.running_plugin = plugin.is_some() && app.preview.running.is_some();
    }
    let waiting_certify_timer = (app.preview.certify_retry == Some(key) || app.preview.size_search == Some(key)) && app.preview.typing;
    app.preview.busy = app.preview.running.is_some() || waiting_plugin || waiting_certify_timer;
    // Both worker results and the web's synchronous results are ready before their first draw.
    if app.preview.shown_key == Some(key)
        && app.preview.active
        && app.preview.error.is_none()
        && let Some((id, _, _)) = &plugin
    {
        let view = app.preview.plugin_view.take();
        crate::plugin_menu::preview_drawn(app, *id, view);
    }
    // The web's synchronous spawn may have begun easing without a pending worker.
    app.preview.request_frame(ctx);
    crate::dialogs_frame::settle_pick(app);
}

/// Align's eased move (#21331): while one runs, its bodies are drawn moved part of the way, eased
/// out over [`ALIGN_EASE_MS`]; then the preview computed for the Align is shown, exactly where the
/// feature puts them. A move too small to see is shown at once. Without an Align open, nothing is
/// kept.
fn step_align(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.preview.ease_placement {
        app.preview.align_ease = None;
        app.preview.align_pose = None;
        return;
    }
    let Some(ease) = app.preview.align_ease.take() else { return };
    app.preview.shown_frame_picks = ease.picks.clone();
    let t = (crate::now_ms() - ease.start) / ALIGN_EASE_MS;
    let bodies = ease.built.replaced.clone();
    let centre = {
        let st = crate::open_meshing::session_world(&app.session);
        bodies.iter().filter_map(|n| st.body(n)).fold(Aabb3::EMPTY, |b, x| b.union(&x.mesh().bounds()))
    };
    let tiny = crate::dialogs_align::near_pose(&ease.from, &ease.to);
    let pose = (!centre.is_empty() && t < 1.0 && !tiny).then(|| crate::dialogs_align::eased_pose(&ease.from, &ease.to, centre.center(), t));
    let Some(pose) = pose else {
        app.preview.align_pose = Some(ease.to);
        let AlignEase { key, built, .. } = ease;
        app.preview.show(key, Ok(built));
        return;
    };
    // Its own look, nothing left where it was.
    let colors = Colors { cut_tint: false, ..colors(app) };
    let mut moving = std::mem::take(&mut app.preview.moving);
    let shown = moving.compute_world(app, &bodies, pose, colors);
    app.preview.moving = moving;
    let Some(Ok(shown)) = shown else {
        app.preview.align_pose = Some(ease.to);
        let AlignEase { key, built, .. } = ease;
        app.preview.show(key, Ok(built));
        return;
    };
    app.preview.show(ease.key, Ok(shown));
    app.preview.align_pose = Some(pose);
    app.preview.align_ease = Some(ease);
    ctx.request_repaint();
}

fn hole_review_model_view(app: &SolveApp) -> bool {
    !app.home.open
        && app.docs.views.active().kind == solidcraft_views::ViewKind::Model
        && !crate::render_workspace::active(app)
        && !crate::drawing_workspace::active(app)
}

/// Whether the current proposal has a preview for these exact inputs, rather than a
/// previously computed cut that is still drawn while a new one is being calculated.
pub(crate) fn hole_review_state(app: &SolveApp, commands: &[(String, Value)]) -> Result<bool, String> {
    let preview = &app.preview;
    if !hole_review_model_view(app) {
        return Err(solidcraft_ui_text::tr("ui.agent_hole_review_model_view").to_owned());
    }
    if app.dialog.is_some() || app.tool.is_some() {
        return Err(solidcraft_ui_text::tr("ui.agent_hole_review_busy").to_owned());
    }
    if preview.source != Some(crate::agent_chat::HOLE_REVIEW_COMMAND)
        || preview.shown_key != Some(job_key(commands, app.session.revision, colors(app)))
    {
        return Ok(false);
    }
    if let Some(error) = &preview.error {
        return Err(error.clone());
    }
    if preview.replaced.is_empty() {
        return Err(solidcraft_ui_text::tr("ui.agent_hole_review_no_cut").to_owned());
    }
    Ok(preview.active)
}

/// The Insert SVG/DXF preview is imported once at the sketch's origin and drawn where the window
/// has it (`paint_sketches`), so its box follows the position, size and angle too: Fit and the
/// view's depth range see where the drawing is now, not where it was imported.
fn insert_preview_bounds(app: &mut SolveApp) {
    let bounds = {
        let Some(crate::dialogs::Kind::InsertDrawing(p)) = app.dialog.as_ref().map(|d| &d.kind) else { return };
        // A Keep Z drawing is its 3D lines and points, with their heights, where the window has them.
        if p.three_d {
            let mut b = Aabb3::EMPTY;
            for pt in
                app.preview.sketches.iter().flat_map(|s| s.wires.iter().filter_map(|i| s.sketch.sketch.wires.get(*i))).flat_map(|w| w.pts.iter())
            {
                b.add(crate::dialogs_insert_drawing::placed_3d(*pt, p));
            }
            app.preview.bounds = b;
            return;
        }
        let (Some((w, h)), Some(plane)) = (p.natural, app.preview.sketches.first().map(|s| s.sketch.plane)) else { return };
        // The preview holds the drawing as imported at the sketch's origin: its middle there for
        // "middle", its file coordinates for "file origin". Its box is the drawing's own box
        // (`middle` is its centre in the file) at that anchor.
        let (mx, my) = p.middle.unwrap_or((0.0, 0.0));
        let (ax, ay) = match p.align {
            crate::dialogs_insert_drawing::Align::Origin => (0.0, 0.0),
            crate::dialogs_insert_drawing::Align::Middle => (mx, my),
        };
        let mut b = Aabb3::EMPTY;
        for (x, y) in [
            (mx - w / 2.0 - ax, my - h / 2.0 - ay),
            (mx + w / 2.0 - ax, my - h / 2.0 - ay),
            (mx + w / 2.0 - ax, my + h / 2.0 - ay),
            (mx - w / 2.0 - ax, my + h / 2.0 - ay),
        ] {
            b.add(plane.to_world(crate::dialogs_insert_drawing::placed(cad_values::Vec2::new(x, y), p)));
        }
        b
    };
    app.preview.bounds = bounds;
}

/// The commands OK runs and the Join the window's operation check evaluated for them, when the
/// window previews a Join (`cmds`, a tool's commands) and that check is done (T-4536). The
/// preview then shows the joined body from that evaluation, rather than the tool alone.
fn joined_ahead(app: &SolveApp, cmds: &[(String, Value)]) -> Option<(Vec<(String, Value)>, solidcraft_engine::Evaluated)> {
    let (_, op) = as_new_body(cmds)?;
    if op != "join" {
        return None;
    }
    let d = app.dialog.as_ref().filter(|d| d.previews() && d.preview_enabled && d.editing.is_none())?;
    let ok = crate::dialogs::apply_commands(app, d).ok()?;
    let evaluated = app.op_check.joined_for(&ok, app.session.revision)?;
    Some((ok, evaluated))
}

/// The bodies the view lights as wholes (picked, or an input of the open window such as Target
/// Bodies), in their order.
fn lit_bodies(app: &SolveApp) -> Vec<String> {
    let mut names = Vec::new();
    for item in app.highlighted() {
        if let solidcraft_engine::Sel::Body { name } = item
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    names
}

/// What tells one preview computation from another: its commands, the document revision they
/// run on and the colours.
fn job_key(cmds: &[(String, Value)], revision: u64, colors: Colors) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(cmds).unwrap_or_default().hash(&mut h);
    revision.hash(&mut h);
    format!("{colors:?}").hash(&mut h);
    h.finish()
}

/// Start computing the preview of `cmds`: for a tool feature (`tool`), only its tool.
#[cfg(not(target_arch = "wasm32"))]
fn spawn(pv: &mut PreviewState, key: u64, scratch: Session, cmds: Vec<(String, Value)>, colors: Colors, tool: bool, work: PreviewWork) {
    let (progress, revision, certify) = (work.progress.clone(), work.revision, work.second_pass);
    let (tx, rx) = std::sync::mpsc::channel();
    // Watched by `progress`, so a job left behind for other inputs skips its remaining features.
    let spawned = solidcraft_engine::kernel::kernel_thread("preview").spawn(move || {
        let outcome = scratch
            .stop_token()
            .within(|| solidcraft_engine::doc::progress::watch(work.progress.clone(), || compute_candidate(&scratch, &cmds, colors, tool, &work)));
        let _ = tx.send(with_revision(outcome, revision));
    });
    match spawned {
        Ok(_) => {
            pv.running = Some((key, rx));
            pv.running_progress = Some(progress);
            pv.running_tool = tool;
            pv.running_certified = certify;
        }
        Err(e) => pv.apply(key, Err(e.to_string())),
    }
}

/// No threads on the web: compute right away.
#[cfg(target_arch = "wasm32")]
fn spawn(pv: &mut PreviewState, key: u64, scratch: Session, cmds: Vec<(String, Value)>, colors: Colors, tool: bool, work: PreviewWork) {
    let (revision, certify) = (work.revision, work.second_pass);
    let outcome = with_revision(compute_candidate(&scratch, &cmds, colors, tool, &work), revision);
    finish_synchronous_preview(pv, key, outcome, certify);
}

#[cfg(any(test, target_arch = "wasm32"))]
fn finish_synchronous_preview(pv: &mut PreviewState, key: u64, outcome: WorkerResult, certify: bool) {
    if outcome.unretried && !certify {
        pv.certify_retry = Some(key);
    } else {
        pv.size_search = (outcome.size_unsearched && !certify).then_some(key);
        pv.apply(key, outcome.job);
    }
}

/// `outcome` with the revision its evaluation ran on ([`Evaluation::revision`]).
fn with_revision(mut outcome: WorkerResult, revision: u64) -> WorkerResult {
    if let Ok(b) = &mut outcome.job
        && let Some(e) = b.evaluated.as_mut()
    {
        e.revision = revision;
    }
    outcome
}

fn compute_candidate(scratch: &Session, cmds: &[(String, Value)], colors: Colors, tool: bool, work: &PreviewWork) -> WorkerResult {
    let (joined, fallback) = (work.joined.as_deref(), work.fallback.as_deref());
    if let Some(corner) = &work.line_corner {
        return compute_visible(scratch, cmds, colors, Some(corner));
    }
    let result = if tool {
        compute_tool_outcome(scratch, cmds, colors)
    } else if let Some(lit) = joined {
        compute_whole_outcome(scratch, cmds, colors, lit)
    } else {
        compute_outcome(scratch, cmds, colors)
    };
    if result.job.is_err()
        && let Some(base) = fallback
    {
        return compute_outcome(scratch, base, colors);
    }
    result
}

fn flange_faces(after: &ModelState, sources: &[[solidcraft_engine::doc::SheetEdgeName; 2]]) -> Vec<FlangeCornerFaces> {
    sources
        .iter()
        .filter_map(|sources| {
            let mut candidates = after.surface_sheets.iter().filter_map(|sheet| {
                let body = after.body(&sheet.body)?;
                let faces = sources.each_ref().map(|source| sheet.bend_face_indices(body, source));
                if faces.iter().any(Vec::is_empty) {
                    return None;
                }
                Some(FlangeCornerFaces { sources: sources.clone(), body: body.name.clone(), mesh: body.mesh(), faces })
            });
            let corner = candidates.next()?;
            candidates.next().is_none().then_some(corner)
        })
        .collect()
}

/// Whether a pattern or a mirror places components again: its copies are placements, which only
/// the placed world shows (#22942, #8400).
fn places_components(command: &str, params: &Value) -> bool {
    let (command, params) = match command {
        "timeline.redefine" => (params.get("command").and_then(Value::as_str).unwrap_or_default(), params.get("params").unwrap_or(&Value::Null)),
        _ => (command, params),
    };
    matches!(command, "solid.pattern.rectangular" | "solid.pattern.circular" | "solid.pattern.path" | "solid.mirror")
        && ["components", "occurrences"].iter().any(|key| match params.get(*key) {
            Some(Value::Array(list)) => !list.is_empty(),
            Some(Value::String(name)) => !name.is_empty(),
            _ => false,
        })
}

/// Whether `command` splits a body by planes into all its pieces, which Keep One Piece then picks
/// from: an edit of a split reads like a new one.
fn offers_trim_pieces(command: &str, params: &Value) -> bool {
    let split = match command {
        "timeline.redefine" => params.get("params").filter(|_| params.get("command").and_then(Value::as_str) == Some("solid.split_body")),
        _ => (command == "solid.split_body").then_some(params),
    };
    split.is_some_and(|p| p.get("trim_planes").is_some() && p.get("trim_piece").is_none())
}

fn compute_visible(s: &Session, cmds: &[(String, Value)], colors: Colors, corner: Option<&crate::sketch_line_arc::LineCorner>) -> WorkerResult {
    let preview = match s.preview_visible_world(cmds) {
        Ok(preview) => preview,
        Err(error) => return WorkerResult::err(error),
    };
    if let Some(corner) = corner
        && let Err(error) = corner.check(&preview)
    {
        return WorkerResult::settled(Err(error));
    }
    WorkerResult::settled(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut built = build(&preview.before, &preview.after, colors);
            built.bounds = state_bounds(&preview.after);
            cover_plane_faces(&mut built, &preview);
            mark_drawn_planes(&mut built, s);
            built
        }))
        .map_err(|_| "the preview failed".to_string()),
    )
}

/// Evaluate the commands on the scratch session and build the preview scene.
/// Features that add or remove a tool body (extrude, revolve, primitives with join, cut or
/// intersect) show the tool itself: tinted for join, see-through red for cut. Other features
/// show their result in place of the bodies they change. When the feature fails (a boolean the
/// kernel can't do yet), the tool body is still shown, with the error. A Joint Plate's checks come
/// with it, even when the plate is refused: nothing is drawn then, and the error stands.
pub fn compute(s: &Session, cmds: &[(String, Value)], colors: Colors) -> Job {
    compute_outcome(s, cmds, colors).job
}

fn compute_outcome(s: &Session, cmds: &[(String, Value)], colors: Colors) -> WorkerResult {
    let outcome = compute_scene(s, cmds, colors);
    // Reuse checks recorded during evaluation when the Joint Plate built cleanly; only fall back
    // to the standalone layout pass when the feature failed (or came from a cache without checks).
    if let Ok(ref b) = outcome.job
        && b.joint_plate_checks.is_some()
    {
        return outcome;
    }
    let Some(checks) = crate::dialogs_frame::joint_plate_checks(s, cmds) else { return outcome };
    let mut b = match outcome.job {
        Ok(b) => b,
        // Empty states: a scene with nothing in it.
        Err(e) => Built { error: Some(e), ..build_tool(&ModelState::default(), &ModelState::default(), colors, "join") },
    };
    b.joint_plate_checks = Some(checks);
    WorkerResult { job: Ok(b), ..outcome }
}

fn compute_scene(s: &Session, cmds: &[(String, Value)], colors: Colors) -> WorkerResult {
    if cmds.iter().any(|(command, params)| {
        matches!(
            command.as_str(),
            "sketch.redefine"
                | "sketch.mirror"
                | "sketch.move"
                | "sketch.scale"
                | "sketch.pattern.rectangular"
                | "sketch.pattern.circular"
                | "sketch.offset"
                | "sketch.point.divide"
                | "sketch.fillet"
                | "sketch.chamfer.equal_distance"
                | "sketch.chamfer.two_distance"
                | "sketch.chamfer.distance_angle"
                | "sketch.insert_svg"
                | "sketch.insert_dxf"
                | "surface.offset_curve"
        ) || matches!(
            if command == "timeline.redefine" { params.get("command").and_then(Value::as_str) } else { Some(command.as_str()) },
            Some("construct.plane.along_path" | "solid.transform_face")
        ) || places_components(command, params)
    }) {
        return compute_visible(s, cmds, colors, None);
    }
    // Joints and drives move occurrences: shown on the placed model. For trim pieces use
    // the whole preview below, which also draws them where the view shows them.
    if !cmds.iter().any(|(command, params)| offers_trim_pieces(command, params))
        && let Some(job) = crate::dialogs_assembly::world_preview(s, cmds, colors)
    {
        return WorkerResult::settled(job);
    }
    if let Some(p) = mirror_of(cmds) {
        // The reflected body alone can look like a second pocket where Join actually
        // fills the first. Evaluate the same union as OK and keep it for OK to reuse.
        let mirror = mirror_preview(s, p);
        let mut outcome = if mirror.crossing_join { compute_whole_outcome(s, cmds, colors, &[]) } else { compute_mirror_copies(s, p, colors) };
        if let Ok(b) = &mut outcome.job {
            b.mirror_meets = mirror.meets;
        }
        return outcome;
    }
    match as_new_body(cmds) {
        Some(_) => {
            let outcome = compute_tool_outcome(s, cmds, colors);
            let mut b = match outcome.job {
                Ok(b) => b,
                Err(_) => return outcome,
            };
            match s.preview(cmds) {
                Err(e) => {
                    b.error = Some(e.to_string());
                    WorkerResult::refused(Ok(b), &e)
                }
                Ok(_) => WorkerResult::settled(Ok(b)),
            }
        }
        None => compute_whole_outcome(s, cmds, colors, &[]),
    }
}

/// The whole result of `cmds`, drawn in place of the bodies it changes (a Join as the joined body,
/// not only its tool). A body the view lights (`lit`) is drawn lit where it is drawn changed, as
/// the view draws it unchanged. It is drawn where the view shows it, placed through its
/// component's occurrence (#29475): the model's own frame drew the joined body of a part turned
/// in the assembly upright beside it. Without components the world is the model.
#[cfg(test)]
pub(crate) fn compute_whole(s: &Session, cmds: &[(String, Value)], colors: Colors, lit: &[String]) -> Job {
    compute_whole_outcome(s, cmds, colors, lit).job
}

fn compute_whole_outcome(s: &Session, cmds: &[(String, Value)], colors: Colors, lit: &[String]) -> WorkerResult {
    // The model evaluated for exactly `cmds` (OK's commands) is kept for OK (#27101).
    let guard = |f: &dyn Fn() -> Built| std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|_| "the preview failed".to_string());
    let all_copies = crate::dialogs::pattern_edit_all_copies(cmds);
    let (p, mut evaluated) = match match &all_copies {
        Some(all) => s.preview_world(all).or_else(|_| s.preview_world(cmds)).map(|p| (p, None)),
        None if ready_for_ok(cmds) => s.preview_world_ready(cmds).map(|(p, model, ready)| {
            let ready = Ready(Arc::new(Mutex::new(Some(ready))));
            (p, Some(Evaluation { cmds: cmds.to_vec(), revision: 0, model, trim_pieces: Vec::new(), ready }))
        }),
        None => s
            .preview_world_evaluated(cmds)
            .map(|(p, model)| (p, Some(Evaluation { cmds: cmds.to_vec(), revision: 0, model, trim_pieces: Vec::new(), ready: Ready::default() }))),
    } {
        Ok(pair) => pair,
        // A refusal that names its faces keeps them, for the dialog to list: the model is shown
        // as it is (nothing changed), with the error. A fast preview's refusal still waits for
        // its certified retry (#29568), as any other does.
        Err(e) if e.refused_faces().is_some() => {
            let st = s.model.state();
            let mut b = match guard(&|| build(&st, &st, colors)) {
                Ok(b) => b,
                Err(failed) => return WorkerResult::settled(Err(failed)),
            };
            b.refused = e.refused_faces().cloned();
            b.error = Some(e.to_string());
            return WorkerResult::refused(Ok(b), &e);
        }
        Err(e) => return WorkerResult::err(e),
    };
    let mut combine = combine_of(s, &p.before, cmds);
    // A placed tool's ghost is drawn where the placement puts its copy, not where the
    // tool body is (#23542).
    // The design as the view shows it: with occurrence moves not captured yet.
    let shown = s.placed_document();
    if let Some(k) = combine.as_mut() {
        k.placed = combine_feature(cmds, &p).and_then(|id| {
            let (target, tool) = combine_bodies(&p, id)?;
            let frames = Frames { shown: &shown, evaluated: &p.doc, st: &p.model.state_before(id) };
            frames.placed_move(&target, &tool, p.model.combine_tool_move(&p.doc, id)?)
        });
    }
    // (A plugin run never comes here: `world_preview` draws it, [`build_plugin_run`].)
    // A Join's result keeps its target's own colour: only the material it adds is tinted
    // (`tint_new`), never the whole body in the selected colour, which hid the sketch (owner, 0.67).
    let _ = lit;
    let looks = if ready_for_ok(cmds) { weld_part_looks(&p, cmds) } else { HashMap::new() };
    let kept = kept_template(cmds);
    let mut b = match guard(&|| {
        let mut b = build_as(&p.before, &p.after, colors, combine.as_ref(), &looks);
        if let Some(name) = &kept {
            ghost_kept(&mut b, &p.before, &p.after, name, colors);
        }
        b
    }) {
        Ok(b) => b,
        Err(e) => return WorkerResult::settled(Err(e)),
    };
    if let Some(error) = b.error {
        return WorkerResult::settled(Err(error));
    }
    b.bounds = state_bounds(&p.after);
    cover_plane_faces(&mut b, &p);
    mark_drawn_planes(&mut b, s);
    // The radius a previewed fillet used when it reduced the one asked for (a new
    // fillet or an edited one: the feature the replies name).
    // What a feature reports of its result is in its own result's state, as the command's reply
    // reads it: the world state the preview draws holds the bodies placed and not these (review
    // of #29480). Its points are placed as the view shows the feature's component.
    let result = |id: u64| p.model.result(id).map(|r| &r.state);
    let features = || p.replies.iter().filter_map(|r| r.get("feature").and_then(Value::as_u64));
    b.applied = features().find_map(|id| result(id)?.fitted_range(id));
    // What the features warn of while they build: the sheet metal hardware dialog says so.
    let warnings: Vec<&str> = p.replies.iter().filter_map(|r| r.get("warning").and_then(Value::as_str)).filter(|w| !w.is_empty()).collect();
    b.warning = (!warnings.is_empty()).then(|| warnings.join(" "));
    let sealed =
        |p: &solidcraft_engine::Preview| p.model.sealed_by_cut(&p.doc, p.replies.iter().filter_map(|r| r.get("feature").and_then(Value::as_u64)));
    b.sealed = if all_copies.is_some() && features().any(|id| solidcraft_engine::doc::Model::may_seal(&p.doc, id)) {
        // Drawn with the copies an edited Pattern leaves out, for them to be picked again; what OK
        // makes has none of them, and only that says what is sealed in.
        s.preview_world(cmds).map(|made| sealed(&made)).unwrap_or_default()
    } else {
        sealed(&p)
    };
    // Read from the result, as a timeline edit's reply carries no warning.
    let asks_for_wall = |id| p.doc.feature(id).is_some_and(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Hole { min_wall: Some(_), .. }));
    let said = |id: u64| p.model.result(id).map(|r| [r.hole_past_body_note(), r.warning.as_deref().filter(|_| asks_for_wall(id))]);
    let past: Vec<&str> = features().filter_map(said).flatten().flatten().collect();
    b.hole_past_body = (!past.is_empty()).then(|| past.join(" "));
    b.boundary_sides = boundary_sides(&p);
    b.tapered = features()
        .find_map(|id| Some((id, result(id)?.tapered(id)?)))
        .map(|(id, tapers)| {
            let frame = feature_frame(&shown, &p.doc, id);
            tapers.iter().map(|(at, taper)| (frame.as_ref().map_or(*at, |m| solidcraft_engine::doc::apply_point(m, *at)), taper.clone())).collect()
        })
        .unwrap_or_default();
    if let Some((id, grown)) = features().find_map(|id| Some((id, result(id)?.grown_faces(id)?))) {
        let before = p.model.state_before(id);
        mark_grown(&mut b.scene, &before, grown, colors, world_frame(&shown, &before, &grown.body));
        b.grown = Some(grown.clone());
    }
    b.centrelines = crate::dialogs_frame::centrelines(&p);
    for id in features() {
        let Some(f) = p.doc.feature(id) else { continue };
        let Ok(Some(points)) = solidcraft_engine::doc::adapted_loft_guide(&p.doc, &p.model.state_before(id), f) else { continue };
        for body in p.after.bodies.iter().filter(|body| body.feature == id) {
            b.loft_guides.push(points.iter().map(|&point| solidcraft_engine::doc::apply_point(&body.source_transform, point)).collect());
        }
    }
    b.placed = combine_freedom(cmds, &p);
    b.align_motion = crate::dialogs_align::world_motion(s, &p, cmds);
    b.align_moves = crate::dialogs_align::shown_moves(s, &p, cmds, &b.replaced);
    if let Some((command, params)) = cmds.first() {
        let editing = if command == "timeline.redefine" { params.get("feature").and_then(Value::as_u64) } else { None };
        if command == "sheet.flange" || command == "timeline.redefine" && params.get("command").and_then(Value::as_str) == Some("sheet.flange") {
            b.flange_corners = crate::dialogs_sheet::flange_corner_sources(&p.before, &p.after, editing);
            b.flange_faces = flange_faces(&p.after, &b.flange_corners);
        }
        if offers_trim_pieces(command, params)
            && let Some(evaluation) = evaluated.as_mut()
            && let Some((id, all)) = editing
                .into_iter()
                .chain(features())
                .find_map(|id| Some((id, result(id)?)).filter(|(_, all)| all.plane_trim_pieces.contains_key(&id)))
        {
            // Each exact piece is listed once by definition name, but the preview draws its
            // mesh where every occurrence stands. Keep the world names for hover and picking.
            let (pieces, kept) = crate::dialogs::split_trim::offered(s, cmds, all, id);
            evaluation.trim_pieces = pieces
                .into_iter()
                .enumerate()
                .map(|(at, (name, piece))| TrimPiece {
                    bodies: p
                        .after
                        .bodies
                        .iter()
                        .filter(|body| body.definition_name() == name)
                        .map(|body| {
                            let mesh = body.mesh();
                            let bounds = solidcraft_engine::geom::MeshGeom::bounds(&*mesh);
                            TrimPieceBody { name: body.name.clone(), mesh, bounds }
                        })
                        .collect(),
                    kept: kept == Some(at),
                    name,
                    piece,
                })
                .collect();
        }
    }
    b.report = report(cmds, &p.replies);
    // A Living Hinge reports in Edit Feature too: the redefine's reply has no counts, so they
    // come from what the edited feature counted.
    if b.report.is_none()
        && let Some((_, r)) = cmds
            .iter()
            .zip(&p.replies)
            .find(|((c, q), _)| c == "timeline.redefine" && q.get("command").and_then(Value::as_str) == Some("solid.living_hinge"))
        && let Some(h) = r.get("feature").and_then(Value::as_u64).and_then(|id| p.after.living_hinge_report(id))
    {
        b.report = Some(serde_json::json!({
            "slots": h.slots, "rows": h.rows, "whole": h.whole, "shortened": h.shortened, "run_out": h.run_out,
            "left_out": h.left_out, "cut_length_mm": h.cut_length, "outline_length_mm": h.outline_length,
            "open_area_mm2": h.open_area, "band_width_mm": h.band_width,
        }));
    }
    // A Parting Draft, new or edited, says which features made holes or inside rounds it left as
    // drawn through their axis: they may need a core, and the dialog says so.
    if b.report.is_none()
        && let Some((_, r)) = cmds.iter().zip(&p.replies).find(|((c, q), _)| {
            c == "solid.parting_draft" || c == "timeline.redefine" && q.get("command").and_then(Value::as_str) == Some("solid.parting_draft")
        })
        && let Some(id) = r.get("feature").and_then(Value::as_u64)
        && let Some(cores) = result(id).and_then(|st| st.parting_draft_report(id)).map(|r| r.may_need_core.clone()).filter(|c| !c.is_empty())
    {
        b.report = Some(serde_json::json!({ "may_need_core": cores }));
    }
    b.evaluated = evaluated;
    b.plates = plates(&p.after, b.report.as_ref());
    let jp_id = joint_plate_feature_id(cmds, &p);
    b.joint_plate_checks = jp_id.and_then(|id| result(id)?.joint_plate_checks(id).map(<[_]>::to_vec));
    let (jp_plates, jp_groups, jp_tubes) = joint_plate_bodies(jp_id, &p, &b.replaced);
    b.plates.extend(jp_plates);
    b.joint_plate_groups = jp_groups;
    b.joint_plate_tubes = jp_tubes;
    b.members = crate::dialogs_frame::member_bodies(&p);
    WorkerResult::settled(Ok(b))
}

/// The feature id of a previewed `FrameJointPlate` (either newly created or redefined).
fn joint_plate_feature_id(cmds: &[(String, Value)], p: &solidcraft_engine::Preview) -> Option<u64> {
    use solidcraft_engine::doc::FeatureKind;
    p.replies
        .iter()
        .filter_map(|r| r.get("feature").and_then(Value::as_u64))
        .chain(cmds.iter().filter_map(|(c, params)| (c == "timeline.redefine").then(|| params.get("feature").and_then(Value::as_u64)).flatten()))
        .find(|&id| matches!(p.doc.feature(id).map(|f| &f.kind), Some(FeatureKind::FrameJointPlate { .. })))
}

/// The bodies created by a previewed `FrameJointPlate` (grouped by ticked joint index `0..n_ticked`)
/// together with any cut member tubes in `replaced` whose updated meshes live in `p.after`.
#[allow(clippy::type_complexity)]
fn joint_plate_bodies(
    feature_id: Option<u64>,
    p: &solidcraft_engine::Preview,
    replaced: &[String],
) -> (Vec<(String, Arc<Mesh>)>, Vec<(usize, Vec<String>)>, Vec<(String, Arc<Mesh>)>) {
    use solidcraft_engine::doc::{FeatureKind, joint_plate::Sides};
    let Some(id) = feature_id else {
        return (Vec::new(), Vec::new(), Vec::new());
    };
    let Some(FeatureKind::FrameJointPlate { joints, sides, .. }) = p.doc.feature(id).map(|f| &f.kind) else {
        return (Vec::new(), Vec::new(), Vec::new());
    };
    let created: Vec<_> = p.after.bodies.iter().filter(|b| b.feature == id).collect();
    let per_joint = if matches!(sides, Sides::Both) { 2 } else { 1 };
    let mut plates = Vec::new();
    let mut groups = Vec::new();
    let mut cursor = 0usize;
    for joint_idx in 0..joints.len() {
        let mut names = Vec::new();
        let mut got_plates = 0usize;
        while let Some(body) = created.get(cursor) {
            if got_plates >= per_joint {
                break;
            }
            names.push(body.name.clone());
            plates.push((body.name.clone(), body.mesh()));
            got_plates += 1;
            cursor += 1;
        }
        // Any packers immediately following this joint's plates belong to the same joint.
        while let Some(body) = created.get(cursor) {
            if !body.name.starts_with("Joint plate packer ") {
                break;
            }
            names.push(body.name.clone());
            plates.push((body.name.clone(), body.mesh()));
            cursor += 1;
        }
        if !names.is_empty() {
            groups.push((joint_idx, names));
        }
    }
    let tubes = replaced.iter().filter_map(|name| p.after.body(name).filter(|mb| mb.feature != id).map(|mb| (mb.name.clone(), mb.mesh()))).collect();
    (plates, groups, tubes)
}

/// The bodies a report's `ends` name (an Endplate Connector's plates), with their meshes in
/// `after`.
fn plates(after: &ModelState, report: Option<&Value>) -> Vec<(String, Arc<Mesh>)> {
    let ends = report.and_then(|r| r.get("ends")).and_then(Value::as_array).into_iter().flatten();
    ends.flat_map(|e| [e.get("body"), e.get("face_body")])
        .filter_map(|name| after.body(name?.as_str()?))
        .map(|b| (b.name.clone(), b.mesh()))
        .collect()
}

/// The commands whose preview reply a dialog reports on ([`Built::report`]).
const REPORTS: &[&str] = &[
    "solid.tab_slot",
    "frame.end_plate.inspect",
    "solid.living_hinge",
    "surface.tspline.fill",
    "surface.tspline.replace",
    "weld.part.place",
    "weld.part.edit",
];

/// The reply a dialog reports on. An Endplate Connector's inspect reply also carries the ends
/// its feature command (the first) left out.
fn report(cmds: &[(String, Value)], replies: &[Value]) -> Option<Value> {
    let mut r = cmds.iter().zip(replies).find(|((c, _), _)| REPORTS.contains(&c.as_str())).map(|(_, r)| r.clone())?;
    if let (Some(o), Some(left_out)) = (r.as_object_mut(), replies.first().and_then(|f| f.get("left_out"))) {
        o.insert("left_out".into(), left_out.clone());
    }
    Some(r)
}

/// The tool body of a feature that adds or removes one, built on its own (as a new body): what
/// its live preview shows, without the boolean. When even the tool fails, the feature's own
/// error. Other features: their whole preview ([`compute`]).
#[cfg(test)]
fn compute_tool(s: &Session, cmds: &[(String, Value)], colors: Colors) -> Job {
    compute_tool_outcome(s, cmds, colors).job
}

fn compute_tool_outcome(s: &Session, cmds: &[(String, Value)], colors: Colors) -> WorkerResult {
    let Some((alt, op)) = as_new_body(cmds) else { return compute_outcome(s, cmds, colors) };
    // Where the view shows it: in a component placed away from its own frame (an imported
    // part stood upright) the model's frame would draw the tool at right angles to the face.
    let tool = match s.preview_world(&alt) {
        Ok(t) => t,
        Err(e) => return WorkerResult::err(s.preview(cmds).err().unwrap_or(e)),
    };
    let mut b = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build_tool(&tool.before, &tool.after, colors, &op))) {
        Ok(b) => b,
        Err(_) => return WorkerResult::settled(Err("the preview failed".to_string())),
    };
    b.bounds = state_bounds(&tool.after);
    b.boundary_sides = boundary_sides(&tool);
    WorkerResult::settled(Ok(b))
}

/// How the boundary surfaces the previewed commands make or edit meet the faces beside them.
fn boundary_sides(p: &solidcraft_engine::Preview) -> Vec<solidcraft_engine::doc::BoundarySide> {
    let features = p.replies.iter().filter_map(|r| r.get("feature").and_then(Value::as_u64));
    features.flat_map(|id| p.model.boundary_sides(&p.doc, id).unwrap_or_default()).collect()
}

fn extrusion_params<'a>(id: &str, params: &'a Value) -> Option<&'a Value> {
    match id {
        "solid.extrude" => Some(params),
        "timeline.redefine" if params.get("command").and_then(Value::as_str) == Some("solid.extrude") => params.get("params"),
        _ => None,
    }
}

/// Check references without intersecting the tool with the target's geometry.
pub(crate) fn extrusion_target_error(s: &Session, cmds: &[(String, Value)], before: &ModelState) -> Option<String> {
    for (id, params) in cmds {
        let params = extrusion_params(id, params)?;
        let op = params.get("operation").and_then(Value::as_str).unwrap_or("new");
        if op == "new" || solidcraft_engine::doc::Operation::names_new_component(op) {
            continue;
        }
        let targets = params
            .get("targets")
            .and_then(Value::as_array)
            .filter(|targets| !targets.is_empty())
            .or_else(|| params.get("participants").and_then(Value::as_array));
        let mut found = false;
        if let Some(targets) = targets.filter(|targets| !targets.is_empty()) {
            for target in targets.iter().filter_map(Value::as_str) {
                if target == "*" {
                    found |= !before.bodies.is_empty();
                } else if let Some(component) = target.strip_prefix(solidcraft_engine::doc::PART_SCOPE) {
                    // Every body of one part (T-6296): there is one to change while the part has a body.
                    found |= component.parse::<u64>().is_ok_and(|c| before.bodies.iter().any(|b| !b.envelope && b.component == c));
                } else if before.body(target).is_some() {
                    found = true;
                } else {
                    return Some(format!("unknown body `{target}`"));
                }
            }
        } else {
            // A cut or intersect from a component with no body of its own takes part in every
            // body: the command decides that (#1234), and the preview asks it the same (#3085).
            found = params.get("faces").and_then(|_| params.get("face_body")).and_then(Value::as_str).map_or_else(
                || {
                    before.bodies.iter().any(|body| s.doc.model_body_component(body) == s.active_component)
                        || (matches!(op, "cut" | "intersect") && s.cut_takes_every_body(before))
                },
                |name| crate::open_meshing::session_world(s).body(name).is_some(),
            );
        }
        if !found && matches!(op, "cut" | "intersect") {
            return Some("there is no body to cut or intersect".into());
        }
    }
    None
}

/// The parameters of the Mirror of bodies the commands make (not a Mirror of features, whose
/// copies replay the features' own operations, nor an edit of one).
fn mirror_of(cmds: &[(String, Value)]) -> Option<&Value> {
    match cmds {
        [(command, p)] if command == "solid.mirror" && p.get("bodies").is_some() => Some(p),
        _ => None,
    }
}

struct MirrorPreview {
    meets: Option<(u64, bool)>,
    crossing_join: bool,
}

/// Touching sets Join too (#34433), but only a plane through the body can fill a cut.
fn mirror_preview(s: &Session, p: &Value) -> MirrorPreview {
    let contact = s.mirror_contact(p).ok().flatten();
    MirrorPreview {
        meets: contact.map(|c| (mirror_key(p), c != MirrorContact::Apart)),
        crossing_join: p.get("combine").and_then(Value::as_bool) == Some(true) && contact == Some(MirrorContact::Crossing),
    }
}

/// The placed scene already ran the exact Join. Pass its result to Mirror cut and OK
/// without running it again or changing which occurrences the scene shows.
pub(crate) fn finish_placed_mirror(s: &Session, cmds: &[(String, Value)], preview: solidcraft_engine::Preview, built: &mut Built) {
    let Some(p) = mirror_of(cmds) else { return };
    let mirror = mirror_preview(s, p);
    built.mirror_meets = mirror.meets;
    if mirror.crossing_join {
        let model = preview.into_evaluated();
        built.evaluated = Some(Evaluation { cmds: cmds.to_vec(), revision: 0, model, trim_pieces: Vec::new(), ready: Ready::default() });
    }
}

/// The Mirror of bodies the open dialog `d` would make, when its preview is on (the only case
/// whose operation the dialog sets by itself).
fn dialog_mirror(app: &SolveApp, d: &crate::dialogs::Dialog) -> Option<Value> {
    if !matches!(d.kind, crate::dialogs::Kind::Mirror) || !(d.previews() && d.preview_enabled) {
        return None;
    }
    let cmds = crate::dialogs::preview_commands(app, d).ok()?;
    mirror_of(&cmds).cloned()
}

/// New Body or Join was picked by hand in the Mirror dialog: it stays for the current bodies and
/// plane, so the operation the preview chooses when it comes in does not replace it.
pub(crate) fn mirror_operation_picked(app: &mut SolveApp, d: &crate::dialogs::Dialog) {
    if let Some(p) = dialog_mirror(app, d) {
        app.preview.mirror_decided = Some(mirror_key(&p));
    }
    app.preview.mirror_ok_set = None;
}

/// OK on a Mirror whose operation is not set yet for its bodies and plane (the preview has not
/// said whether a copy meets its body): set it now, on the same exact check the preview makes.
/// OK then makes the same Mirror however soon after the picks it comes (#17377).
///
/// `true` when that changed the operation the Operation row showed: OK must not apply it unseen
/// (#34433), so the window stays open with the row showing it and a note saying why
/// ([`mirror_ok_note`]); the next OK applies it, unless New Body or Join is picked by hand first.
pub(crate) fn decide_mirror_operation(app: &mut SolveApp, d: &mut crate::dialogs::Dialog) -> bool {
    let Some(p) = dialog_mirror(app, d) else { return false };
    let key = mirror_key(&p);
    if app.preview.mirror_decided == Some(key) {
        return false;
    }
    let Ok(Some(meets)) = app.session.mirror_meets(&p) else { return false };
    let shown = d.extra.get("combine").and_then(Value::as_bool).unwrap_or(false);
    d.extra.insert("combine".into(), Value::Bool(meets));
    app.preview.mirror_decided = Some(key);
    if meets == shown {
        return false;
    }
    app.preview.mirror_ok_set = Some((key, meets));
    true
}

/// The note under the Mirror dialog's Operation row after OK set the operation the row now shows
/// (#34433): Join because a copy touches its body, New Body because the copies are apart. `None`
/// once the bodies, the plane or the operation change.
pub(crate) fn mirror_ok_note(app: &SolveApp, d: &crate::dialogs::Dialog) -> Option<&'static str> {
    let (key, join) = app.preview.mirror_ok_set?;
    if d.extra.get("combine").and_then(Value::as_bool).unwrap_or(false) != join {
        return None;
    }
    if dialog_mirror(app, d).map(|p| mirror_key(&p)) != Some(key) {
        return None;
    }
    Some(if join { tr!("ui.mirror_ok_joins") } else { tr!("ui.mirror_ok_new_body") })
}

/// The bodies and plane of a Mirror's parameters, apart from its operation: what the dialog's
/// automatic operation is set for once.
fn mirror_key(p: &Value) -> u64 {
    let mut picks = p.clone();
    if let Value::Object(m) = &mut picks {
        m.remove("combine");
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    picks.to_string().hash(&mut h);
    h.finish()
}

/// Separate or just touching copies leave the picked bodies in place in the preview.
fn compute_mirror_copies(s: &Session, p: &Value, colors: Colors) -> WorkerResult {
    let mut apart = p.clone();
    if let Value::Object(m) = &mut apart {
        m.insert("combine".into(), Value::Bool(false));
    }
    let preview = match s.preview_world(&[("solid.mirror".to_string(), apart)]) {
        Ok(preview) => preview,
        Err(e) => return WorkerResult::err(e),
    };
    let sources: Vec<String> = solidcraft_engine::params::string_list_or_default(p, "bodies");
    let mut b = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build_copies(&preview.before, &preview.after, &sources, colors))) {
        Ok(b) => b,
        Err(_) => return WorkerResult::settled(Err("the preview failed".to_string())),
    };
    b.bounds = state_bounds(&preview.after);
    WorkerResult::settled(Ok(b))
}

/// A failed edit leaves the original bodies and their pick targets in the view.
fn failed_mesh(body: &ModelBody, error: &solidcraft_engine::kernel::KernelError) -> Built {
    Built { error: Some(solidcraft_engine::view::tessellation_error(body, error)), ..preview_scene(GpuScene::default()) }
}

fn preview_scene(sc: GpuScene) -> Built {
    Built {
        interaction: None,
        scene: sc,
        sketches: Vec::new(),
        replaced: Vec::new(),
        outlines: Vec::new(),
        error: None,
        refused: None,
        warning: None,
        sealed: Vec::new(),
        hole_past_body: None,
        boundary_sides: Vec::new(),
        bounds: Aabb3::EMPTY,
        applied: None,
        tapered: Vec::new(),
        grown: None,
        stopped: None,
        mirror_meets: None,
        points: Vec::new(),
        planes: Vec::new(),
        axes: Vec::new(),
        placed: None,
        flange_corners: Vec::new(),
        flange_faces: Vec::new(),
        plates: Vec::new(),
        members: Vec::new(),
        report: None,
        layer: None,
        joints: Vec::new(),
        plugin_view: None,
        align_motion: None,
        align_moves: Vec::new(),
        casts: None,
        centrelines: Vec::new(),
        loft_guides: Vec::new(),
        routes: None,
        evaluated: None,
        joint_plate_checks: None,
        joint_plate_groups: Vec::new(),
        joint_plate_tubes: Vec::new(),
    }
}

/// The bodies `after` has and `before` hasn't (a Mirror's copies) as green see-through ghosts,
/// with their outlines. A copy's triangles that lie on one of the `sources` it was made from
/// are left out: there the copy is the body's own surface (mirrored about one of its faces, or
/// a symmetric body about its middle), and the two meshes would fight in slivers.
fn build_copies(before: &ModelState, after: &ModelState, sources: &[String], c: Colors) -> Built {
    let mut sc = GpuScene::default();
    let fill = sc.color(c.mirrored);
    let edge = sc.color([c.mirrored[0], c.mirrored[1], c.mirrored[2], 255]);
    let kept: Vec<SurfaceIndex> = sources.iter().filter_map(|n| before.body(n)).filter_map(|b| SurfaceIndex::new(&b.mesh())).collect();
    let was = by_name(before);
    for a in after.bodies.iter().filter(|a| !was.contains_key(a.name.as_str())) {
        let m = match a.try_mesh() {
            Ok(mesh) => mesh,
            Err(e) => return failed_mesh(a, &e),
        };
        ghost_mesh(&mut sc, &m, fill, edge, c.shaded_edges(), |corners| !kept.iter().any(|k| on_surface(k, corners)));
    }
    preview_scene(sc)
}

/// Draws `m` as a see-through ghost in `fill`, its triangles `keep` passes, with its edges in
/// `edge`: depth-tested, as a body's own edges, since the renderer draws no on-top line of a
/// preview.
fn ghost_mesh(
    sc: &mut GpuScene,
    m: &Mesh,
    fill: crate::gpu::PaletteIndex,
    edge: crate::gpu::PaletteIndex,
    edges: ShadedEdges,
    keep: impl Fn([Vec3; 3]) -> bool,
) {
    for t in &m.triangles {
        let Some(corners) = m.tri(t) else { continue };
        if !keep(corners) {
            continue;
        }
        for k in t {
            let i = *k as usize;
            if let (Some(p), Some(n)) = (m.positions.get(i), m.normals.get(i)) {
                sc.ghost_tri(p.to_f32(), n.to_f32(), fill);
            }
        }
    }
    for (ei, e) in m.edges.iter().enumerate() {
        if let Some((ink, width)) = edges.preview_line(sc, m, ei, edge) {
            for w in e.windows(2) {
                sc.line(w[0].to_f32(), w[1].to_f32(), ink, width, false);
            }
        }
    }
}

/// The box around the bodies of `st`, from the boxes they keep ([`ModelBody::mesh_bounds`]): a
/// placed copy's mesh, its part's every triangle moved, is not made for it.
pub(crate) fn state_bounds(st: &ModelState) -> Aabb3 {
    st.bodies.iter().fold(Aabb3::EMPTY, |b, x| b.union(&x.mesh_bounds()))
}

/// The bodies of `st` by name, each the one [`ModelState::body`] finds, for a reader that asks
/// after every body of the design.
pub(crate) fn by_name(st: &ModelState) -> HashMap<&str, &ModelBody> {
    st.bodies.iter().rev().map(|b| (b.name.as_str(), b)).collect()
}

/// The tool bodies a join/cut/intersect adds: opaque and tinted for join, see-through for cut
/// (red) and intersect.
fn build_tool(before: &ModelState, after: &ModelState, c: Colors, op: &str) -> Built {
    let mut sc = GpuScene::default();
    let removed = sc.color(c.removed);
    let intersect = sc.color([c.added[0], c.added[1], c.added[2], c.removed[3]]);
    let added = sc.color(c.added);
    let edge = if op == "cut" { sc.color([c.removed[0], c.removed[1], c.removed[2], 255]) } else { sc.color(c.edge) };
    let was = by_name(before);
    for a in after.bodies.iter().filter(|a| !was.contains_key(a.name.as_str())) {
        let m = match a.try_mesh() {
            Ok(mesh) => mesh,
            Err(e) => return failed_mesh(a, &e),
        };
        for t in &m.triangles {
            for k in t {
                let i = *k as usize;
                if let (Some(p), Some(n)) = (m.positions.get(i), m.normals.get(i)) {
                    match op {
                        "cut" if !c.cut_tint => {}
                        "cut" => sc.xray_tri(p.to_f32(), n.to_f32(), removed),
                        "intersect" => sc.xray_tri(p.to_f32(), n.to_f32(), intersect),
                        _ => sc.tri(p.to_f32(), n.to_f32(), added),
                    }
                }
            }
        }
        for (ei, e) in m.edges.iter().enumerate() {
            if let Some((ink, width)) = c.shaded_edges().preview_line(&mut sc, &m, ei, edge) {
                for w in e.windows(2) {
                    sc.line(w[0].to_f32(), w[1].to_f32(), ink, width, op != "join");
                }
            }
        }
    }
    preview_scene(sc)
}

/// Whether `cmds` cut with a tool of their own, which their preview draws without the cut.
pub(crate) fn cuts_with_a_tool(cmds: &[(String, Value)]) -> bool {
    as_new_body(cmds).is_some_and(|(_, op)| op == "cut")
}

/// The same commands making a new body instead of joining, cutting or intersecting, and the
/// operation they had.
fn as_new_body(cmds: &[(String, Value)]) -> Option<(Vec<(String, Value)>, String)> {
    let mut out = cmds.to_vec();
    let mut changed: Option<String> = None;
    for (command, p) in &mut out {
        let inner = p.get("command").and_then(Value::as_str).map(str::to_string);
        // A combine's operation is between bodies that already exist: it has no new-body form
        // (and no tool body of its own to show).
        if inner.as_deref().unwrap_or(command.as_str()) == "solid.combine" {
            continue;
        }
        let p = if p.get("command").is_some() { p.get_mut("params")? } else { p };
        if let Some(op) = p.get_mut("operation")
            && let Some(o) = op.as_str().filter(|o| *o != "new" && !solidcraft_engine::doc::Operation::names_new_component(o)).map(str::to_string)
        {
            *op = Value::from("new");
            changed = Some(o);
            // Whether the body a Join runs to joins too, and whether a cut keeps the material it
            // removes (#29393), mean nothing to a new body, and are refused there.
            if let Some(map) = p.as_object_mut() {
                map.remove("to_body_apart");
                map.remove("keep_removed");
            }
        }
    }
    changed.map(|op| (out, op))
}

/// How free a previewed Combine's placement leaves its tool (#23542): `{"dof": n}`, or `{"error"}`
/// when its rules can't be met. The Combine is the one the commands make, or the feature they
/// redefine. `None` without a placement.
fn combine_freedom(cmds: &[(String, Value)], p: &solidcraft_engine::Preview) -> Option<Value> {
    let id = combine_feature(cmds, p)?;
    Some(match p.model.combine_placement(&p.doc, id)? {
        Ok(placed) => serde_json::json!({"dof": placed.dof}),
        Err(e) => serde_json::json!({"error": e.to_string()}),
    })
}

/// The Combine feature the previewed commands make, or the one they redefine.
fn combine_feature(cmds: &[(String, Value)], p: &solidcraft_engine::Preview) -> Option<u64> {
    cmds.iter().zip(&p.replies).find_map(|((command, params), reply)| match command.as_str() {
        "solid.combine" => reply.get("feature").and_then(Value::as_u64),
        "timeline.redefine" => params.get("feature").and_then(Value::as_u64),
        _ => None,
    })
}

/// A combine being previewed: its operation, its target and its tools, and where its placement
/// moves the tool's copy (a transform of the tool's own coordinates, #23542).
struct Combine {
    op: String,
    target: String,
    tools: Vec<String>,
    placed: Option<solidcraft_engine::doc::Mat>,
}

/// `m` moved by `place`: a placed tool's copy, drawn where it cuts.
fn placed_mesh(m: &Mesh, place: &solidcraft_engine::doc::Mat) -> Mesh {
    let mut out = m.clone();
    for p in &mut out.positions {
        *p = solidcraft_engine::doc::apply_point(place, *p);
    }
    for n in &mut out.normals {
        *n = solidcraft_engine::doc::apply_vector(place, *n);
    }
    for line in &mut out.edges {
        for p in line.iter_mut() {
            *p = solidcraft_engine::doc::apply_point(place, *p);
        }
    }
    out
}

/// The combine the commands make or redefine, if they do.
fn combine_of(s: &Session, before: &ModelState, cmds: &[(String, Value)]) -> Option<Combine> {
    cmds.iter().find_map(|(command, p)| {
        let p = match command.as_str() {
            "solid.combine" => p,
            "timeline.redefine" if p.get("command").and_then(Value::as_str) == Some("solid.combine") => p.get("params")?,
            _ => return None,
        };
        let mut tools = solidcraft_engine::params::string_list_or_default(p, "tools");
        if let Some(feats) = p.get("tool_features") {
            let refs: Vec<&Value> = match feats {
                Value::Array(a) => a.iter().collect(),
                one @ (Value::Number(_) | Value::String(_)) => vec![one],
                _ => Vec::new(),
            };
            for r in refs {
                let fid = match r {
                    Value::Number(n) => n.as_u64(),
                    Value::String(name) => s.doc.find_feature(name).map(|f| f.id),
                    _ => None,
                };
                if let Some(fid) = fid
                    && s.doc.feature(fid).is_some_and(|f| !f.suppressed)
                {
                    for name in before.feature_body_names(fid) {
                        if !tools.iter().any(|s| s == name) {
                            tools.push(name.to_string());
                        }
                    }
                }
            }
        }
        Some(Combine {
            op: p.get("operation").and_then(Value::as_str).unwrap_or("join").to_string(),
            target: p.get("target").and_then(Value::as_str)?.to_string(),
            tools,
            placed: None,
        })
    })
}

/// The body a sheet metal conversion the commands make or redefine keeps (Keep Original Body), if
/// one does.
fn kept_template(cmds: &[(String, Value)]) -> Option<String> {
    cmds.iter().find_map(|(command, p)| {
        let p = match command.as_str() {
            "sheet.convert" => p,
            "timeline.redefine" if p.get("command").and_then(Value::as_str) == Some("sheet.convert") => p.get("params")?,
            _ => return None,
        };
        if p.get("keep_body").and_then(Value::as_bool) != Some(true) {
            return None;
        }
        p.get("body").and_then(Value::as_str).map(str::to_string)
    })
}

/// Draws the body a conversion keeps as a see-through ghost in the body colour, with its edges,
/// standing in for it while the dialog is open: the sheet made from it lies inside it, so drawn
/// as itself the body hid the preview.
fn ghost_kept(b: &mut Built, before: &ModelState, after: &ModelState, name: &str, c: Colors) {
    let (Some(_), Some(kept)) = (before.body(name), after.body(name)) else { return };
    if b.replaced.iter().any(|r| r == name) {
        return;
    }
    let m = kept.mesh();
    let fill = b.scene.color([c.body[0], c.body[1], c.body[2], c.removed[3]]);
    let edge = b.scene.color(c.edge);
    ghost_mesh(&mut b.scene, &m, fill, edge, c.shaded_edges(), |_| true);
    // Hovered, the ghost is outlined by its own shape.
    b.outlines.push((name.to_string(), m.clone()));
    b.replaced.push(name.to_string());
    // It is still there, so its shadow is too.
    b.casts.get_or_insert_default().push(m.bounds());
}

fn same(a: &Mesh, b: &Mesh) -> bool {
    a.triangles.len() == b.triangles.len() && a.positions == b.positions
}

/// The preview scene: changed and new bodies (new surface tinted) and, as a ghost, the old
/// version of changed or removed bodies.
pub(crate) fn build_motion(before: &ModelState, after: &ModelState, mut colors: Colors) -> Built {
    colors.tint_new = false;
    colors.cut_tint = false;
    build_scene(before, after, colors, None, true, &HashMap::new(), display_quality::current())
}

pub fn build(before: &ModelState, after: &ModelState, c: Colors) -> Built {
    build_as(before, after, c, None, &HashMap::new())
}

/// [`build`] of a plugin run's preview: the bodies the run makes are drawn as Run leaves them,
/// in their own colours and see-through where they are ([`new_body_looks`]).
pub(crate) fn build_plugin_run(p: &solidcraft_engine::Preview, c: Colors) -> Built {
    build_as(&p.before, &p.after, c, None, &new_body_looks(p))
}

/// [`build`], with the body `lit` in the selected colour: the part of a moved component that
/// limits the move, beside the body that stops it, which the view lights where it stands.
pub(crate) fn build_lit(before: &ModelState, after: &ModelState, c: Colors, lit: &str) -> Built {
    build_as(before, after, c, None, &HashMap::from([(lit.to_string(), c.selected)]))
}

/// [`build`], or as a combine shows its result: in the selected colour (with any piece a cut or
/// intersect splits off its target), never tinted, and nothing drawn through the bodies. A join
/// shows the joined body alone; a cut, its tools whole as red ghosts (a kept tool too, the
/// preview standing in for it); an intersect, the tools' material it drops as yellow ghosts.
fn build_as(before: &ModelState, after: &ModelState, c: Colors, combine: Option<&Combine>, looks: &HashMap<String, [u8; 4]>) -> Built {
    build_scene(before, after, c, combine, false, looks, display_quality::current())
}

/// The colour and opacity each new body has once the previewed commands are applied (its look,
/// material or imported colour), by name: a plugin's live preview shows them as Run will
/// (#19707), a see-through one at the alpha the viewport draws it with (#33150). Bodies without
/// a colour keep the New Body colour.
fn new_body_looks(p: &solidcraft_engine::Preview) -> HashMap<String, [u8; 4]> {
    p.after
        .bodies
        .iter()
        .filter(|b| p.before.body(&b.name).is_none())
        .filter_map(|b| {
            let look = p.doc.model_display_look(b)?;
            let [r, g, blue] = look.color;
            Some((b.name.clone(), [r, g, blue, crate::viewport::glass_alpha(look.opacity, 1.0)]))
        })
        .collect()
}

/// The colours a weld-on part's preview is drawn in, those of its metal: of a new part, and of one that is changed, also where only its
/// metal is.
fn weld_part_looks(p: &solidcraft_engine::Preview, cmds: &[(String, Value)]) -> HashMap<String, [u8; 4]> {
    let mut looks = new_body_looks(p);
    let edited: Vec<u64> = cmds.iter().filter_map(|(_, p)| p.get("component")?.as_u64()).collect();
    for b in p.after.bodies.iter().filter(|b| edited.contains(&p.doc.model_body_component(b))) {
        if let Some(look) = p.doc.model_display_look(b) {
            let [r, g, blue] = look.color;
            looks.insert(b.name.clone(), [r, g, blue, crate::viewport::glass_alpha(look.opacity, 1.0)]);
        }
    }
    looks
}

/// What of a body [`build_scene`] draws: its faces, its edges, and its edges behind the model.
struct PosedStyle {
    faces: bool,
    edges: bool,
    hidden_edges: bool,
}

impl PosedStyle {
    /// A part a joint poses (`motion`) in the view's display style (`c.style`), as
    /// `viewport::body_scene` draws bodies; any other preview's body with its faces and edges.
    /// In wireframe a mesh with no edge to draw (a sphere) keeps its faces, so it never vanishes.
    fn of(motion: bool, c: Colors, mesh: &Mesh) -> PosedStyle {
        if !motion {
            return PosedStyle { faces: true, edges: true, hidden_edges: false };
        }
        match c.style {
            1 => PosedStyle { faces: true, edges: false, hidden_edges: false },
            2 => PosedStyle {
                faces: !mesh.edges.iter().enumerate().any(|(ei, e)| e.len() > 1 && mesh.edge_visible(ei)),
                edges: true,
                hidden_edges: false,
            },
            3 => PosedStyle { faces: true, edges: true, hidden_edges: true },
            _ => PosedStyle { faces: true, edges: true, hidden_edges: false },
        }
    }
}

/// Give each previewed plane made from a face the rectangle that covers that face, as the plane
/// has once it is made.
pub(crate) fn cover_plane_faces(b: &mut Built, p: &solidcraft_engine::Preview) {
    if b.planes.is_empty() {
        return;
    }
    let st = p.model.state();
    for plane in &mut b.planes {
        plane.face = p
            .doc
            .feature(plane.feature)
            .and_then(|f| solidcraft_engine::view::construction_plane_face(&p.doc, &st, f))
            // A hidden body is left out of `after`, and its face still sizes the finished plane.
            .and_then(|(body, faces)| {
                let made_from = p.after.body(&body).or_else(|| st.body(&body))?;
                crate::viewport::face_cover(&plane.plane, &made_from.mesh(), &faces)
            });
    }
}

/// Mark each previewed plane the view draws at its previewed place by itself: one that stays where
/// `s` has it, and one a joint preview moves with its part. The view draws the latter where it will
/// draw it after OK, which in an exploded view is not where the preview has it.
pub(crate) fn mark_drawn_planes(b: &mut Built, s: &Session) {
    if b.planes.is_empty() {
        return;
    }
    let moves_parts = b.interaction.is_some();
    let own = solidcraft_engine::view::construction_planes(s);
    for p in &mut b.planes {
        let with_part = moves_parts && s.doc.feature(p.feature).is_some_and(|f| f.component != 0);
        p.drawn = with_part
            || own.iter().any(|(id, _, at)| {
                *id == p.feature && at.origin.dist(p.plane.origin) < 1e-6 && at.x.dist(p.plane.x) < 1e-9 && at.y.dist(p.plane.y) < 1e-9
            });
    }
}

/// The mesh the preview draws of `a`, a body the commands made or changed, in a view of quality `q`.
/// At Normal quality the body's display plan is made first and kept with it: the mesh is made from
/// that plan, and where OK takes the previewed body, the view draws it from the plan without making
/// it again (#46478). A view of another quality draws another plan.
fn drawn_mesh(a: &ModelBody, q: DisplayQuality) -> solidcraft_engine::kernel::Result<Arc<Mesh>> {
    if q == DisplayQuality::Normal && !a.reference_ready() {
        a.warm_plan_in_place(q);
    }
    a.try_mesh()
}

/// `looks`: a body's colour by name, in place of the New Body colour for a body the commands
/// make, or of the body colour for one they change. A new body whose colour is not opaque is
/// drawn see-through. `q`: the quality the view draws at ([`drawn_mesh`]).
fn build_scene(
    before: &ModelState,
    after: &ModelState,
    c: Colors,
    combine: Option<&Combine>,
    motion: bool,
    looks: &HashMap<String, [u8; 4]>,
    q: DisplayQuality,
) -> Built {
    let mut sc = GpuScene::default();
    let added_color = sc.color(c.added);
    let body_color = sc.color(c.body);
    let new_body = sc.color(c.new_body);
    let cut_face = sc.color([c.removed[0], c.removed[1], c.removed[2], 255]);
    let selected = sc.color(c.selected);
    let edge = sc.color(c.edge);
    let wire_edge = sc.color(c.wire_edge);
    let hidden_edge = sc.color(c.hidden_edge);
    let tint_new = c.tint_new && combine.is_none();
    // Graphics' Show removed material in red leaves a combine alone: its tools' ghosts are all
    // it shows of what it does, so they always show.
    let cut_tint = c.cut_tint || combine.is_some() || (motion && c.ghost);
    let mut replaced = Vec::new();
    // Bodies a feature took material off: drawn with their cut faces red (or, for a fillet or
    // chamfer, as they are), never with a ghost of the old shape.
    let mut shrunk = Vec::new();
    let mut changed = std::collections::HashSet::new();
    let mut casts = Vec::new();
    let mut outlines = Vec::new();
    let mut points = Vec::new();
    let mut planes = Vec::new();
    let mut axes = Vec::new();
    for construct in &after.construct {
        if before.construct.iter().any(|old| old == construct) {
            continue;
        }
        match construct.geom {
            solidcraft_engine::doc::construct::ConstructGeom::Point(p) => points.push(p),
            solidcraft_engine::doc::construct::ConstructGeom::Plane(plane) => {
                planes.push(PreviewPlane { feature: construct.feature, plane, face: None, color: c.added, drawn: false });
            }
            solidcraft_engine::doc::construct::ConstructGeom::Axis { origin, dir } => axes.push((origin, dir)),
        }
    }
    let (was, now) = (by_name(before), by_name(after));
    for a in &after.bodies {
        let old_body = was.get(a.name.as_str()).copied();
        // A placement changes no surface: compare the shared source geometry before asking
        // which faces differ in world coordinates (or reading the source's old history).
        let place = old_body.and_then(|b| a.display_moved_from(b));
        // The same solid where it stood has the same mesh, which is not made to see that: this
        // asks about every body of the design, and a placed copy's is its part's every triangle
        // moved.
        // (one with a look of its own here is drawn in it, though its shape is the same)
        let looked = looks.contains_key(&a.name);
        if place == Some(IDENTITY) && !looked {
            continue;
        }
        let moved = place.is_some();
        let am = match drawn_mesh(a, q) {
            Ok(mesh) => mesh,
            Err(e) => return failed_mesh(a, &e),
        };
        let old = old_body.map(|b| b.mesh());
        if !looked && old.as_ref().is_some_and(|bm| same(bm, &am)) {
            continue;
        }
        // Material removed from a body (a hole, a pocket, a round on an outside edge): its new
        // faces are drawn in the cut colour, opaque, where they are, so the faces the feature cuts
        // show red. No ghost of the old shape and nothing seen through the body: a translucent
        // ghost of the removed material draped down a long rounded rim, and the cut faces seen
        // through the part from any side, read as a large broken shape. A combine's cut
        // shows its tools instead, as ghosts that bodies in front of them hide.
        // Not for a body only resized (Scale): smaller is not cut material, and the tint would
        // colour the whole result.
        casts.push(am.bounds());
        let lost = !moved && combine.is_none() && old.as_ref().is_some_and(|bm| am.measure().volume < bm.measure().volume - 1e-6);
        if lost {
            shrunk.push(a.name.clone());
        }
        let cut = lost && c.cut_tint && c.replaced_ghost;
        // Which of the body's faces the feature made, asked only when something is drawn from
        // the answer: the cut above, and the tint the preference offers. A changed body is
        // otherwise drawn as itself, so a preview looks like the model and nothing has to be
        // worked out face by face.
        let new_face: Vec<bool> = match &old {
            Some(bm) if !moved && (cut || tint_new) => {
                let mut new = new_faces(&am, am.tri_face.iter().max().map_or(0, |m| *m as usize + 1), bm);
                // The kernel recorded which faces the operation that made this body generated,
                // i.e. has no face of an input under it. The two answers are taken together
                // because each misses something on its own: geometry cannot see a round small
                // beside the part, which lies within its tolerance of the faces it is tangent
                // to all along both of its sides, while the record may be of a later operation
                // than the one previewed (a parameter change re-evaluates the design, and a
                // body keeps the history of whatever last made it), so the record only ever
                // adds faces to the answer.
                if let Some(history) = a.body.history() {
                    for (is_new, face) in new.iter_mut().zip(&history.faces) {
                        *is_new |= face.change == Change::Generated;
                    }
                }
                new
            }
            _ => Vec::new(),
        };
        // A combine's result is still its picked target, shown selected until OK, and so is any
        // piece a cut or intersect splits off it (a new body: a combine makes no other).
        // Hovering a cut's or intersect's target outlines what is left of it (a join's bodies are
        // outlined apart, below).
        let picked = combine.filter(|k| k.target == a.name || old.is_none());
        if let Some(k) = picked
            && k.op != "join"
        {
            outlines.push((k.target.clone(), am.clone()));
        }
        // See-through: a new body in a look of its own that is (a plugin's translucent stock
        // around the part, #33150), and with Ghost Frame Members the ones in the New Body colour.
        let (kept, glass) = if picked.is_some() {
            (selected, false)
        } else if let Some(look) = looks.get(&a.name) {
            (sc.color(*look), old.is_none() && look[3] < 255)
        } else if old.is_some() {
            (body_color, false)
        } else {
            (new_body, c.glass_new)
        };
        // A closed body in a see-through look of its own is material, as it is once applied:
        // a section caps its cut (#20870). The ghosts in the New Body colour have no cut face.
        let capped = glass && a.is_closed() && looks.contains_key(&a.name);
        // A part a joint poses is drawn in the view's display style, as the view draws it before
        // and after (#32861); a feature's preview keeps its faces and edges.
        let style = PosedStyle::of(motion, c, &am);
        // The new faces' tint, which a section's cut does not take: it is the body's colour
        // wherever the view ray leaves the body.
        let new_col = if cut {
            Some(cut_face)
        } else if tint_new {
            Some(added_color)
        } else {
            None
        };
        let new_col = new_col.filter(|_| new_face.contains(&true)).map(|col| sc.color_cut_as(col, kept));
        for (t, f) in am.triangles.iter().zip(&am.tri_face).filter(|_| style.faces) {
            let new = new_face.get(*f as usize).copied().unwrap_or(false);
            let col = match new_col {
                Some(tinted) if new => tinted,
                Some(_) | None => kept,
            };
            for k in t {
                let i = *k as usize;
                if let (Some(p), Some(n)) = (am.positions.get(i), am.normals.get(i)) {
                    if capped {
                        sc.closed_glass_tri(p.to_f32(), n.to_f32(), col, None);
                    } else if glass {
                        sc.glass_tri(p.to_f32(), n.to_f32(), col);
                    } else {
                        sc.tri(p.to_f32(), n.to_f32(), col);
                    }
                }
            }
        }
        let line = if style.faces { edge } else { wire_edge };
        for (ei, e) in am.edges.iter().enumerate() {
            if !style.edges {
                continue;
            }
            let Some((ink, width)) =
                (if style.faces { c.shaded_edges().preview_line(&mut sc, &am, ei, line) } else { am.edge_visible(ei).then_some((line, 1.3)) })
            else {
                continue;
            };
            for w in e.windows(2) {
                sc.line(w[0].to_f32(), w[1].to_f32(), ink, width, false);
                if style.hidden_edges {
                    sc.hidden_line(w[0].to_f32(), w[1].to_f32(), hidden_edge, 1.0);
                }
            }
        }
        if old.is_some() {
            replaced.push(a.name.clone());
            changed.insert(a.name.as_str());
        }
    }
    // The surface of a combine's result (its target and the pieces split off it), which a tool's
    // ghost is left off: there the tool lies on the result's faces, and where the two are meshed
    // apart they cross by up to their chord error, past the ghost's depth bias, so the ghost
    // showed through in slivers. Only a cut or intersect ghosts its tools.
    let result: Vec<SurfaceIndex> = match combine {
        Some(k) if k.op != "join" => after
            .bodies
            .iter()
            .filter(|a| a.name == k.target || !was.contains_key(a.name.as_str()))
            .filter_map(|a| SurfaceIndex::new(&a.mesh()))
            .collect(),
        _ => Vec::new(),
    };
    for b in &before.bodies {
        let gone = !now.contains_key(b.name.as_str());
        let tool = combine.is_some_and(|k| k.tools.contains(&b.name));
        // A cut's tool is shown as a ghost even when the cut keeps it, the preview standing in.
        let kept_cutter = !gone && tool && combine.is_some_and(|k| k.op == "cut");
        if !gone && !changed.contains(b.name.as_str()) && !kept_cutter {
            continue;
        }
        let m = match combine.and_then(|k| k.placed.as_ref()) {
            Some(place) if tool => std::sync::Arc::new(placed_mesh(&b.mesh(), place)),
            _ => b.mesh(),
        };
        // A join's target and tools stay apart under the pointer, as they are picked: hovered,
        // each is outlined by its own shape, not the whole joined body.
        if combine.is_some_and(|k| k.op == "join" && (tool || k.target == b.name)) {
            outlines.push((b.name.clone(), m.clone()));
        }
        // What a combine takes away: a cut, its tools whole; an intersect, its tools' material
        // outside what remains; a join, nothing. Its target's old shape is not ghosted. Nor is
        // the old shape of a body a feature took material off (its cut faces are drawn red
        // instead, above); a body it removes or moves, and a part's old pose, are.
        let fill = match combine {
            None if !motion && shrunk.contains(&b.name) => None,
            None => Some(c.removed),
            Some(k) => match (k.op.as_str(), tool) {
                ("cut", true) => Some(c.removed),
                ("intersect", true) => Some(c.lost),
                _ => None,
            },
        };
        if cut_tint
            && c.replaced_ghost
            && let Some(colour) = fill
        {
            let fill = sc.color(colour);
            // A changed body's surface it keeps is not removed material: drawn as ghost there it
            // lies on the new body's face, and where that face is curved and meshed anew (its
            // boundary moved) the two triangulations cross by up to their chord error, far past the
            // ghost's depth bias, so the ghost showed through the new face in slivers.
            let own = if motion || gone || combine.is_some() { None } else { now.get(b.name.as_str()).and_then(|a| SurfaceIndex::new(&a.mesh())) };
            for t in &m.triangles {
                let Some(corners) = m.tri(t) else { continue };
                if own.iter().chain(&result).any(|k| on_surface(k, corners)) {
                    continue;
                }
                for k in t {
                    let i = *k as usize;
                    if let (Some(p), Some(n)) = (m.positions.get(i), m.normals.get(i)) {
                        sc.ghost_tri(p.to_f32(), n.to_f32(), fill);
                    }
                }
            }
            if tool {
                // A tool's ghost has its outline in its own colour, depth-tested as a body's own
                // edges (the renderer draws no on-top line of a preview).
                let edge = sc.color([colour[0], colour[1], colour[2], 255]);
                for (ei, e) in m.edges.iter().enumerate() {
                    if let Some((ink, width)) = c.shaded_edges().preview_line(&mut sc, &m, ei, edge) {
                        for w in e.windows(2) {
                            sc.line(w[0].to_f32(), w[1].to_f32(), ink, width, false);
                        }
                    }
                }
                // Hovered, a tool drawn as a ghost of itself is outlined by its own edges.
                outlines.push((b.name.clone(), m.clone()));
            }
        }
        if gone || kept_cutter {
            replaced.push(b.name.clone());
        }
        if kept_cutter {
            casts.push(b.mesh().bounds());
        }
    }
    let sketches = after.sketches.iter().filter_map(|sketch| sketch_changes(before.sketch(sketch.feature), sketch)).collect();
    Built {
        interaction: None,
        scene: sc,
        sketches,
        replaced,
        outlines,
        error: None,
        refused: None,
        warning: None,
        sealed: Vec::new(),
        hole_past_body: None,
        boundary_sides: Vec::new(),
        bounds: Aabb3::EMPTY,
        applied: None,
        tapered: Vec::new(),
        grown: None,
        stopped: None,
        mirror_meets: None,
        points,
        planes,
        axes,
        placed: None,
        flange_corners: Vec::new(),
        flange_faces: Vec::new(),
        plates: Vec::new(),
        members: Vec::new(),
        report: None,
        layer: None,
        joints: Vec::new(),
        plugin_view: None,
        align_motion: None,
        align_moves: Vec::new(),
        casts: Some(casts),
        centrelines: Vec::new(),
        loft_guides: Vec::new(),
        routes: None,
        evaluated: None,
        joint_plate_checks: None,
        joint_plate_groups: Vec::new(),
        joint_plate_tubes: Vec::new(),
    }
}

/// The faces a Delete Face deletes beyond its pick, on the body as it was: drawn through the
/// model in the colour of material a preview drops, apart from the picked faces' selection blue.
fn mark_grown(
    sc: &mut GpuScene,
    before: &ModelState,
    grown: &solidcraft_engine::doc::GrownFaces,
    c: Colors,
    frame: Option<solidcraft_engine::doc::Mat>,
) {
    let Some(body) = before.body(&grown.body) else { return };
    let colour = sc.color(c.lost);
    // The faces are those of the body's own mesh; a body of a placed component is drawn in the
    // world, through `frame` (#29480).
    let place = |v: [f32; 3], point: bool| match &frame {
        None => v,
        Some(m) => {
            let x = Vec3::new(f64::from(v[0]), f64::from(v[1]), f64::from(v[2]));
            let y = if point { solidcraft_engine::doc::apply_point(m, x) } else { solidcraft_engine::doc::apply_vector(m, x) };
            [y.x as f32, y.y as f32, y.z as f32]
        }
    };
    crate::viewport::mesh_faces(
        &body.mesh(),
        |f| grown.faces.contains(&(f as usize)),
        |_, p, n| sc.xray_tri(place(p, true), place(n, false), colour),
    );
}

/// Combine `id`'s target and first tool, the body its placement moves.
fn combine_bodies(p: &solidcraft_engine::Preview, id: u64) -> Option<(String, String)> {
    let f = p.doc.features.iter().find(|f| f.id == id)?;
    let solidcraft_engine::doc::FeatureKind::Combine { target, tools, .. } = &f.kind else { return None };
    Some((target.to_string(), tools.first()?.to_string()))
}

/// The frame `body`'s geometry in `st` is in, placed in the world by `doc` (#29475): its
/// component's occurrence and its own offset. `None` without occurrences, where the world is the
/// model and the geometry is drawn as it is.
pub(crate) fn world_frame(doc: &solidcraft_engine::doc::Document, st: &ModelState, body: &str) -> Option<solidcraft_engine::doc::Mat> {
    if doc.occurrences.is_empty() {
        return None;
    }
    doc.body_frames(st).into_iter().find(|(name, ..)| name == body).map(|(.., frame)| frame)
}

/// Where feature `id` of `evaluated` is drawn in the world as `shown` places its component.
/// `None` without occurrences.
fn feature_frame(
    shown: &solidcraft_engine::doc::Document,
    evaluated: &solidcraft_engine::doc::Document,
    id: u64,
) -> Option<solidcraft_engine::doc::Mat> {
    if shown.occurrences.is_empty() {
        return None;
    }
    let component = evaluated.features.iter().find(|f| f.id == id)?.component;
    Some(shown.component_transform(component))
}

/// The world frames of the bodies of `st`: as the view shows them (`shown`, with occurrence moves
/// not captured yet) and as evaluation places them (`evaluated`, the design's placements).
pub(crate) struct Frames<'a> {
    pub(crate) shown: &'a solidcraft_engine::doc::Document,
    pub(crate) evaluated: &'a solidcraft_engine::doc::Document,
    pub(crate) st: &'a ModelState,
}

impl Frames<'_> {
    fn frame(&self, doc: &solidcraft_engine::doc::Document, body: &str) -> solidcraft_engine::doc::Mat {
        world_frame(doc, self.st, body).unwrap_or(solidcraft_engine::doc::IDENTITY)
    }

    /// A placed Combine's move `m` of its tool, given in the tool's own frame
    /// ([`Model::combine_tool_move`]), as a move of the tool's mesh as the view shows it onto
    /// where the cut is (reviews of #29480): out of the tool as shown, the move, into the target
    /// as evaluated places them, and out to the target as shown. Without occurrence moves not
    /// captured, `F m F⁻¹` for the tool's frame `F`; without occurrences, `m` as given.
    pub(crate) fn placed_move(&self, target: &str, tool: &str, m: solidcraft_engine::doc::Mat) -> Option<solidcraft_engine::doc::Mat> {
        use solidcraft_engine::doc::{mat_inverse, mat_mul};
        let (s_doc, s_shown) = (self.frame(self.evaluated, tool), self.frame(self.shown, tool));
        let (t_doc, t_shown) = (self.frame(self.evaluated, target), self.frame(self.shown, target));
        // shown target · into the target as evaluated · the move · out of the tool as shown
        let into = mat_mul(&mat_inverse(&t_doc)?, &s_doc);
        Some(mat_mul(&t_shown, &mat_mul(&into, &mat_mul(&m, &mat_inverse(&s_shown)?))))
    }
}

/// Does the triangle lie on the surface `index` holds: its corners, the middles of its sides
/// and its centroid all on it?
fn on_surface(index: &SurfaceIndex, [a, b, c]: [Vec3; 3]) -> bool {
    [a, b, c, (a + b) / 2.0, (b + c) / 2.0, (c + a) / 2.0, (a + b + c) / 3.0].into_iter().all(|p| index.contains(p))
}

/// Points of one face the vote in [`new_faces`] asks about: every centroid of a face with no
/// more than this many triangles, so its answer doesn't ride on where that face's rows of
/// facets happen to fall, and a spread sample of a larger one. The lookups per face stay
/// bounded, so a modeled thread's thousands of faces still cost little.
const FACE_SAMPLES: usize = 24;

/// What of `sketch` differs from `old`, the same sketch before a change: the curves whose shape
/// or points moved, the points that moved and the drawn 3D curves that changed (`None`: nothing
/// did).
pub(crate) fn sketch_changes(
    old: Option<&solidcraft_engine::doc::SolvedSketch>,
    sketch: &std::sync::Arc<solidcraft_engine::doc::SolvedSketch>,
) -> Option<SketchPreview> {
    let old_curves = old.into_iter().flat_map(|s| s.sketch.curves.iter().map(|c| (c.id.as_str(), c))).collect::<std::collections::HashMap<_, _>>();
    let old_points =
        old.into_iter().flat_map(|s| s.sketch.points.iter().map(|p| (p.id.as_str(), p.pos))).collect::<std::collections::HashMap<_, _>>();
    let indices = sketch
        .sketch
        .curves
        .iter()
        .enumerate()
        .filter_map(|(index, curve)| {
            let unchanged = old_curves.get(curve.id.as_str()).is_some_and(|previous| {
                previous.kind == curve.kind && curve.kind.point_ids().iter().all(|i| old.and_then(|s| s.sketch.point(*i)) == sketch.sketch.point(*i))
            });
            if unchanged { None } else { Some(index) }
        })
        .collect::<Vec<_>>();
    // A lead-in round's helper points are not shown in the sketch either.
    let helpers = sketch.sketch.lead_in_own_points();
    let points = sketch
        .sketch
        .points
        .iter()
        .enumerate()
        .filter_map(|(i, p)| if old_points.get(p.id.as_str()) == Some(&p.pos) || helpers.contains(&i) { None } else { Some(i) })
        .collect::<Vec<_>>();
    // Drawn 3D curves, and linked ones whose link is new or reads something else now (an Offset
    // Curve added or changed, #22414): a link that stays as it was follows the model, which a
    // sketch tool does not change.
    let old_wires = old.into_iter().flat_map(|s| s.sketch.wires.iter().map(|w| (w.id.as_str(), &w.pts))).collect::<std::collections::HashMap<_, _>>();
    let relinked = |link: &str| {
        let source = |s: &solidcraft_engine::doc::SolvedSketch| s.sketch.link(link).map(|l| l.source.clone());
        old.and_then(source) != source(sketch.as_ref())
    };
    let wires = sketch
        .sketch
        .wires
        .iter()
        .enumerate()
        .filter_map(|(i, w)| {
            let changed = old_wires.get(w.id.as_str()) != Some(&&w.pts);
            let shown = changed && w.link.as_deref().is_none_or(relinked);
            shown.then_some(i)
        })
        .collect::<Vec<_>>();
    if indices.is_empty() && points.is_empty() && wires.is_empty() {
        None
    } else {
        Some(SketchPreview { sketch: sketch.clone(), curves: indices, points, wires })
    }
}

/// Which of the `nf` faces of `m` are new surface, i.e. not on the old mesh? Each is decided by
/// a vote of points on it (triangle centroids spread over the face). One pass over `m`'s
/// triangles gathers the centroids, and the old mesh is indexed once, so the cost stays
/// near-linear however many faces there are (a modeled thread has thousands).
fn new_faces(m: &Mesh, nf: usize, old: &Mesh) -> Vec<bool> {
    let mut cents: Vec<Vec<Vec3>> = vec![Vec::new(); nf];
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        if let (Some(face), Some([a, b, c])) = (cents.get_mut(*f as usize), m.tri(t)) {
            face.push((a + b + c) / 3.0);
        }
    }
    let index = SurfaceIndex::new(old);
    cents
        .iter()
        .map(|cents| {
            let Some(index) = &index else { return true };
            if cents.is_empty() {
                return true;
            }
            let samples: Vec<&Vec3> = if cents.len() <= FACE_SAMPLES {
                cents.iter().collect()
            } else {
                // Spread by the golden ratio rather than at a fixed step: a face's triangles
                // come in rows across its curve, and a step that divides the row length would
                // ask about the same place in every row (a blend's tangent sides, say), so two
                // alike faces could be told apart by nothing but how long they are.
                let len = cents.len() as f64;
                (0..FACE_SAMPLES).filter_map(|i| cents.get(((i as f64 * 0.618_033_988_75).fract() * len) as usize)).collect()
            };
            let off = samples.iter().filter(|p| !index.contains(***p)).count();
            // More than an eighth of the face off the old surface is new surface. A blend meets
            // the faces it rounds tangentially, so the rows of facets along both of its sides
            // lie within the tolerance of the old surface and only the band through its middle
            // is clearly off: a small round on a large part never reaches the third the vote
            // asked for before, and was drawn as if it had always been there.
            off * 8 > samples.len()
        })
        .collect()
}

#[cfg(test)]
thread_local! {
    /// The triangles [`SurfaceIndex::contains`] measured a point against, on this thread: the
    /// work classifying each face against every triangle made quadratic, counted for the test that
    /// checks it stays near linear, whatever else the machine is doing (#9901).
    static TRIANGLES_MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The triangles of a mesh in a uniform grid, to ask whether a point lies on the surface (within
/// its tessellation tolerance) by looking only at the triangles near it.
struct SurfaceIndex {
    tris: Vec<[Vec3; 3]>,
    tol: f64,
    lo: [f64; 3],
    cell: [f64; 3],
    res: usize,
    cells: Vec<Vec<u32>>,
}

impl SurfaceIndex {
    /// Most triangle-in-cell entries the grid may hold; a coarser grid is used beyond it.
    const BUDGET: usize = 4_000_000;

    /// None for a mesh with no surface.
    fn new(m: &Mesh) -> Option<SurfaceIndex> {
        let bb = m.bounds();
        if bb.is_empty() {
            return None;
        }
        let tol = (bb.diagonal() * 2e-3).max(1e-4);
        let tris: Vec<[Vec3; 3]> = m.triangles.iter().filter_map(|t| m.tri(t)).collect();
        let lo = [bb.min.x - tol, bb.min.y - tol, bb.min.z - tol];
        let ext = [bb.max.x - bb.min.x + 2.0 * tol, bb.max.y - bb.min.y + 2.0 * tol, bb.max.z - bb.min.z + 2.0 * tol];
        let mut res = ((tris.len() as f64).det_cbrt().round() as usize).clamp(1, 48);
        loop {
            let cell = [ext[0] / res as f64, ext[1] / res as f64, ext[2] / res as f64];
            let mut index = SurfaceIndex { tris: Vec::new(), tol, lo, cell, res, cells: vec![Vec::new(); res * res * res] };
            let mut entries = 0usize;
            'fill: for (i, t) in tris.iter().enumerate() {
                let (a, b) = index.range(t);
                for x in a[0]..=b[0] {
                    for y in a[1]..=b[1] {
                        for z in a[2]..=b[2] {
                            entries += 1;
                            if entries > Self::BUDGET && res > 1 {
                                break 'fill;
                            }
                            if let Some(c) = index.cells.get_mut((x * res + y) * res + z) {
                                c.push(i as u32);
                            }
                        }
                    }
                }
            }
            if entries <= Self::BUDGET || res == 1 {
                index.tris = tris;
                return Some(index);
            }
            res /= 2;
        }
    }

    fn cell_of(&self, v: f64, axis: usize) -> usize {
        let (lo, cell) = (self.lo.get(axis).copied().unwrap_or(0.0), self.cell.get(axis).copied().unwrap_or(1.0));
        let k = ((v - lo) / cell).floor();
        if k.is_finite() { (k.max(0.0) as usize).min(self.res - 1) } else { 0 }
    }

    /// The cells (inclusive corners) a triangle, grown by the tolerance, touches.
    fn range(&self, t: &[Vec3; 3]) -> ([usize; 3], [usize; 3]) {
        let (mut a, mut b) = ([0; 3], [0; 3]);
        for axis in 0..3 {
            let c = t.map(|p| [p.x, p.y, p.z][axis]);
            let (lo, hi) = (c[0].min(c[1]).min(c[2]) - self.tol, c[0].max(c[1]).max(c[2]) + self.tol);
            a[axis] = self.cell_of(lo, axis);
            b[axis] = self.cell_of(hi, axis);
        }
        (a, b)
    }

    /// Does `p` lie on the surface?
    fn contains(&self, p: Vec3) -> bool {
        let (x, y, z) = (self.cell_of(p.x, 0), self.cell_of(p.y, 1), self.cell_of(p.z, 2));
        let Some(cell) = self.cells.get((x * self.res + y) * self.res + z) else { return false };
        // A cell can hold many triangles much smaller than itself (the rims of holes in a large
        // plate). Where `p` is past a triangle's box by more than the tolerance, the distance is
        // not worked out: that was most of the time of a preview (#42198).
        cell.iter().filter_map(|i| self.tris.get(*i as usize)).any(|[a, b, c]| {
            if cad_geom::simplify::is_past_triangle_box(p, *a, *b, *c, self.tol) {
                return false;
            }
            #[cfg(test)]
            TRIANGLES_MEASURED.with(|n| n.set(n.get() + 1));
            cad_geom::simplify::closest_on_triangle(p, *a, *b, *c).dist(p) < self.tol
        })
    }
}

/// The same computed sketch preview is drawn over both native GPU and CPU viewports.
pub fn paint_sketches(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    if app.preview.rolled_back {
        return;
    }
    // Offset Curve's result is a linked 3D curve of the sketch being edited, which only this
    // sketch preview draws (#22414).
    if !app.dialog.as_ref().is_some_and(|d| {
        matches!(
            d.kind,
            crate::dialogs::Kind::SketchModify(_)
                | crate::dialogs::Kind::InsertDrawing(_)
                | crate::dialogs::Kind::InsertAirfoil(_)
                | crate::dialogs::Kind::Surface(crate::dialogs_surface::Surf::OffsetCurve(_))
                | crate::dialogs::Kind::Surface(crate::dialogs_surface::Surf::Helix(_))
        ) && d.previews()
    }) {
        return;
    }
    // An Insert SVG/DXF window's preview is the drawing at the sketch's origin, moved here by
    // the window's position, size and angle: the same placement `sketch.insert_svg` applies, so
    // changing those moves this drawing without importing and evaluating it again.
    let place = match app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::InsertDrawing(p)) => Some(p),
        _ => None,
    };
    let mut budget = solidcraft_engine::render::SamplingBudget::new(32_768, 65_536);
    if let Some(corner) = app.dialog.as_ref().and_then(|d| d.line_corner.as_ref()) {
        corner.paint_trim(app, painter, proj);
    }
    let curves: usize = app.preview.sketches.iter().map(|preview| paint_sketch(preview, painter, proj, &mut budget, place)).sum();
    crate::scenario::publish_count("sketch_preview_curves", curves as f64);
}

/// Draw what a change moves in a sketch, its curves, points and 3D curves, in the preview colour;
/// returns how many curves it drew.
pub(crate) fn paint_sketch(
    preview: &SketchPreview,
    painter: &egui::Painter,
    proj: &crate::viewport::Proj,
    budget: &mut solidcraft_engine::render::SamplingBudget,
    place: Option<&crate::dialogs_insert_drawing::Place>,
) -> usize {
    let stroke = egui::Stroke::new(2.5, Tokens::get().preview_sketch);
    let sketch = &preview.sketch;
    // An Insert SVG/DXF drawing's preview is imported at the sketch's origin and put down where
    // the window has it, so its curves and its points move together and stay what OK adds.
    // On a single-axis flip, text keeps unmirrored glyph shapes at the mirrored text anchor.
    let single_flip = place.is_some_and(|p| p.flip_x != p.flip_y);
    let text_anchor = |link_id: Option<&str>| -> Option<cad_values::Vec2> {
        let link = sketch.sketch.link(link_id?)?;
        if link.kind != solidcraft_engine::sketch::LinkKind::Text {
            return None;
        }
        match link.source {
            solidcraft_engine::sketch::LinkSource::Text { at, .. } => Some(at),
            _ => None,
        }
    };
    let placed: Option<Box<dyn Fn(cad_values::Seg2) -> cad_values::Seg2>> =
        place.map(|p| Box::new(move |seg| crate::dialogs_insert_drawing::placed_seg(seg, p)) as Box<dyn Fn(_) -> _>);
    let mut text_point_anchors = std::collections::HashMap::new();
    for index in &preview.curves {
        let anchor = single_flip.then(|| sketch.sketch.curves.get(*index).and_then(|c| text_anchor(c.link.as_deref()))).flatten();
        if let (Some(p), Some(anchor)) = (place, anchor) {
            if let Some(curve) = sketch.sketch.curves.get(*index) {
                for pid in curve.kind.point_ids() {
                    text_point_anchors.entry(pid).or_insert(anchor);
                }
            }
            let text_placed = move |seg| crate::dialogs_insert_drawing::placed_text_seg(seg, anchor, p);
            crate::tools::paint_curve_placed(&sketch.sketch, *index, &sketch.plane, painter, proj, stroke, budget, Some(&text_placed));
        } else {
            crate::tools::paint_curve_placed(&sketch.sketch, *index, &sketch.plane, painter, proj, stroke, budget, placed.as_deref());
        }
    }
    for index in &preview.points {
        let point = sketch.sketch.point(*index).map(|q| match (place, text_point_anchors.get(index)) {
            (Some(p), Some(&anchor)) => crate::dialogs_insert_drawing::placed_text_point(q, anchor, p),
            (Some(p), None) => crate::dialogs_insert_drawing::placed(q, p),
            (None, _) => q,
        });
        if let Some(screen) = point.and_then(|q| proj.to_screen(sketch.plane.to_world(q))) {
            painter.circle_filled(screen, 3.0, stroke.color);
        }
    }
    // A 3D point (a corner a fillet keeps) is a dot, like a point on the plane; a curve is counted.
    let mut wires = 0;
    for wire in preview.wires.iter().filter_map(|index| sketch.sketch.wires.get(*index)) {
        let line: Vec<egui::Pos2> =
            wire.pts.iter().filter_map(|p| proj.to_screen(place.map_or(*p, |place| crate::dialogs_insert_drawing::placed_3d(*p, place)))).collect();
        if let [point] = line.as_slice() {
            painter.circle_filled(*point, 3.0, stroke.color);
        } else {
            painter.add(egui::Shape::line(line, stroke));
            wires += 1;
        }
    }
    preview.curves.len() + wires
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn split_body_plane_trim_offers_current_pieces_and_commits_the_selected_one() {
        use crate::dialogs::{self, Dialog, Kind};
        use crate::selection::{PLANES, SelInput};
        use solidcraft_engine::Sel;

        let mut h = crate::scenario::Harness::new();
        let app = &mut h.app;
        let part = app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
        app.run("solid.box", json!({"corner":[0,0,0],"length":10,"width":4,"height":5,"body_name":"Block"})).unwrap();
        let mut planes = Vec::new();
        for (name, offset) in [("Start", 2), ("End", 7)] {
            let reply = app.run("construct.plane.offset", json!({"base":"YZ","offset":offset,"name":name})).unwrap();
            planes.push(Sel::Plane { name: name.into(), feature: reply["feature"].as_u64() });
        }
        app.run("occurrence.copy", json!({"occurrence": part["occurrence"], "translate": [0,40,0]})).unwrap();
        app.run("component.activate", json!({"component": part["component"], "occurrence": part["occurrence"], "path": [part["occurrence"]]}))
            .unwrap();
        let mut d = Dialog::for_command(app, "solid.split_body").unwrap();
        d.kind = Kind::Split { sheet: 0, trim: true };
        d.inputs[0].items = vec![Sel::Body { name: "Block".into() }];
        d.inputs[1] = SelInput::new("ui.split_body.trim.planes", PLANES, true);
        d.inputs[1].items = planes;
        assert!(dialogs::apply_commands(app, &d).is_err());
        let commands = dialogs::preview_commands(app, &d).unwrap();
        assert!(commands[0].1.get("trim_piece").is_none());
        // As the window computes it: the design has a copy placed 40 mm along Y.
        let mut built = compute(&app.session, &commands, super::colors(app)).unwrap();
        let evaluation = built.evaluated.as_mut().unwrap();
        evaluation.revision = app.session.revision;
        assert_eq!(evaluation.trim_pieces.len(), 3);
        let piece = evaluation.trim_pieces.iter().find(|p| p.piece.sides == [true, false]).unwrap();
        assert_eq!(piece.bodies.len(), 2);
        let copy = piece.bodies.iter().find(|body| body.name != piece.name).unwrap();
        assert!((copy.bounds.min.y - 40.0).abs() < 1e-6);
        let middle = copy.name.clone();
        app.preview.apply(1, Ok(built));
        assert_eq!(app.preview.row_bodies_boxed(true).count(), 6);
        assert_eq!(app.preview.row_bodies_boxed(false).count(), 0);
        assert!(app.preview.body_mesh(&middle).is_some());
        app.dialog = Some(d);
        assert!(dialogs::split_trim::pick_piece(app, &middle));
        let d = app.dialog.take().unwrap();
        let apply = dialogs::apply_commands(app, &d).unwrap();
        assert_eq!(apply, dialogs::preview_commands(app, &d).unwrap());
        assert_eq!(apply[0].1["trim_piece"]["sides"], json!([true, false]));
        // With its piece picked, only that piece is left, x 2 to 7, in both places, 40 apart along Y.
        let kept = compute(&app.session, &apply, super::colors(app)).unwrap();
        assert!(kept.error.is_none() && kept.evaluated.is_none());
        let (min, max) = (kept.bounds.min, kept.bounds.max);
        for (got, want) in [(min.x, 2.0), (max.x, 7.0), (min.y, 0.0), (max.y, 44.0)] {
            assert!((got - want).abs() < 1e-6, "{min:?} to {max:?}");
        }
        let mut changed = d;
        changed.inputs[1].items.swap(0, 1);
        assert!(dialogs::apply_commands(app, &changed).is_err(), "changing plane order invalidates the pick");
        app.dialog = Some(changed);
        assert!(!dialogs::split_trim::pick_piece(app, &middle), "the previous preview cannot choose the current piece");
        let before = app.session.doc.features.len();
        let made = app.session.execute(&apply[0].0, &apply[0].1).unwrap();
        assert_eq!(app.session.doc.features.len(), before + 1);
        assert_eq!(app.session.model.state().bodies.len(), 1);
        let edit = dialogs::for_feature(app, made["feature"].as_u64().unwrap(), None).unwrap();
        let edit = dialogs::apply_commands(app, &edit).unwrap();
        assert_eq!(edit[0].1["params"]["trim_planes"], apply[0].1["trim_planes"]);
        assert_eq!(edit[0].1["params"]["trim_piece"], apply[0].1["trim_piece"]);
    }

    /// A comb with three fins 4 mm wide and `L` long, `P` apart from y = 10 on, cut at x = 16 with the fin at y = `kept`
    /// left alone, as Keep One Piece saves it. Past y = `R` the fins are cut off.
    fn split_comb(kept: i32) -> (crate::scenario::Harness, u64) {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for (name, value) in [("L", "32 mm"), ("P", "10 mm"), ("R", "70 mm")] {
            h.app.run("parameters.add", json!({"name": name, "expression": value})).unwrap();
        }
        h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 80, "height": 10, "body_name": "Comb"})).unwrap();
        for y in ["10", "10+P", "10+2*P"] {
            let fin = json!({"corner": [8, y, 0], "length": "L", "width": 4, "height": 10, "operation": "join", "targets": ["Comb"]});
            h.app.run("solid.box", fin).unwrap();
        }
        let off = json!({"corner": [8, "R", -5], "length": 60, "width": 60, "height": 40, "operation": "cut", "targets": ["Comb"]});
        h.app.run("solid.box", off).unwrap();
        h.app.run("construct.plane.offset", json!({"base": "YZ", "offset": 16, "name": "Cut"})).unwrap();
        let mut params = json!({"body": "Comb", "trim_planes": ["Cut"], "keep_name_at": null});
        let all = [("solid.split_body".to_string(), params.clone())];
        let (_, _, piece) = fins(&h.app, &all).into_iter().find(|(y, ..)| *y == kept).unwrap();
        params["trim_piece"] = piece;
        let id = h.app.run("solid.split_body", params).unwrap()["feature"].as_u64().unwrap();
        (h, id)
    }

    /// The fins that the window offers for `commands`: the least y of each in mm, its name and its selector.
    fn fins(app: &SolveApp, commands: &[(String, Value)]) -> Vec<(i32, String, Value)> {
        let pieces = compute(&app.session, commands, super::colors(app)).unwrap().evaluated.unwrap().trim_pieces;
        let fins = pieces.iter().filter(|p| p.piece.sides == [true]);
        fins.map(|p| (p.bodies[0].bounds.min.y.round() as i32, p.name.clone(), json!(p.piece))).collect()
    }

    /// Open the split for editing. Returns the name of the fin at each y.
    fn edit_comb(h: &mut crate::scenario::Harness, id: u64) -> HashMap<i32, String> {
        h.app.edit_feature(id);
        let commands = crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let names = fins(&h.app, &commands).into_iter().map(|(y, name, _)| (y, name)).collect();
        h.frames_after_preview(6);
        names
    }

    /// What the row Piece to Keep shows as chosen.
    fn shown_piece(h: &crate::scenario::Harness) -> String {
        let nodes = &h.output.accesskit_update.as_ref().unwrap().nodes;
        nodes.iter().filter(|(_, node)| node.label() == Some("Piece to Keep")).find_map(|(_, node)| node.value()).unwrap().to_string()
    }

    fn choose_piece(h: &mut crate::scenario::Harness, option: &str) {
        h.step(&json!({"click": {"handle": "dialog:Piece to Keep"}})).unwrap();
        h.step(&json!({"click": {"handle": format!("dialog:Piece to Keep:{option}")}})).unwrap();
        h.frames_after_preview(6);
        assert_eq!(shown_piece(h), option);
    }

    /// OK. Returns the least y of the fin that is left then.
    fn finish_comb(h: &mut crate::scenario::Harness) -> i32 {
        h.step(&json!({"widget": "OK"})).unwrap();
        // An edit is applied off the UI thread.
        let began = std::time::Instant::now();
        while h.app.applying.is_some() && began.elapsed().as_secs() < 60 {
            h.frame();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frames(2);
        assert!(h.app.dialog.is_none(), "{:?} {:?}", h.app.preview.error, h.app.dialog.as_ref().map(|d| &d.error));
        kept_fin(h)
    }

    /// The least y of the fin that is left, where nothing in the design fails.
    fn kept_fin(h: &crate::scenario::Harness) -> i32 {
        let failed: Vec<_> = h.app.session.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(failed.is_empty(), "{failed:?}");
        let state = h.app.session.model.state();
        assert_eq!(state.bodies.len(), 1);
        state.body("Comb").unwrap().body.exact_bounds().unwrap().min.y.round() as i32
    }

    /// The third fin is kept. At L = 40 the point it was picked by is no longer its middle, at P = 12 it is in no fin,
    /// and at P = 20 it is the middle of the second one.
    #[test]
    fn split_body_edit_shows_the_piece_the_split_keeps() {
        let (mut h, id) = split_comb(30);
        for (name, value, third) in [("L", 40, 30), ("L", 32, 30), ("P", 12, 34), ("P", 20, 50), ("P", 10, 30)] {
            h.app.run("parameters.change", json!({"name": name, "expression": format!("{value} mm")})).unwrap();
            assert_eq!(kept_fin(&h), third, "{name} = {value}");
            let saved = h.app.session.doc.feature(id).unwrap().kind.clone();
            let names = edit_comb(&mut h, id);
            assert_eq!(names.len(), 3);
            assert_eq!(shown_piece(&h), names[&third], "{name} = {value}");
            assert_eq!(finish_comb(&mut h), third, "{name} = {value}, OK");
            assert_eq!(h.app.session.doc.feature(id).unwrap().kind, saved, "OK alone changes nothing");
        }
    }

    /// At P = 20 the second fin is where the third one was when it was picked. Each of the two can be chosen, from the
    /// list and in the view, after the other one or before it.
    #[test]
    fn split_body_edit_takes_the_piece_at_the_saved_point() {
        for (in_view, order) in [(false, [30, 50]), (false, [50, 30]), (true, [30, 50]), (true, [50, 30])] {
            let (mut h, id) = split_comb(30);
            h.app.run("parameters.change", json!({"name": "P", "expression": "20 mm"})).unwrap();
            for y in order {
                let names = edit_comb(&mut h, id);
                choose_piece(&mut h, "Select a piece");
                if in_view {
                    assert!(crate::dialogs::split_trim::pick_piece(&mut h.app, &names[&y]));
                    h.frames_after_preview(6);
                    assert_eq!(shown_piece(&h), names[&y]);
                } else {
                    choose_piece(&mut h, &names[&y]);
                }
                assert_eq!(finish_comb(&mut h), y, "in the view: {in_view}, {order:?}");
            }
        }
    }

    /// The kept fin is cut away, and one fin is left on its side of the plane. The split fails, and its window shows no
    /// piece as chosen, so the one that is left can be picked.
    #[test]
    fn split_body_edit_shows_no_piece_where_the_kept_one_is_gone() {
        let (mut h, id) = split_comb(20);
        h.app.run("parameters.change", json!({"name": "R", "expression": "20 mm"})).unwrap();
        assert!(h.app.session.model.result(id).unwrap().error.is_some());
        let names = edit_comb(&mut h, id);
        assert_eq!(names.keys().collect::<Vec<_>>(), [&10]);
        assert_eq!(shown_piece(&h), "Select a piece");
        let refused = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
        assert_eq!(refused, "Select the piece to keep.");
        assert!(crate::dialogs::split_trim::pick_piece(&mut h.app, &names[&10]));
        h.frames_after_preview(6);
        assert_eq!(shown_piece(&h), names[&10]);
        assert_eq!(finish_comb(&mut h), 10);
    }

    #[test]
    fn tool_preview_follows_tab_without_recolouring_removal_or_idle_previews() {
        for dark in [false, true] {
            for vision in solidcraft_theme::ColorVision::ALL {
                let t = Tokens::themed(dark, vision);
                let base = Colors::from_tokens(&t);
                for tab in ["MODEL", "SKETCH", "SURFACE", "ASSEMBLE", "INSERT", "INSPECT", "MANAGE", "VIEW", "SHEET METAL", "RENDER"] {
                    for active in [false, true] {
                        let colors = Colors::for_tool(&t, tab, active);
                        assert_eq!(colors.removed, base.removed);
                        assert_eq!(colors.body, base.body);
                        assert_eq!(colors.edge, base.edge);
                        if !active || crate::workspace::tab_accent(&t, tab).color == t.accent {
                            assert_eq!(colors.added, base.added);
                            assert_eq!(colors.new_body, base.new_body);
                        } else {
                            let accent = crate::workspace::tab_accent(&t, tab);
                            assert_eq!(colors.added, accent.color.to_srgba_unmultiplied());
                            assert_ne!(colors.new_body, colors.added);
                        }
                    }
                }
            }
        }
    }

    /// The Living Hinge dialog's report lines read the preview's reply, new and in Edit Feature;
    /// a later rule for Tab and Slot's report had replaced it, so the dialog showed none.
    /// A post with a round on its top rim, and the commands that make the round 5 mm.
    fn post_to_round() -> (Session, Vec<(String, Value)>) {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"radius": 20, "height": 30, "body_name": "Post"})).unwrap();
        (s, vec![("solid.fillet".to_string(), json!({"edges": [[20, 0, 30]], "radius": 5}))])
    }

    /// Everything of a body's mesh and display plan the view draws.
    fn drawn(b: &ModelBody) -> String {
        format!("{:?} {:?}", b.mesh(), b.display_plan_at(DisplayQuality::Normal))
    }

    /// #46478: the display plan of a body is made once, for its preview. Where the session takes the
    /// body the preview built, as OK does, it holds the preview's own plan and mesh before the view
    /// asks for them, and both are what the same commands give without a preview.
    #[test]
    fn a_body_taken_from_the_preview_keeps_its_display_plan() {
        if std::thread::available_parallelism().map_or(1, usize::from) < 2 {
            // (with one core the checks run in line and the round is built again)
            return;
        }
        let q = DisplayQuality::Normal;
        let (mut s, cmds) = post_to_round();
        let (p, evaluated) = s.preview_world_evaluated(&cmds).unwrap();
        let previewed = p.after.body("Post").unwrap();
        assert!(!previewed.display_plan_made(q) && !previewed.reference_ready(), "nothing drawn yet");
        let mesh = drawn_mesh(previewed, q).unwrap();
        assert!(previewed.display_plan_made(q), "the preview keeps the plan it draws from");
        let plan = previewed.display_plan_at(q).unwrap();

        s.prime_also(&evaluated);
        for (id, params) in &cmds {
            s.execute(id, params).unwrap();
        }
        s.unprime();
        let state = s.world_state().unwrap();
        let taken = state.body("Post").unwrap();
        assert!(taken.display_plan_made(q) && taken.reference_ready(), "planned again after OK");
        assert!(Arc::ptr_eq(&plan, &taken.display_plan_at(q).unwrap()) && Arc::ptr_eq(&mesh, &taken.mesh()));

        let (mut alone, _) = post_to_round();
        for (id, params) in &cmds {
            alone.execute(id, params).unwrap();
        }
        let state = alone.world_state().unwrap();
        let built = state.body("Post").unwrap();
        // The mesh first: planned apart from the display plan, as a preview did before.
        built.mesh();
        assert!(!built.display_plan_made(q));
        assert_eq!(drawn(taken), drawn(built));
    }

    /// #46478: the preview's whole scene leaves the plan with the bodies it drew, and only with them.
    #[test]
    fn the_preview_scene_keeps_the_plans_of_the_bodies_it_draws() {
        let (mut s, cmds) = post_to_round();
        s.execute("solid.box", &json!({"corner": [50, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "Other"}))
            .unwrap();
        let (p, _) = s.preview_world_evaluated(&cmds).unwrap();
        // (given here: another test's window may set the process's own quality at any moment)
        build_scene(&p.before, &p.after, colors(), None, false, &HashMap::new(), DisplayQuality::Normal);
        let made = |name: &str| p.after.body(name).unwrap().display_plan_made(DisplayQuality::Normal);
        assert!(made("Post"));
        assert!(!made("Other"), "a body the commands leave alone is not planned for the preview");
    }

    /// #46478: in a view of another quality the preview draws the same mesh and makes no plan the view
    /// would not use.
    #[test]
    fn a_preview_in_another_display_quality_makes_no_plan() {
        let (s, cmds) = post_to_round();
        let normal = s.preview_world_evaluated(&cmds).unwrap().0;
        let expected = drawn_mesh(normal.after.body("Post").unwrap(), DisplayQuality::Normal).unwrap();
        for q in [DisplayQuality::Coarse, DisplayQuality::Fine, DisplayQuality::Ultra] {
            // (a session of its own: the evaluation cache would hand out the body drawn before)
            let (s, cmds) = post_to_round();
            let p = s.preview_world_evaluated(&cmds).unwrap().0;
            let b = p.after.body("Post").unwrap();
            let mesh = drawn_mesh(b, q).unwrap();
            assert_eq!(format!("{mesh:?}"), format!("{expected:?}"), "{q:?}");
            assert!(DisplayQuality::ALL.iter().all(|q| !b.display_plan_made(*q)), "{q:?}");
        }
    }

    /// Three studs from x = -20, each 30 on, stand at -20, 10 and 40: the plate ends at 40, so the third is left out and told.
    #[test]
    fn a_weld_on_part_preview_tells_what_is_left_out_w913() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 80, "width": 40, "height": 8, "corner": [-40, -20, -8], "body_name": "Plate"})).unwrap();
        let params = json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[-20, 0, 0]], "layout": {"row": {"count": 3, "pitch": 30, "along": [1, 0, 0]}}});
        let built = compute(&s, &[("weld.part.place".to_string(), params)], colors()).unwrap();
        let left: Vec<u64> = built.report.iter().filter_map(|r| r["left_out"].as_array()).flatten().filter_map(|l| l["place"].as_u64()).collect();
        assert_eq!(left, [3], "{:?}", built.report);
    }

    /// A weld-on part is shown in the colour of the metal picked, before OK: a new one, and one that stands already and has only its metal
    /// changed.
    #[test]
    fn a_weld_on_part_preview_has_the_colour_of_its_metal() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 80, "width": 40, "height": 8, "corner": [-40, -20, -8], "body_name": "Plate"})).unwrap();
        let shows = |s: &Session, id: &str, p: Value, metal: &str| {
            let [r, g, b] = s.doc.material_look(metal).unwrap().color;
            let built = compute(s, &[(id.to_string(), p)], colors()).unwrap();
            count(&built.scene, &built.scene.tris, crate::gpu::TRI_SIZE, [r, g, b, 255]) > 0
        };
        let stud = json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[0, 0, 0]], "material": "Brass"});
        assert!(shows(&s, "weld.part.place", stud.clone(), "Brass"));
        let id = s.execute("weld.part.place", &stud).unwrap()["component"].clone();
        assert!(shows(&s, "weld.part.edit", json!({"component": id, "material": "Aluminum"}), "Aluminum"));
    }

    #[test]
    fn a_living_hinge_preview_keeps_its_report() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 120, "width": 80, "height": 3, "body_name": "Wall"})).unwrap();
        s.execute("sketch.create", &json!({"plane": "XY", "offset": 3, "name": "HingeArea"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [40, 0], "p1": [80, 80]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let params = json!({"sketch": "HingeArea", "slot_length": 20, "bridge": 3, "row_spacing": 1.5, "angle": "90 deg"});
        let built = compute(&s, &[("solid.living_hinge".to_string(), params.clone())], colors()).unwrap();
        assert_eq!(built.report.as_ref().and_then(|r| r["slots"].as_u64()), Some(95), "{:?}", built.report);

        let id = s.execute("solid.living_hinge", &params).unwrap()["feature"].as_u64().unwrap();
        let mut edit = params;
        edit["row_spacing"] = json!(2);
        let cmd = ("timeline.redefine".to_string(), json!({"feature": id, "command": "solid.living_hinge", "params": edit}));
        let built = compute(&s, &[cmd], colors()).unwrap();
        let slots = built.report.as_ref().and_then(|r| r["slots"].as_u64());
        assert!(slots.is_some_and(|n| n > 0 && n < 95), "{:?}", built.report);
    }

    fn colors() -> Colors {
        Colors {
            body: [1, 1, 1, 255],
            added: [2, 2, 2, 255],
            new_body: [4, 4, 4, 255],
            removed: [3, 3, 3, 100],
            lost: [5, 5, 5, 100],
            selected: [7, 7, 7, 255],
            mirrored: [6, 6, 6, 100],
            edge: [0, 0, 0, 255],
            ghost: true,
            tint_new: true,
            cut_tint: true,
            replaced_ghost: true,
            glass_new: false,
            style: 0,
            wire_edge: [8, 8, 8, 255],
            hidden_edge: [9, 9, 9, 255],
        }
    }

    #[test]
    fn a_unit_prefix_waits_before_scheduling_the_next_preview() {
        let ctx = crate::fonts::test_context();
        crate::params_dialog::install_expressions(&ctx);
        let mut harness = crate::scenario::Harness::new();
        let app = &mut harness.app;
        let mut text = "2".to_owned();
        let mut id = egui::Id::NULL;
        crate::ui_kit::test_support::raw_frame(&ctx, egui::RawInput { time: Some(0.0), ..Default::default() }, |ui| {
            id = crate::ui_kit::checked_field(ui, &mut text, "", false).1.id;
        });
        ctx.memory_mut(|m| m.request_focus(id));
        crate::ui_kit::test_support::raw_frame(
            &ctx,
            egui::RawInput { time: Some(0.01), events: vec![egui::Event::Text("m".into())], ..Default::default() },
            |ui| {
                crate::ui_kit::checked_field(ui, &mut text, "", false);
            },
        );
        app.preview.active = true;
        text = "2mm".into();
        // As in the app, scheduling precedes this frame's dialog inputs.
        crate::ui_kit::test_support::raw_frame(&ctx, egui::RawInput { time: Some(0.02), ..Default::default() }, |ui| {
            update(app, ui.ctx());
            assert!(app.preview.active, "retain the preview while the previous pass's unit is pending");
            crate::ui_kit::checked_field(ui, &mut text, "", false);
        });
        crate::ui_kit::test_support::raw_frame(&ctx, egui::RawInput { time: Some(0.03), ..Default::default() }, |ui| {
            update(app, ui.ctx());
            assert!(!app.preview.active, "the completed value reaches the scheduler immediately; no dialog clears this preview");
        });
    }

    #[test]
    fn synchronous_placement_preview_requests_first_animation_repaint() {
        let ctx = egui::Context::default();
        for _ in 0..8 {
            let _ = ctx.run_ui(Default::default(), |_| {});
            if !ctx.has_requested_repaint() {
                break;
            }
        }
        assert!(!ctx.has_requested_repaint());
        let mut pv = PreviewState { ease_placement: true, ..Default::default() };
        let mut result = pose();
        let mut motion = solidcraft_engine::doc::IDENTITY;
        motion[3][0] = 10.0;
        result.align_motion = Some(motion);
        // The web's synchronous spawn applies its result without starting a worker.
        finish_synchronous_preview(&mut pv, 1, WorkerResult::settled(Ok(result)), false);
        assert!(pv.align_ease.is_some());
        assert!(!pv.busy && pv.running.is_none());
        // This is the same final scheduler reached after synchronous spawn in update().
        pv.request_frame(&ctx);
        assert!(ctx.has_requested_repaint());
    }

    #[test]
    fn align_frame_match_does_not_relabel_an_old_animation_when_picks_change() {
        use crate::dialogs_align::frames::preview_picks;
        let mut h = crate::scenario::Harness::new();
        h.app.start("solid.align");
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("match_axes".into(), json!([true, true, true, true, true, true]));
        d.awaiting_pick = false;
        d.inputs[2].items = vec![solidcraft_engine::Sel::JointOrigin { name: "First".into() }];
        let mut pv = PreviewState { frame_picks: preview_picks(&h.app), ..Default::default() };
        pv.apply(1, Ok(pose()));
        assert!(pv.keep_pose());
        // A refused change leaves the part up where it is shown, and what is lit on it there.
        let shown = solidcraft_engine::doc::rigid(cad_values::Vec3::X, cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.0);
        pv.align_pose = Some(shown);
        pv.apply(1, Err("invalid alignment".into()));
        assert!(pv.active && pv.align_body_at("Lid") == Some(shown));
        pv.error = None;
        h.app.dialog.as_mut().unwrap().inputs[2].items = vec![solidcraft_engine::Sel::JointOrigin { name: "Second".into() }];
        pv.frame_picks = preview_picks(&h.app);
        pv.show(1, Ok(pose()));
        assert!(!pv.keep_pose());
        pv.apply(2, Err("invalid alignment".into()));
        assert!(!pv.active);
    }

    #[test]
    fn correcting_inputs_clears_old_errors_and_discards_late_old_jobs() {
        let mut pv = PreviewState {
            shown_key: Some(1),
            error: Some("unknown_angle".into()),
            active: true,
            replaced: vec!["Turn".into()],
            key: 9,
            ..PreviewState::default()
        };
        let (tx, rx) = std::sync::mpsc::channel();
        pv.running = Some((1, rx));
        pv.poll(2, None);
        assert!(pv.error.is_none(), "the corrected inputs can Apply while their preview computes");
        assert!(pv.running.is_some());
        assert!(pv.active);
        assert_eq!(pv.replaced, ["Turn"]);
        assert_eq!(pv.key, 9, "the last good geometry stays visible");
        tx.send(WorkerResult::settled(Err("unknown_angle".into()))).unwrap();
        pv.poll(2, None);
        assert!(pv.error.is_none(), "a late obsolete result cannot disable Apply again");
        assert!(pv.running.is_none());
        assert_eq!(pv.shown_key, Some(1));
        assert_eq!(pv.key, 9);

        let (tx, rx) = std::sync::mpsc::channel();
        pv.running = Some((2, rx));
        tx.send(WorkerResult::settled(Err("current invalid expression".into()))).unwrap();
        pv.poll(2, None);
        assert_eq!(pv.error.as_deref(), Some("current invalid expression"));
        assert_eq!(pv.shown_key, Some(2));
        assert!(!pv.active && pv.replaced.is_empty(), "the current inputs failed: nothing is previewed (#3254)");
        assert_ne!(pv.key, 9, "the viewport takes the empty scene");
        pv.poll(2, None);
        assert_eq!(pv.error.as_deref(), Some("current invalid expression"), "current errors still prevent invalid Apply");
    }

    /// #18722: a fillet refused for a radius the drag has already left is not shown, but the
    /// largest radius that fits it names is kept for its setup (every input but the radius), so
    /// the arrow can stop there. Another setup (other edges) does not take it.
    #[test]
    fn an_obsolete_refusal_still_gives_the_largest_fit_of_its_setup() {
        use solidcraft_engine::kernel::BlendFit;
        let mut pv = PreviewState::default();
        let (tx, rx) = std::sync::mpsc::channel();
        pv.running = Some((1, rx));
        pv.running_stream_key = Some(7);
        tx.send(WorkerResult::settled(Err(
            "the fillet is larger than the faces beside its edges allow; the largest radius that fits is 19.5 mm".into()
        )))
        .unwrap();
        // The radius moved on (key 2) within the same setup (7).
        pv.poll(2, Some(7));
        assert!(pv.error.is_none(), "the refusal was for a radius left behind");
        assert_eq!(pv.largest_fit(), Some(BlendFit::Radius(19.5)));
        // Other edges: another setup, no size to stop at.
        pv.poll(3, Some(8));
        assert_eq!(pv.largest_fit(), None);
        pv.poll(2, Some(7));
        assert_eq!(pv.largest_fit(), Some(BlendFit::Radius(19.5)), "back to the same setup");
        // A refusal naming no size leaves the one known.
        let (tx, rx) = std::sync::mpsc::channel();
        pv.running = Some((2, rx));
        pv.running_stream_key = Some(7);
        tx.send(WorkerResult::settled(Err("the operation failed".into()))).unwrap();
        pv.poll(2, Some(7));
        assert_eq!(pv.largest_fit(), Some(BlendFit::Radius(19.5)));
        // A closed window forgets it.
        pv.clear();
        pv.poll(2, Some(7));
        assert_eq!(pv.largest_fit(), None);
    }

    /// #36093: a size named only because the round stays on its faces there is no most a drag may
    /// reach, since larger ones build as well. The slab beside a drum took 0.475 mm so while 5.1 mm
    /// and more built, and the arrow came back to 0.475.
    #[test]
    fn a_size_that_only_stays_on_its_faces_does_not_stop_a_drag() {
        use solidcraft_engine::kernel::BlendFit;
        for (note, cap) in [("", Some(BlendFit::Radius(0.475))), (", where it stays on its faces; a larger one may build too", None)] {
            let mut pv = PreviewState::default();
            let (tx, rx) = std::sync::mpsc::channel();
            pv.running = Some((1, rx));
            pv.running_stream_key = Some(7);
            let why = format!("the fillet is larger than the faces beside its edges allow; it builds at a radius of 0.475 mm{note}");
            tx.send(WorkerResult::settled(Err(why))).unwrap();
            pv.poll(2, Some(7));
            assert_eq!(pv.largest_fit(), cap, "{note:?}");
        }
    }

    #[test]
    fn a_joint_preview_does_not_report_a_pose_from_an_older_design() {
        fn finish_preview(h: &mut crate::scenario::Harness) {
            for _ in 0..8 {
                let Some((key, rx)) = h.app.preview.running.take() else { break };
                let outcome = rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
                h.app.preview.running_stream_key = None;
                h.app.preview.running_tool = false;
                h.app.preview.running_motion = false;
                h.app.preview.apply(key, outcome.job);
                h.frame();
            }
            assert!(!h.app.preview.busy, "the real preview workers completed");
        }
        fn angle(reply: &Value, joint: u64) -> f64 {
            let reached = reply["result"]["pose"]["joints"].as_array().unwrap().iter().find(|j| j["joint"] == joint).unwrap();
            assert_eq!(reached["values"][0]["unit"], "deg");
            reached["values"][0]["value"].as_f64().unwrap()
        }

        let (mut h, arm, _) = crate::control::tests::joint_drive_design();
        let started = h.call("ui.start", json!({"command": "joint.drive", "params": {"joint": arm, "values": [45]}}));
        assert_eq!(started["ok"], true, "{started}");
        finish_preview(&mut h);
        let first = h.call("control.joint_pose", json!({}));
        assert_eq!(first["ok"], true, "{first}");
        assert_eq!(first["result"]["busy"], false, "{first}");
        assert!((angle(&first, arm) - 45.0).abs() < 1e-6);
        let generation = first["result"]["pose"]["generation"].as_u64().unwrap();

        // Hold only scheduling: the real UI may not detach this empty receiver as stale.
        let (held, rx) = std::sync::mpsc::channel::<WorkerResult>();
        h.app.preview.running = Some((h.app.preview.shown_key.unwrap(), rx));
        h.app.preview.running_progress = None;
        h.app.preview.running_stream_key = None;
        h.app.preview.running_motion = false;
        h.app.preview.running_tool = false;
        let d = h.app.dialog.as_mut().unwrap();
        let crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Drive { values, .. }) = &mut d.kind else { panic!("Drive Joints is open") };
        values[0] = "60 deg".into();
        h.frame();
        let same = h.call("control.joint_pose", json!({}));
        assert_eq!(same["ok"], true, "{same}");
        assert_eq!(same["result"]["busy"], true, "{same}");
        assert_eq!(same["result"]["revision"], first["result"]["revision"]);
        assert_eq!(same["result"]["pose"], first["result"]["pose"], "same-design updates retain the last completed pose");

        h.app.run("joint.limits", json!({"joint": arm, "min": 0, "max": 30})).unwrap();
        let committed = h.app.session.doc.clone();
        let history = (h.app.session.undo.len(), h.app.session.redo.len());
        let revision = h.app.session.design_revision();
        assert_ne!(revision, first["result"]["revision"].as_u64().unwrap());
        // Read after the UI updates: an earlier read would clear the mismatched old pose
        // before set_source could relabel it, masking the frame-order regression (#19603).
        h.frame();
        let changed = h.call("control.joint_pose", json!({}));
        assert_eq!(changed["ok"], true, "{changed}");
        assert_eq!(changed["result"]["document_id"], first["result"]["document_id"]);
        assert_eq!(changed["result"]["revision"], revision);
        assert_eq!(changed["result"]["busy"], true, "{changed}");
        assert!(changed["result"]["pose"].is_null(), "{changed}");
        assert_eq!(h.app.preview.generation, generation, "clearing is not a completed pose");
        assert!(Arc::ptr_eq(&h.app.session.doc, &committed));
        assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);

        // The obsolete receiver disconnects; the ordinary UI starts the new limits' worker.
        drop(held);
        h.frame();
        finish_preview(&mut h);
        let finished = h.call("control.joint_pose", json!({}));
        assert_eq!(finished["result"]["revision"], revision);
        assert_eq!(finished["result"]["busy"], false, "{finished}");
        assert!((angle(&finished, arm) - 30.0).abs() < 1e-6);
        assert!(finished["result"]["pose"]["generation"].as_u64().unwrap() > generation);
        assert!(Arc::ptr_eq(&h.app.session.doc, &committed));
        assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
    }

    fn pose() -> Built {
        Built {
            interaction: None,
            scene: GpuScene::default(),
            sketches: Vec::new(),
            replaced: vec!["Lid".into()],
            outlines: Vec::new(),
            error: None,
            refused: None,
            warning: None,
            sealed: Vec::new(),
            hole_past_body: None,
            boundary_sides: Vec::new(),
            bounds: Aabb3::EMPTY,
            applied: None,
            tapered: Vec::new(),
            grown: None,
            stopped: None,
            mirror_meets: None,
            points: Vec::new(),
            planes: Vec::new(),
            axes: Vec::new(),
            placed: None,
            flange_corners: Vec::new(),
            flange_faces: Vec::new(),
            plates: Vec::new(),
            members: Vec::new(),
            report: None,
            layer: None,
            joints: Vec::new(),
            plugin_view: None,
            align_motion: None,
            align_moves: Vec::new(),
            casts: None,
            centrelines: Vec::new(),
            loft_guides: Vec::new(),
            routes: None,
            evaluated: None,
            joint_plate_checks: None,
            joint_plate_groups: Vec::new(),
            joint_plate_tubes: Vec::new(),
        }
    }

    /// A result drawn as a layer of scenes `key`, handed over when `scenes`, moved `x` along X.
    fn layered(key: u64, scenes: bool, x: f64) -> Built {
        let mut motion = solidcraft_engine::doc::IDENTITY;
        motion[3][0] = x;
        Built { layer: Some(Layer { key, scenes: scenes.then(|| (GpuScene::default(), GpuScene::default())), motion }), ..pose() }
    }

    /// No layer is drawn and none waits for the renderer.
    fn no_layer(pv: &mut PreviewState) -> bool {
        pv.moving_layer().is_none() && pv.layer_shown().is_none() && pv.layer_slot.lock().unwrap().is_none()
    }

    /// A layer's scenes go to the renderer once: a change of its motion keeps both scene keys,
    /// so nothing is uploaded. The layer goes when its preview does (another preview, a failure,
    /// the dialog closed, the design gone), is not drawn while the preview is hidden for a pick,
    /// and a result that left its scenes out for scenes that are not shown draws nothing.
    #[test]
    fn a_layer_hands_its_scenes_over_once_and_goes_with_its_preview() {
        let mut pv = PreviewState::default();
        assert!(no_layer(&mut pv));
        pv.apply(1, Ok(layered(7, true, 10.0)));
        let first = pv.moving_layer().expect("drawn as a layer");
        let still = pv.key;
        assert_eq!(pv.layer_shown(), Some(7));
        assert!(pv.layer_slot.lock().unwrap().is_some(), "the moving scene waits for the renderer");
        assert_eq!(first.transform[3][0], 10.0);
        // A step of the drag: the motion alone.
        pv.apply(2, Ok(layered(7, false, 25.0)));
        let next = pv.moving_layer().expect("still a layer");
        assert_eq!((pv.key, next.key), (still, first.key), "a step uploads nothing");
        assert_eq!(next.transform[3][0], 25.0);
        // Hidden for a pick, as the preview's scene is.
        pv.rolled_back = true;
        assert!(pv.moving_layer().is_none());
        pv.rolled_back = false;
        // Other scenes (other bodies or colours): handed over under other keys.
        pv.apply(3, Ok(layered(8, true, 25.0)));
        let other = pv.moving_layer().expect("a layer of the new scenes");
        assert!(other.key != first.key && pv.key != still && pv.layer_shown() == Some(8));
        // Scenes left out that are not the ones shown: nothing to move, so nothing is drawn.
        let before = pv.key;
        pv.apply(4, Ok(layered(9, false, 1.0)));
        assert!(no_layer(&mut pv) && pv.key != before, "neither the layer nor the old still scene stays");
        // The layer goes with its preview.
        for end in 0..4 {
            pv.apply(5, Ok(layered(7, true, 3.0)));
            assert!(pv.moving_layer().is_some());
            match end {
                0 => pv.apply(6, Ok(pose())),
                1 => pv.apply(6, Err("the inputs make no feature".into())),
                2 => pv.clear(),
                _ => pv.reset(),
            }
            assert!(no_layer(&mut pv), "end {end}");
        }
    }

    /// A frame that draws no layer makes the renderer let the moving scene go. Left at that, the
    /// next frame would hand it the same key and no scene, and the moved bodies would stay undrawn
    /// (hidden in the model, as the preview stands in for them). So a layer whose scene the
    /// renderer took is forgotten when a frame does not draw it, whether the preview is hidden for
    /// a pick or a component's drag has the layer, and its preview is computed again: the scenes
    /// come under a new key. A scene the renderer never took just waits.
    #[test]
    fn a_layer_the_renderer_let_go_is_handed_over_again() {
        for hidden_for_pick in [true, false] {
            let mut pv = PreviewState::default();
            pv.apply(1, Ok(layered(7, true, 10.0)));
            let first = pv.moving_layer().expect("drawn as a layer");
            let not_drawn = |pv: &mut PreviewState| {
                if hidden_for_pick {
                    pv.rolled_back = true;
                    assert!(pv.moving_layer().is_none());
                    pv.rolled_back = false;
                } else {
                    pv.layer_not_drawn();
                }
            };
            // Not drawn before the renderer took the scene: nothing is lost, it waits.
            not_drawn(&mut pv);
            assert_eq!((pv.layer_shown(), pv.shown_key), (Some(7), Some(1)), "kept");
            assert_eq!(pv.moving_layer().expect("drawn again").key, first.key);
            // The renderer has it, and a frame draws without it: it lets the scene go.
            assert!(pv.renderer_takes_layer_for_tests());
            pv.apply(2, Ok(layered(7, false, 25.0)));
            assert_eq!(pv.moving_layer().expect("a step of the drag").key, first.key, "drawn at every frame, it is handed over once");
            not_drawn(&mut pv);
            assert_eq!((pv.layer_shown(), pv.shown_key), (None, None), "forgotten, and computed again");
            assert!(pv.moving_layer().is_none(), "not under the key whose scene is gone");
            // Computed again, the result brings its scenes (`layer_shown` says none are up).
            pv.apply(2, Ok(layered(7, true, 25.0)));
            let again = pv.moving_layer().expect("a layer again");
            assert!(again.key != first.key, "a new key, so the renderer takes the scene");
            assert_eq!(again.transform[3][0], 25.0);
            assert!(pv.renderer_takes_layer_for_tests(), "the scene is there to take");
        }
    }

    /// The renderer outlives a design: it keeps the moving scene of the key it last took until a
    /// frame draws without a layer. The first layer of the next design must not come under that
    /// key, or its scene would never be taken and the last design's bodies drawn in its place.
    #[test]
    fn a_reset_keeps_counting_the_layer_keys() {
        let mut pv = PreviewState::default();
        pv.apply(1, Ok(layered(7, true, 10.0)));
        let first = pv.moving_layer().expect("drawn as a layer").key;
        pv.reset();
        assert!(no_layer(&mut pv), "the layer goes with its design");
        pv.apply(1, Ok(layered(7, true, 10.0)));
        let next = pv.moving_layer().expect("the next design's layer").key;
        assert!(next != first, "the renderer would keep the scene of key {first:#x}");
        // And on through any number of designs.
        let mut seen = std::collections::HashSet::from([first, next]);
        for _ in 0..50 {
            pv.reset();
            pv.apply(1, Ok(layered(7, true, 10.0)));
            assert!(seen.insert(pv.moving_layer().expect("a layer").key));
        }
    }

    #[test]
    fn flange_corner_preview_metadata_is_current_only() {
        let sources = vec![[
            solidcraft_engine::doc::SheetEdgeName::parse("F7:top(F1:side:l1)|F7:bend.inner(F1:side:l1)").unwrap(),
            solidcraft_engine::doc::SheetEdgeName::parse("F7:top(F1:side:l2)|F7:bend.inner(F1:side:l2)").unwrap(),
        ]];
        let built = || Built { flange_corners: sources.clone(), ..pose() };
        let mut preview = PreviewState::default();
        preview.apply(1, Ok(built()));
        assert_eq!(preview.flange_corners, sources);
        let (pending, receiver) = std::sync::mpsc::channel();
        preview.running = Some((2, receiver));
        preview.poll(2, None);
        assert!(preview.flange_corners.is_empty(), "changed inputs must not offer old corners");
        assert!(preview.active, "the last good geometry can stay visible");
        preview.poll(1, None);
        assert!(preview.running.is_some(), "the stale worker is still allowed to finish");
        assert_ne!(preview.shown_key, Some(1), "returning to A must rebuild its discarded metadata");
        pending.send(WorkerResult::settled(Ok(built()))).unwrap();
        preview.poll(1, None);
        assert!(preview.running.is_none() && preview.flange_corners.is_empty());
        let (sender, receiver) = std::sync::mpsc::channel();
        preview.running = Some((1, receiver));
        sender.send(WorkerResult::settled(Ok(built()))).unwrap();
        preview.poll(1, None);
        assert_eq!(preview.flange_corners, sources, "the rebuilt A offers its metadata again");

        let (sender, receiver) = std::sync::mpsc::channel();
        preview.running = Some((1, receiver));
        sender.send(WorkerResult::settled(Ok(built()))).unwrap();
        preview.poll(2, None);
        assert!(preview.flange_corners.is_empty(), "an obsolete result must be discarded");
        assert_eq!(preview.shown_key, None);

        let (sender, receiver) = std::sync::mpsc::channel();
        preview.running = Some((2, receiver));
        sender.send(WorkerResult::settled(Ok(built()))).unwrap();
        preview.poll(2, None);
        assert_eq!(preview.flange_corners, sources, "the current successful result offers its corners");

        for (tool, stream) in [(true, None), (false, Some(42))] {
            let (sender, receiver) = std::sync::mpsc::channel();
            preview.running = Some((1, receiver));
            preview.running_tool = tool;
            preview.running_stream_key = stream;
            sender.send(WorkerResult::settled(Ok(built()))).unwrap();
            preview.poll(2, stream);
            assert!(preview.active, "successful intermediate geometry may still be shown");
            assert!(preview.flange_corners.is_empty(), "intermediate geometry cannot offer obsolete corners");
            assert_eq!(preview.shown_key, None, "returning to the intermediate key also needs a rebuild");
        }

        for failure in [Err("invalid expression".into()), Ok(Built { error: Some("invalid tool".into()), ..built() })] {
            preview.apply(2, Ok(built()));
            preview.apply(2, failure);
            assert!(preview.flange_corners.is_empty(), "a failed preview offers no corners");
        }
        preview.apply(2, Ok(built()));
        preview.clear();
        assert!(preview.flange_corners.is_empty(), "closing the preview clears its corners");
        preview.apply(2, Ok(built()));
        preview.reset();
        assert!(preview.flange_corners.is_empty(), "another design cannot inherit these corners");
    }

    /// The worker completes while the slider is still held or Play keeps advancing.
    /// Intermediate successful poses must reach the viewport, and the final value
    /// must still be computed rather than treating that intermediate pose as current.
    #[test]
    fn joint_motion_shows_completed_poses_while_inputs_keep_advancing() {
        let mut pv = PreviewState::default();
        for (running, wanted) in [(1, 2), (2, 3), (3, 4)] {
            let (tx, rx) = std::sync::mpsc::channel();
            pv.running = Some((running, rx));
            pv.running_stream_key = Some(42);
            pv.poll(wanted, Some(42));
            assert!(pv.running.is_some());
            tx.send(WorkerResult::settled(Ok(pose()))).unwrap();
            pv.poll(wanted, Some(42));
            assert!(pv.active, "motion should be visible before input stops");
            assert_eq!(pv.replaced, ["Lid"]);
            assert_eq!(pv.key, running, "every completed pose reaches the scene");
            assert_eq!(pv.shown_key, Some(running));
            assert_ne!(pv.shown_key, Some(wanted), "the latest pose still needs a job");
        }
        let (tx, rx) = std::sync::mpsc::channel();
        pv.running = Some((4, rx));
        pv.running_stream_key = Some(42);
        tx.send(WorkerResult::settled(Ok(pose()))).unwrap();
        pv.poll(4, Some(42));
        assert_eq!(pv.shown_key, Some(4), "release catches up to the exact final pose");
        assert!(pv.running.is_none());
    }

    /// A constraint's reply belongs to the inputs it was computed for: when they change (other picks
    /// in the Constrain dialog), it goes with the old error, and is kept while they stand.
    #[test]
    fn a_constraint_reply_goes_when_the_inputs_change() {
        let mut pv = PreviewState { shown_key: Some(1), placed: Some(serde_json::json!({"dof": []})), ..PreviewState::default() };
        pv.poll_at(1, None, 0.0);
        assert!(pv.placed.is_some(), "the same inputs keep their reply");
        pv.poll_at(2, None, 0.0);
        assert!(pv.placed.is_none(), "other inputs drop the old reply");
    }

    /// A pose for a value the slider has left gets 500 ms (#14264), and so does a loft for a
    /// connector or end arrow dragged on (#16528): before that it keeps running (and shows when
    /// done); past it, it is cancelled and the latest value may start.
    #[test]
    fn a_stale_joint_pose_is_cancelled_after_its_budget() {
        let start = |pv: &mut PreviewState| {
            let (tx, rx) = std::sync::mpsc::channel::<WorkerResult>();
            let progress = Arc::new(Progress::default());
            pv.running = Some((1, rx));
            pv.running_progress = Some(progress.clone());
            pv.running_stream_key = Some(42);
            pv.running_motion = true;
            pv.started = 1000.0;
            (tx, progress)
        };
        let mut pv = PreviewState::default();
        let (_tx, progress) = start(&mut pv);
        pv.poll_at(2, Some(42), 1000.0 + STALE_MOTION_MS - 1.0);
        assert!(pv.running.is_some(), "within the budget the pose keeps running");
        assert!(!progress.is_cancelled());
        pv.poll_at(2, Some(42), 1000.0 + STALE_MOTION_MS);
        assert!(pv.running.is_none(), "past the budget the latest value can start");
        assert!(progress.is_cancelled(), "the stale pose is asked to stop");
        assert_eq!(pv.detached.len(), 1);

        // The latest value itself is never cancelled, however long it takes.
        let mut pv = PreviewState::default();
        let (_tx, progress) = start(&mut pv);
        pv.poll_at(1, Some(42), 1000.0 + 10.0 * STALE_MOTION_MS);
        assert!(pv.running.is_some() && !progress.is_cancelled());

        // A loft for an end arrow dragged on: the same budget.
        let mut pv = PreviewState::default();
        let (_tx, progress) = start(&mut pv);
        (pv.running_motion, pv.running_loft) = (false, true);
        pv.poll_at(2, Some(42), 1000.0 + STALE_MOTION_MS - 1.0);
        assert!(pv.running.is_some() && !progress.is_cancelled(), "within the budget the loft keeps running");
        pv.poll_at(2, Some(42), 1000.0 + STALE_MOTION_MS);
        assert!(pv.running.is_none() && progress.is_cancelled(), "past it the loft is left behind");
        assert!(!pv.running_loft);
        // A loft that joins or cuts previews its tool, whose inputs do not stream: the same.
        let mut pv = PreviewState::default();
        let (_tx, progress) = start(&mut pv);
        (pv.running_motion, pv.running_loft, pv.running_stream_key, pv.running_tool) = (false, true, None, true);
        pv.poll_at(2, None, 1000.0 + STALE_MOTION_MS);
        assert!(pv.running.is_none() && progress.is_cancelled(), "a loft's tool is left behind too");

        // Other streamed previews (a fillet radius) keep waiting for their running job.
        let mut pv = PreviewState::default();
        let (_tx, progress) = start(&mut pv);
        pv.running_motion = false;
        pv.poll_at(2, Some(42), 1000.0 + 10.0 * STALE_MOTION_MS);
        assert!(pv.running.is_some() && !progress.is_cancelled());
    }

    /// A fillet radius typed on (T-4536): the job for the value left behind ("1" on the way to
    /// "10") is cancelled at once, so the latest value starts without waiting for it. While an
    /// arrow is dragged (a button held), the running job is waited for and shows when done.
    #[test]
    fn a_typed_over_radius_preview_is_cancelled_not_waited_for() {
        let start = |pv: &mut PreviewState| {
            let (tx, rx) = std::sync::mpsc::channel::<WorkerResult>();
            let progress = Arc::new(Progress::default());
            pv.running = Some((1, rx));
            pv.running_progress = Some(progress.clone());
            pv.running_stream_key = Some(42);
            pv.started = 1000.0;
            (tx, progress)
        };
        let mut pv = PreviewState { typing: true, ..PreviewState::default() };
        let (_tx, progress) = start(&mut pv);
        pv.poll_at(1, Some(42), 1000.0);
        assert!(pv.running.is_some() && !progress.is_cancelled(), "the current value keeps running");
        pv.poll_at(2, Some(42), 1000.0);
        assert!(pv.running.is_none(), "the value typed on starts at once");
        assert!(progress.is_cancelled(), "the value left behind is asked to stop");
        assert_eq!(pv.detached.len(), 1);

        // Dragged: the running value is waited for, and shows while the next computes.
        let mut pv = PreviewState { typing: false, ..PreviewState::default() };
        let (_tx, progress) = start(&mut pv);
        pv.poll_at(2, Some(42), 1000.0);
        assert!(pv.running.is_some() && !progress.is_cancelled());

        // Another setup (other edges) was already left behind at once, typed or not.
        let mut pv = PreviewState::default();
        let (_tx, progress) = start(&mut pv);
        pv.poll_at(2, Some(43), 1000.0);
        assert!(pv.running.is_none() && progress.is_cancelled());
    }

    /// A refusal cleared because the inputs moved on is not their answer when they come back
    /// (#28187): the preview computes them again, so a loft handle dropped back on a refused
    /// value is not taken as built, and the refusal shows again.
    #[test]
    fn a_return_to_refused_inputs_computes_them_again() {
        let mut pv = PreviewState::default();
        pv.poll_at(1, Some(42), 0.0);
        pv.apply(1, Err("refused".into()));
        assert_eq!(pv.answer(), Some(Err("refused")));
        pv.poll_at(2, Some(42), 0.0);
        pv.poll_at(1, Some(42), 0.0);
        assert_eq!(pv.answer(), None, "not built, and not refused until computed again");
        assert_ne!(pv.shown_key, Some(1), "the refused inputs are computed again");
    }

    /// A plugin preview for inputs since changed is cancelled at once (#22297): its result would
    /// only be dropped, and the plugin stops at its next host call. The current one keeps running.
    #[test]
    fn an_obsolete_plugin_preview_is_cancelled_not_waited_for() {
        let start = |pv: &mut PreviewState| {
            let (tx, rx) = std::sync::mpsc::channel::<WorkerResult>();
            let progress = Arc::new(Progress::default());
            pv.running = Some((1, rx));
            pv.running_progress = Some(progress.clone());
            pv.running_plugin = true;
            pv.started = 1000.0;
            (tx, progress)
        };
        let mut pv = PreviewState::default();
        let (_tx, progress) = start(&mut pv);
        pv.poll_at(1, None, 1000.0 + 60_000.0);
        assert!(pv.running.is_some() && !progress.is_cancelled(), "the current inputs' run is never cancelled");
        pv.poll_at(2, None, 1001.0);
        assert!(pv.running.is_none(), "the new inputs need not wait");
        assert!(progress.is_cancelled(), "the obsolete run is asked to stop");
        assert_eq!(pv.detached.len(), 1);
        assert!(!pv.running_plugin);
        // Any other preview that does not stream still waits for its running job.
        let mut pv = PreviewState::default();
        let (_tx, progress) = start(&mut pv);
        pv.running_plugin = false;
        pv.poll_at(2, None, 1001.0);
        assert!(pv.running.is_some() && !progress.is_cancelled());
    }

    /// A plugin preview starts once its inputs have stood for 300 ms (#22297); other inputs start
    /// the wait again.
    #[test]
    fn a_plugin_preview_waits_until_its_inputs_stand_still() {
        let mut pv = PreviewState::default();
        assert!(!pv.plugin_quiet(1, 0.0), "new inputs wait");
        assert!(!pv.plugin_quiet(1, PLUGIN_QUIET_MS - 1.0));
        assert!(pv.plugin_quiet(1, PLUGIN_QUIET_MS));
        assert!(!pv.plugin_quiet(2, PLUGIN_QUIET_MS + 10.0), "a change starts the wait again");
        assert!(!pv.plugin_quiet(2, 2.0 * PLUGIN_QUIET_MS));
        assert!(pv.plugin_quiet(2, 2.0 * PLUGIN_QUIET_MS + 10.0));
        pv.clear();
        assert!(!pv.plugin_quiet(2, 10_000.0), "a reopened dialog waits again");
    }

    /// #29568: an unretried fast-preview refusal holds off on showing a red error, waits until
    /// dragging stops and inputs stand still for [`CERTIFY_QUIET_MS`], cancels an in-flight
    /// certified retry at once when inputs change, and reports a certified refusal directly
    /// without looping.
    #[test]
    fn an_unretried_fast_refusal_waits_for_quiet_then_retries_certified() {
        // Fast pass returns an unretried refusal at t = 100 ms.
        let mut pv = PreviewState { typing: true, ..PreviewState::default() };
        let (tx, rx) = std::sync::mpsc::channel::<WorkerResult>();
        pv.running = Some((1, rx));
        pv.poll_at(1, Some(42), 100.0);
        tx.send(WorkerResult { job: Err("fast failed".into()), unretried: true, size_unsearched: false }).unwrap();
        pv.poll_at(1, Some(42), 150.0);
        assert_eq!(pv.certify_retry, Some(1), "unretried fast refusal schedules a certified retry");
        assert!(pv.error.is_none(), "no premature refusal shown before certified retry");
        assert_eq!(pv.shown_key, None);
        assert_eq!(pv.answer(), None);

        // Not ready before CERTIFY_QUIET_MS, and never ready while dragging (typing == false).
        assert!(!pv.certify_ready(1, 100.0 + CERTIFY_QUIET_MS - 1.0));
        pv.typing = false;
        assert!(!pv.certify_ready(1, 100.0 + 10.0 * CERTIFY_QUIET_MS));
        pv.typing = true;
        assert!(pv.certify_ready(1, 100.0 + CERTIFY_QUIET_MS));

        // Moving to new inputs drops the pending retry before it starts.
        pv.poll_at(2, Some(42), 100.0 + CERTIFY_QUIET_MS);
        assert_eq!(pv.certify_retry, None);

        // An in-flight certified retry is cancelled immediately on input change, even while dragging.
        let (_tx2, rx2) = std::sync::mpsc::channel::<WorkerResult>();
        let progress = Arc::new(Progress::default());
        pv.typing = false;
        pv.running = Some((2, rx2));
        pv.running_progress = Some(progress.clone());
        pv.running_certified = true;
        pv.poll_at(3, Some(42), 500.0);
        assert!(pv.running.is_none() && progress.is_cancelled() && !pv.running_certified);

        // A certified pass that still fails reports the refusal instead of retrying again.
        let (tx3, rx3) = std::sync::mpsc::channel::<WorkerResult>();
        pv.running = Some((3, rx3));
        pv.running_certified = true;
        tx3.send(WorkerResult { job: Err("certified failed".into()), unretried: true, size_unsearched: false }).unwrap();
        pv.poll_at(3, Some(42), 600.0);
        assert_eq!(pv.certify_retry, None);
        assert_eq!(pv.error.as_deref(), Some("certified failed"));
        assert_eq!(pv.shown_key, Some(3));

        // A settled fast refusal (unretried == false) shows immediately with no retry.
        let (tx4, rx4) = std::sync::mpsc::channel::<WorkerResult>();
        pv.running = Some((4, rx4));
        pv.running_certified = false;
        tx4.send(WorkerResult::settled(Err("radius too large".into()))).unwrap();
        pv.poll_at(4, Some(42), 700.0);
        assert_eq!(pv.certify_retry, None);
        assert_eq!(pv.error.as_deref(), Some("radius too large"));
    }

    /// #36093: a refusal that is final but for the size it can name shows at once, also while a drag
    /// holds the inputs; once they stand still, a second pass gives the same refusal with its size.
    #[test]
    fn a_refusal_without_its_size_shows_in_the_drag_and_gets_the_size_at_rest() {
        let sizeless = || WorkerResult { job: Err("too large".into()), unretried: false, size_unsearched: true };
        let sized = || WorkerResult::settled(Err("too large; it builds at 2.9 mm".into()));
        let mut pv = PreviewState { typing: false, ..PreviewState::default() };
        let (tx, rx) = std::sync::mpsc::channel::<WorkerResult>();
        pv.running = Some((1, rx));
        pv.poll_at(1, Some(42), 100.0);
        tx.send(sizeless()).unwrap();
        pv.poll_at(1, Some(42), 150.0);
        assert_eq!(pv.answer(), Some(Err("too large")), "shown in the drag");
        assert_eq!(pv.certify_retry, None);
        // Not while the button is down, nor before the inputs have stood still.
        assert!(!pv.size_search_ready(1, 100.0 + 10.0 * CERTIFY_QUIET_MS));
        pv.typing = true;
        assert!(!pv.size_search_ready(1, 100.0 + CERTIFY_QUIET_MS - 1.0));
        assert!(pv.size_search_ready(1, 100.0 + CERTIFY_QUIET_MS));
        // The second pass, as `update` starts it: the refusal stays up until the one with the size.
        pv.size_search = None;
        let (tx, rx) = std::sync::mpsc::channel::<WorkerResult>();
        (pv.running, pv.running_certified) = (Some((1, rx)), true);
        pv.poll_at(1, Some(42), 400.0);
        assert_eq!(pv.answer(), Some(Err("too large")));
        tx.send(sized()).unwrap();
        pv.poll_at(1, Some(42), 450.0);
        assert_eq!(pv.answer(), Some(Err("too large; it builds at 2.9 mm")));
        assert!(!pv.size_search_ready(1, 10_000.0), "searched once");
        // Other inputs drop a search not started yet.
        pv.size_search = Some(1);
        pv.poll_at(2, Some(42), 500.0);
        assert_eq!(pv.size_search, None);

        // The browser's preview runs in the frame that starts it: the same.
        let mut web = PreviewState { typing: true, ..PreviewState::default() };
        web.poll_at(1, Some(42), 0.0);
        finish_synchronous_preview(&mut web, 1, sizeless(), false);
        assert_eq!(web.answer(), Some(Err("too large")));
        assert!(!web.size_search_ready(1, CERTIFY_QUIET_MS - 1.0) && web.size_search_ready(1, CERTIFY_QUIET_MS));
        finish_synchronous_preview(&mut web, 1, sized(), true);
        assert_eq!(web.answer(), Some(Err("too large; it builds at 2.9 mm")));
        assert!(!web.size_search_ready(1, 10_000.0));
    }

    #[test]
    fn intermediate_motion_rejects_other_setups_and_obsolete_errors() {
        for (context, job) in [
            (None, Ok(pose())),
            (Some(43), Ok(pose())),
            (Some(42), Err("old invalid value".into())),
            (Some(42), Ok(Built { error: Some("old tool preview error".into()), ..pose() })),
        ] {
            let mut pv = PreviewState { running_stream_key: Some(42), ..PreviewState::default() };
            let (tx, rx) = std::sync::mpsc::channel();
            pv.running = Some((1, rx));
            tx.send(WorkerResult::settled(job)).unwrap();
            pv.poll(2, context);
            assert!(!pv.active);
            assert!(pv.error.is_none(), "obsolete errors must not block Apply");
            assert!(pv.running.is_none());
        }
    }

    #[test]
    fn motion_context_changes_only_when_the_joint_setup_changes() {
        let commands = |angle| {
            vec![
                ("joint.edit".into(), json!({"joint": 1, "flip": true})),
                ("joint.limits".into(), json!({"joint": 1, "min": "-135 deg", "max": "0 deg"})),
                ("joint.drive".into(), json!({"joint": 1, "values": [angle]})),
            ]
        };
        let key = motion_key(&commands("-30 deg"), 7, colors());
        assert!(key.is_some());
        assert_eq!(key, motion_key(&commands("-60 deg"), 7, colors()));
        assert_ne!(key, motion_key(&commands("-60 deg"), 8, colors()));
        let mut different = commands("-60 deg");
        different[2].1["joint"] = json!(2);
        assert_ne!(key, motion_key(&different, 7, colors()));
        different = commands("-60 deg");
        different[1].1["min"] = json!("-90 deg");
        assert_ne!(key, motion_key(&different, 7, colors()));
        different = commands("-60 deg");
        different[0].1["flip"] = json!(false);
        assert_ne!(key, motion_key(&different, 7, colors()));
        let mut other_colors = colors();
        other_colors.body = [9, 9, 9, 255];
        assert_ne!(key, motion_key(&commands("-60 deg"), 7, other_colors));
        assert!(motion_key(&[("solid.extrude".into(), json!({"distance": 10}))], 7, colors()).is_none());
        for command in ["joint.create", "joint.drive"] {
            assert_eq!(
                motion_key(&[(command.into(), json!({"joint": 1, "values": [0]}))], 7, colors()),
                motion_key(&[(command.into(), json!({"joint": 1, "values": [90]}))], 7, colors()),
            );
        }
        // A gear dialog playing its driving joint streams its poses too.
        let gear = |angle: &str| {
            vec![
                ("joint.gear".to_string(), json!({"a": 1, "b": 2, "ra": 10, "rb": 20})),
                ("joint.drive".to_string(), json!({"joint": 1, "values": [angle]})),
            ]
        };
        assert!(motion_key(&gear("0 deg"), 7, colors()).is_some());
        assert_eq!(motion_key(&gear("0 deg"), 7, colors()), motion_key(&gear("90 deg"), 7, colors()));
        // So does a cam dialog turning its cam.
        let cam = |angle: &str| {
            vec![
                ("joint.cam".to_string(), json!({"a": 1, "b": 2, "profile": {"sketch": 3}})),
                ("joint.drive".to_string(), json!({"joint": 1, "values": [angle]})),
            ]
        };
        assert!(motion_key(&cam("0 deg"), 7, colors()).is_some());
        assert_eq!(motion_key(&cam("0 deg"), 7, colors()), motion_key(&cam("90 deg"), 7, colors()));
    }

    #[test]
    fn edited_pattern_preview_includes_moved_instances_only() -> Result<(), Box<dyn std::error::Error>> {
        for (command, initial, edits) in [
            (
                "sketch.pattern.rectangular",
                json!({"entities":["seed"],"count":3,"spacing":10,"count2":2,"spacing2":15}),
                vec![(json!({"spacing":14}), 4), (json!({"spacing2":19}), 3)],
            ),
            (
                "sketch.pattern.circular",
                json!({"entities":["seed"],"center":"origin","count":5}),
                vec![(json!({"count":20}), 19), (json!({"count":2}), 1)],
            ),
        ] {
            let mut s = solidcraft_engine_app::session();
            s.execute("sketch.create", &json!({"plane":"XY"}))?;
            s.execute("sketch.circle.center", &json!({"center":[-50,0],"radius":2,"id":"seed"}))?;
            let pattern = s.execute(command, &initial)?;
            // An identical result must not draw the seed or any existing copies.
            let unchanged = compute(&s, &[(command.into(), json!({"pattern":pattern["pattern"]}))], colors())?;
            assert!(unchanged.sketches.is_empty());
            for (mut edit, expected) in edits {
                edit["pattern"] = pattern["pattern"].clone();
                let built = compute(&s, &[(command.into(), edit)], colors())?;
                assert_eq!(built.sketches.len(), 1, "{command}");
                for preview in &built.sketches {
                    assert_eq!(preview.curves.len(), expected, "{command}");
                    assert_eq!(preview.points.len(), expected, "{command}");
                    assert!(preview.curves.iter().all(|i| preview.sketch.sketch.curves.get(*i).is_some_and(|c| c.id != "seed")));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn sketch_preview_includes_changed_curve_shapes() -> Result<(), Box<dyn std::error::Error>> {
        let mut s = solidcraft_engine_app::session();
        s.execute("sketch.create", &json!({"plane":"XY"}))?;
        s.execute("sketch.circle.center", &json!({"center":[0,0],"radius":2,"id":"circle"}))?;
        s.execute("sketch.line", &json!({"points":[[10,0],[20,0]],"ids":["line"]}))?;
        let before = s.model.state();
        let mut after = before.as_ref().clone();
        for sketch in &mut after.sketches {
            let sketch = &mut std::sync::Arc::make_mut(sketch).sketch;
            for curve in &mut sketch.curves {
                match &mut curve.kind {
                    solidcraft_engine::sketch::CurveKind::Circle { r, .. } => *r = 3.0,
                    solidcraft_engine::sketch::CurveKind::Line { a, b } => std::mem::swap(a, b),
                    _ => {}
                }
            }
        }
        let built = build(&before, &after, colors());
        assert_eq!(built.sketches.len(), 1);
        for preview in &built.sketches {
            assert_eq!(preview.curves, vec![0, 1]);
            assert!(preview.points.is_empty());
        }
        Ok(())
    }

    /// Combine previews its result (cut, join or intersect between existing bodies) without an
    /// error, so its dialog's OK is enabled. Before, the preview also tried the command as a new
    /// body, which a combine has no form of, and always reported "operation must be join, cut or
    /// intersect".
    #[test]
    fn combine_previews_its_result_without_an_error() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20, "body_name": "Cube"})).unwrap();
        s.execute("solid.cylinder", &json!({"base": [10, 10, -5], "diameter": 6, "height": 30, "body_name": "Pin"})).unwrap();
        for op in ["cut", "join", "intersect"] {
            let cmd = ("solid.combine".to_string(), json!({"target": "Cube", "tools": ["Pin"], "operation": op, "keep_tools": false}));
            let built = compute(&s, &[cmd], colors()).unwrap_or_else(|e| panic!("{op}: {e}"));
            assert!(built.error.is_none(), "{op}: {:?}", built.error);
        }
    }

    /// #7520: a Hole's preview leaves a hidden body out, drawn nor drilled, as OK does; before,
    /// it replaced the hidden body with a drilled one while the dialog was open.
    #[test]
    fn a_hole_preview_leaves_hidden_bodies_out() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 40, "width": 40, "height": 5, "body_name": "Plate"})).unwrap();
        s.execute("solid.box", &json!({"corner": [0, 0, 5], "length": 40, "width": 40, "height": 20, "operation": "new", "body_name": "Block"}))
            .unwrap();
        s.execute("browser.visibility", &json!({"items": ["Block"], "visible": false})).unwrap();
        let cmd = ("solid.hole".to_string(), json!({"position": [20, 20, 0], "diameter": 5, "depth": 10}));
        let built = compute(&s, &[cmd], colors()).unwrap();
        assert!(built.error.is_none(), "{:?}", built.error);
        assert_eq!(built.replaced, vec!["Plate".to_string()]);
    }

    /// A combine's result is drawn selected (its target stays picked until OK), never tinted,
    /// nothing drawn through the bodies, and only what it takes away ghosted: nothing for a join
    /// (before, the joined tools were ghosted red over the faces they became and showed through
    /// in slivers), the tool whole in red for a cut, also a kept one, and the tools' dropped
    /// material yellow for an intersect. A piece a cut splits off the target is selected too,
    /// not drawn as a new body.
    #[test]
    fn combine_fills_only_what_it_takes_away() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20, "center": [10, 10, 10], "body_name": "Cube"})).unwrap();
        s.execute("solid.cylinder", &json!({"base": [10, 10, -5], "diameter": 6, "height": 30, "body_name": "Pin"})).unwrap();
        s.execute("solid.box", &json!({"length": 40, "width": 40, "height": 4, "center": [10, 10, 10], "body_name": "Slab"})).unwrap();
        let c = colors();
        let combine = |op: &str, tool: &str, keep: bool| {
            let cmd = ("solid.combine".to_string(), json!({"target": "Cube", "tools": [tool], "operation": op, "keep_tools": keep}));
            compute(&s, &[cmd], c).unwrap_or_else(|e| panic!("{op}: {e}"))
        };
        let preview = |op: &str| combine(op, "Pin", false);
        // Graphics' Show removed material in red, off, leaves a combine's ghosts alone.
        for op in ["cut", "intersect"] {
            let cmd = ("solid.combine".to_string(), json!({"target": "Cube", "tools": ["Pin"], "operation": op}));
            let b = compute(&s, &[cmd], Colors { cut_tint: false, ..c }).unwrap_or_else(|e| panic!("{op}: {e}"));
            assert!(!b.scene.ghost.is_empty(), "{op}: shown with the preference off");
        }
        let heights = |bytes: &[u8]| -> Vec<f32> {
            bytes.chunks(crate::gpu::TRI_SIZE).filter_map(|v| v.get(8..12).and_then(|b| b.try_into().ok()).map(f32::from_le_bytes)).collect()
        };
        for op in ["join", "cut", "intersect"] {
            let b = preview(op);
            assert_eq!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, c.added), 0, "{op}: no tint");
            assert!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, c.selected) > 0, "{op}: the result is drawn selected");
            assert_eq!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, c.body), 0, "{op}: not as an unpicked body");
        }
        let join = preview("join");
        assert!(join.scene.ghost.is_empty() && join.scene.xray.is_empty(), "a join takes nothing away");
        let cut = preview("cut");
        assert!(count(&cut.scene, &cut.scene.ghost, crate::gpu::TRI_SIZE, c.removed) > 0, "the tool, red");
        assert!(cut.scene.xray.is_empty(), "nothing drawn through the bodies");
        assert_eq!(count(&cut.scene, &cut.scene.ghost, crate::gpu::TRI_SIZE, c.lost), 0);
        let z = heights(&cut.scene.ghost);
        assert!(z.iter().any(|z| *z < -1.0) && z.iter().any(|z| *z > 21.0), "the whole pin, out of the cube too");
        let kept = combine("cut", "Pin", true);
        assert!(count(&kept.scene, &kept.scene.ghost, crate::gpu::TRI_SIZE, c.removed) > 0, "a kept tool is shown red as well");
        assert!(kept.replaced.contains(&"Pin".to_string()), "the preview stands in for the kept tool");
        // Hovered, a cut's target outlines what is left of it and a ghosted tool itself; a join's
        // target and tool are outlined apart, each by its own shape, not the joined body.
        let names = |b: &Built| b.outlines.iter().map(|(n, _)| n.clone()).collect::<Vec<String>>();
        assert_eq!(names(&kept), ["Cube", "Pin"]);
        assert_eq!(names(&cut), ["Cube", "Pin"]);
        assert_eq!(names(&join), ["Cube", "Pin"]);
        let own = |name: &str| s.model.state().body(name).map(|b| b.mesh().bounds());
        for (name, m) in &join.outlines {
            assert_eq!(Some(m.bounds()), own(name), "{name}: its own shape");
        }
        assert!(!Arc::ptr_eq(&cut.outlines[1].1, &cut.outlines[0].1), "a cut's tool outlines itself");
        let slab = ("solid.combine".to_string(), json!({"target": "Cube", "tools": ["Slab"], "operation": "cut"}));
        let pieces = s.preview(&[slab]).unwrap().after.bodies.iter().filter(|b| b.name.starts_with("Cube")).count();
        assert_eq!(pieces, 2, "the slab cuts the cube in two");
        let split = combine("cut", "Slab", false);
        assert_eq!(count(&split.scene, &split.scene.tris, crate::gpu::TRI_SIZE, c.new_body), 0, "the piece split off is no new body");
        assert!(count(&split.scene, &split.scene.tris, crate::gpu::TRI_SIZE, c.selected) > 0);
        let intersect = preview("intersect");
        assert!(count(&intersect.scene, &intersect.scene.ghost, crate::gpu::TRI_SIZE, c.lost) > 0, "the pin's dropped material");
        assert_eq!(count(&intersect.scene, &intersect.scene.ghost, crate::gpu::TRI_SIZE, c.removed), 0);
        assert_eq!(count(&intersect.scene, &intersect.scene.xray, crate::gpu::TRI_SIZE, c.removed), 0, "what remains is shown as it is");
        // Each ghosted tool has its outline in its own colour, in the lines the renderer draws for
        // a preview (it draws no on-top ones); a join's has none.
        let outline = |colour: [u8; 4]| [colour[0], colour[1], colour[2], 255];
        let lines = |b: &Built, colour: [u8; 4]| count(&b.scene, &b.scene.lines, crate::gpu::LINE_SIZE, outline(colour));
        assert!(lines(&cut, c.removed) > 0, "the red tool's outline");
        assert!(lines(&kept, c.removed) > 0, "a kept tool's outline");
        assert!(lines(&intersect, c.lost) > 0, "the yellow tool's outline");
        assert_eq!(lines(&join, c.removed) + lines(&join, c.lost), 0);
        assert!(cut.scene.overlay.is_empty() && intersect.scene.overlay.is_empty(), "nothing the renderer leaves out");
    }

    /// Convert to Sheet Metal with Keep Original Body draws the kept body as a see-through ghost
    /// in the body colour, standing in for it, so the sheet made inside it shows; before, the
    /// body was drawn as itself and hid the preview. Without the option the sheet replaces the
    /// body, and nothing is ghosted in the body colour. Edit Feature's redefinition does the same.
    #[test]
    fn a_kept_conversion_body_is_ghosted_so_its_sheet_shows() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 30, "body_name": "Block"})).unwrap();
        let c = colors();
        let ghost = [c.body[0], c.body[1], c.body[2], c.removed[3]];
        let params = |keep: bool| {
            let mut p = json!({"body": "Block", "skip": [[50, 30, 30]], "bends": [[50, 0, 0], [100, 30, 0], [50, 60, 0], [0, 30, 0]]});
            if keep {
                p["keep_body"] = json!(true);
            }
            p
        };
        let preview = |s: &Session, cmd: (String, Value)| compute(s, &[cmd], c).unwrap_or_else(|e| panic!("{e}"));
        let kept = preview(&s, ("sheet.convert".to_string(), params(true)));
        assert!(kept.error.is_none(), "{:?}", kept.error);
        assert!(count(&kept.scene, &kept.scene.ghost, crate::gpu::TRI_SIZE, ghost) > 0, "the kept body, see-through");
        assert!(count(&kept.scene, &kept.scene.tris, crate::gpu::TRI_SIZE, c.new_body) > 0, "the sheet, a new body");
        assert!(kept.replaced.contains(&"Block".to_string()), "the ghost stands in for the kept body");
        assert!(kept.outlines.iter().any(|(n, _)| n == "Block"), "hovered, the ghost outlines itself");
        assert!(count(&kept.scene, &kept.scene.lines, crate::gpu::LINE_SIZE, c.edge) > 0, "with its edges");
        let replaced = preview(&s, ("sheet.convert".to_string(), params(false)));
        assert_eq!(count(&replaced.scene, &replaced.scene.ghost, crate::gpu::TRI_SIZE, ghost), 0, "nothing kept, nothing ghosted as kept");
        let made = s.execute("sheet.convert", &params(true)).unwrap();
        let redefine = json!({"feature": made["feature"], "command": "sheet.convert", "params": params(true)});
        let edit = preview(&s, ("timeline.redefine".to_string(), redefine));
        assert!(edit.error.is_none(), "{:?}", edit.error);
        assert!(count(&edit.scene, &edit.scene.ghost, crate::gpu::TRI_SIZE, ghost) > 0, "Edit Feature ghosts the kept body too");
    }

    /// A plate in its own component, stood up by its placement (an imported part set upright)
    /// and edited with that component active: the extrusion's tool is drawn where the plate is
    /// shown, on its top face, not at right angles to it in the component's own frame.
    #[test]
    fn a_tool_on_a_turned_component_previews_where_it_is_shown() {
        let mut s = solidcraft_engine_app::session();
        let made = s.execute("component.create", &json!({"name": "Plate", "grounded": false})).unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 8, "height": 30, "corner": [0, 0, -30], "body_name": "Plate"})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence": made["occurrence"], "axis": [1, 0, 0], "angle": "90 deg"})).unwrap();
        s.execute("component.activate", &json!({"component": made["component"], "occurrence": made["occurrence"], "path": [made["occurrence"]]}))
            .unwrap();
        // Shown lying flat: 20 × 30, 8 high. Its top face pulled up 10.
        let cmd = ("solid.extrude".to_string(), json!({"face": [10, 15, 8], "face_body": "Plate", "distance": "10 mm", "operation": "join"}));
        let b = compute_tool(&s, &[cmd], colors()).unwrap().bounds;
        assert!((b.max.z - 18.0).abs() < 1e-6 && (b.max.y - 30.0).abs() < 1e-6, "on top, not at right angles: {b:?}");
    }

    /// The colour a preview draws the faces a feature cuts in: the cut colour, opaque.
    fn cut_face(c: Colors) -> [u8; 4] {
        [c.removed[0], c.removed[1], c.removed[2], 255]
    }

    fn count(scene: &GpuScene, bytes: &[u8], stride: usize, col: [u8; 4]) -> usize {
        bytes
            .chunks(stride)
            .filter(|v| {
                let Some(i) = v.get(24..28).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes) else { return false };
                scene.palette.get(crate::gpu::PaletteIndex(i)) == Some(col)
            })
            .count()
    }

    /// Separate copies stay green and see-through, including Join across a gap. The contact
    /// check depends on the bodies and plane alone.
    #[test]
    fn a_mirror_previews_its_copy_as_a_ghost_and_says_whether_it_meets() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
        let c = colors();
        let mirror = |x: f64, combine: bool| {
            ("solid.mirror".to_string(), json!({"bodies": ["Block"], "plane": {"origin": [x, 0, 0], "normal": [1, 0, 0]}, "combine": combine}))
        };
        for combine in [false, true] {
            let b = compute(&s, &[mirror(30.0, combine)], c).unwrap();
            assert!(count(&b.scene, &b.scene.ghost, crate::gpu::TRI_SIZE, c.mirrored) > 0, "join {combine}: the copy, green and see-through");
            // Its outline in the lines the renderer draws for a preview (it draws no on-top ones).
            let outline = [c.mirrored[0], c.mirrored[1], c.mirrored[2], 255];
            assert!(count(&b.scene, &b.scene.lines, crate::gpu::LINE_SIZE, outline) > 0, "join {combine}: the copy's outline");
            assert!(b.scene.overlay.is_empty(), "join {combine}: nothing the renderer leaves out");
            assert_eq!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, c.new_body), 0, "join {combine}: no solid new body");
            assert!(b.replaced.is_empty(), "join {combine}: the body is left as it is");
            assert_eq!(b.mirror_meets.map(|(_, meets)| meets), Some(false), "join {combine}: apart");
        }
        let on_face = compute(&s, &[mirror(10.0, false)], c).unwrap();
        assert_eq!(on_face.mirror_meets.map(|(_, meets)| meets), Some(true), "mirrored about its own face");
        let touching = compute(&s, &[mirror(10.0, true)], c).unwrap();
        assert!(touching.replaced.is_empty());
        assert!(count(&touching.scene, &touching.scene.ghost, crate::gpu::TRI_SIZE, c.mirrored) > 0);
        let through = compute(&s, &[mirror(7.0, false)], c).unwrap();
        assert_eq!(through.mirror_meets.map(|(_, meets)| meets), Some(true), "mirrored through itself");
        assert_eq!(mirror_key(&mirror(30.0, false).1), mirror_key(&mirror(30.0, true).1), "the operation is not a pick");
        assert_ne!(mirror_key(&mirror(30.0, false).1), mirror_key(&mirror(10.0, false).1));
    }

    /// A through hole on one side of a full plate is filled by the opposite half on Join.
    /// The preview must replace the plate, leaving the live model and its hole untouched.
    #[test]
    fn mirror_join_previews_the_union_instead_of_a_reflected_hole() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length":40,"width":20,"height":5,"corner":[-20,0,0],"body_name":"Plate"})).unwrap();
        s.execute("solid.hole", &json!({"position":[-12,10,5],"diameter":4})).unwrap();
        let c = colors();
        let mut cmds = [("solid.mirror".to_string(), json!({"bodies":["Plate"],"plane":"YZ","combine":true}))];
        let b = compute(&s, &cmds, c).unwrap();
        assert_eq!(b.mirror_meets, Some((mirror_key(&cmds[0].1), true)));
        assert_eq!(b.replaced, ["Plate"]);
        assert_eq!(count(&b.scene, &b.scene.ghost, crate::gpu::TRI_SIZE, c.mirrored), 0);
        let evaluation = b.evaluated.unwrap();
        assert_eq!(evaluation.cmds, cmds);
        let point = Vec3::new(-12.0, 10.0, 2.5);
        let at_hole = |st: &ModelState| st.body("Plate").unwrap().body.classify_point(point).unwrap();
        assert_eq!(at_hole(&s.model.state()), solidcraft_engine::kernel::PointClass::Outside);

        cmds[0].1["combine"] = json!(false);
        let separate = compute(&s, &cmds, c).unwrap();
        assert!(separate.replaced.is_empty());
        assert!(count(&separate.scene, &separate.scene.ghost, crate::gpu::TRI_SIZE, c.mirrored) > 0);

        s.prime(&evaluation.model);
        for (command, params) in evaluation.cmds {
            s.execute(&command, &params).unwrap();
        }
        assert_eq!(at_hole(&s.model.state()), solidcraft_engine::kernel::PointClass::Inside);
    }

    /// The Mirror dialog sets its operation from where the copy lands: Join when it touches or
    /// overlaps its body, New Body when it is apart. Once for each pick of bodies and plane, so
    /// an operation picked by hand stays until the picks change.
    #[test]
    fn the_mirror_dialog_joins_a_copy_that_meets_its_body() {
        use crate::scenario::Harness;
        use solidcraft_engine::Sel;
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
        h.app.run("construct.plane.offset", json!({"base": "YZ", "offset": 30, "name": "Far"})).unwrap();
        h.app.run("construct.plane.offset", json!({"base": "YZ", "offset": 10, "name": "Face"})).unwrap();
        h.app.start("solid.mirror");
        let pick = |h: &mut Harness, plane: &str| {
            let d = h.app.dialog.as_mut().unwrap();
            d.inputs[0].items = vec![Sel::Body { name: "Block".into() }];
            d.inputs[1].items = vec![Sel::Plane { name: plane.into(), feature: None }];
        };
        // The operation once the preview of the current picks is in and has set it.
        let operation = |h: &mut Harness| {
            let began = std::time::Instant::now();
            loop {
                h.frame();
                let decided = h.app.preview.mirror_meets.is_some_and(|(key, _)| h.app.preview.mirror_decided == Some(key));
                if !h.app.preview.busy && decided {
                    break;
                }
                assert!(began.elapsed() < std::time::Duration::from_secs(60), "the preview did not finish");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            h.frames(2);
            h.app.dialog.as_ref().and_then(|d| d.extra.get("combine")).and_then(Value::as_bool)
        };
        pick(&mut h, "Face");
        assert_eq!(operation(&mut h), Some(true), "about its own face: Join");
        h.app.dialog.as_mut().unwrap().extra.insert("combine".into(), json!(false));
        assert_eq!(operation(&mut h), Some(false), "New Body picked by hand stays");
        pick(&mut h, "Far");
        assert_eq!(operation(&mut h), Some(false), "apart: New Body");
        pick(&mut h, "Face");
        assert_eq!(operation(&mut h), Some(true), "about its face again: Join");

        // #34433: the check shown for the earlier picks (about its face: Join) stays until the
        // preview of new picks comes in. New Body picked by hand for the new plane in between is
        // not replaced by it, nor by the current check once it is in.
        pick(&mut h, "Far");
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("combine".into(), json!(false));
        let d = h.app.dialog.take().unwrap();
        mirror_operation_picked(&mut h.app, &d);
        h.app.dialog = Some(d);
        assert_eq!(h.app.preview.mirror_meets.map(|(_, meets)| meets), Some(true), "the check shown is still the face's");
        h.frame();
        let combine = |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.extra.get("combine")).and_then(Value::as_bool);
        assert_eq!(combine(&h), Some(false), "a check for the earlier plane does not replace New Body picked by hand");
        let current = |h: &Harness| h.app.dialog.as_ref().and_then(|d| dialog_mirror(&h.app, d)).map(|p| mirror_key(&p));
        let began = std::time::Instant::now();
        while h.app.preview.busy || h.app.preview.mirror_meets.map(|(key, _)| key) != current(&h) {
            assert!(began.elapsed() < std::time::Duration::from_secs(60), "the preview did not finish");
            h.frame();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frames(2);
        assert_eq!(combine(&h), Some(false), "the current check keeps the hand pick");
        // Back to the face with nothing picked by hand: the check for the plane before (apart)
        // does not set the row, the current one (touching) does.
        pick(&mut h, "Face");
        h.frame();
        assert_eq!(combine(&h), Some(false), "nothing set yet from the far plane's check");
        assert_eq!(operation(&mut h), Some(true), "the current check sets Join");
    }

    /// #17377: OK on a Mirror before its preview has set the operation sets it on the spot, so a
    /// quick OK makes the same Mirror a slow one does. An operation picked by hand before the
    /// preview came in stays, at OK and when the preview's own choice arrives later.
    #[test]
    fn a_mirror_ok_before_its_preview_sets_the_operation_the_preview_would() {
        use crate::scenario::Harness;
        use solidcraft_engine::Sel;
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
        h.app.run("construct.plane.offset", json!({"base": "YZ", "offset": 30, "name": "Far"})).unwrap();
        h.app.run("construct.plane.offset", json!({"base": "YZ", "offset": 10, "name": "Face"})).unwrap();
        h.app.start("solid.mirror");
        let combine = |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.extra.get("combine")).and_then(Value::as_bool);
        // Picks made and OK pressed with no frame in between: the preview has set nothing. Whether
        // OK changed what the row showed (#34433: then it shows it before applying).
        let ok_now = |h: &mut Harness, plane: &str| {
            let mut d = h.app.dialog.take().unwrap();
            d.inputs[0].items = vec![Sel::Body { name: "Block".into() }];
            d.inputs[1].items = vec![Sel::Plane { name: plane.into(), feature: None }];
            let changed = decide_mirror_operation(&mut h.app, &mut d);
            h.app.dialog = Some(d);
            changed
        };
        assert!(ok_now(&mut h, "Face"), "the row showed New Body");
        assert_eq!(combine(&h), Some(true), "about its own face: Join, as the preview sets it");
        assert!(ok_now(&mut h, "Far"), "the row showed Join");
        assert_eq!(combine(&h), Some(false), "apart: New Body");
        assert!(!ok_now(&mut h, "Far"), "set already: OK applies what the row shows");
        // About the face again, New Body picked by hand before any preview: OK keeps it.
        let mut d = h.app.dialog.take().unwrap();
        d.inputs[1].items = vec![Sel::Plane { name: "Face".into(), feature: None }];
        d.extra.insert("combine".into(), json!(false));
        mirror_operation_picked(&mut h.app, &d);
        assert!(!decide_mirror_operation(&mut h.app, &mut d), "picked by hand: nothing to show first");
        h.app.dialog = Some(d);
        assert_eq!(combine(&h), Some(false), "picked by hand: OK keeps New Body");
        // The preview comes in afterwards and says the copy meets the block: the pick still stays.
        let began = std::time::Instant::now();
        while h.app.preview.busy || h.app.preview.mirror_meets.is_none() {
            assert!(began.elapsed() < std::time::Duration::from_secs(60), "the preview did not finish");
            h.frame();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frames(2);
        assert_eq!(h.app.preview.mirror_meets.map(|(_, meets)| meets), Some(true));
        assert_eq!(combine(&h), Some(false), "picked by hand: the preview's choice does not replace it");
    }

    /// #34433: a Mirror of a box about its own side face, the Operation row showing New Body (not
    /// clicked), applied a Join the row never showed. What OK applies is now always what the row
    /// shows:
    /// - OK before the preview came in sets the row to Join (the copy touches the box) and keeps
    ///   the window open with a note saying why, applying nothing; the next OK applies that Join.
    /// - Once the preview is in, the row shows the operation the preview set, also in a design
    ///   with a component placed away from its frame (whose preview never set it), and OK applies
    ///   that one.
    /// - New Body picked by hand is applied at the first OK.
    #[test]
    fn a_mirror_ok_applies_the_operation_its_row_shows() {
        use crate::scenario::Harness;
        use solidcraft_engine::Sel;
        use solidcraft_engine::doc::FeatureKind;
        // A 10 mm box picked as the body and its own face at x = 10 (+ 50 when placed) as the plane.
        let open = |placed: bool| {
            let mut h = Harness::new();
            let occurrence = placed.then(|| {
                let created = h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
                created["occurrence"].as_u64().unwrap()
            });
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
            let x = if let Some(occurrence) = occurrence {
                h.app.run("component.activate", json!({"component": 0})).unwrap();
                h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [50, 0, 0]})).unwrap();
                60.0
            } else {
                10.0
            };
            let face = crate::dialogs::face_sel(&h.app.session, Vec3::new(x, 5.0, 5.0)).unwrap();
            let Sel::Face { body, .. } = &face else { panic!("the box's side face: {face:?}") };
            let body = body.clone();
            h.app.start("solid.mirror");
            let mut d = h.app.dialog.take().unwrap();
            d.inputs[0].items = vec![Sel::Body { name: body }];
            d.inputs[1].items = vec![face];
            h.app.dialog = Some(d);
            h
        };
        let combine = |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.extra.get("combine")).and_then(Value::as_bool);
        let bodies = |h: &Harness| h.app.session.model.state().bodies.len();
        let ok = |h: &mut Harness| {
            if let Some(d) = h.app.dialog.as_mut() {
                d.confirm = true;
            }
        };
        let closed = |h: &mut Harness| {
            let began = std::time::Instant::now();
            while h.app.dialog.is_some() {
                assert!(began.elapsed() < std::time::Duration::from_secs(60), "OK did not apply");
                h.frame();
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            h.settle();
        };
        let last_mirror = |h: &Harness| match h.app.session.doc.features.last().map(|f| &f.kind) {
            Some(FeatureKind::Mirror { combine, .. }) => Some(*combine),
            _ => None,
        };

        // The picks and OK in one frame, the row showing New Body: the preview has said nothing.
        let mut h = open(false);
        let features = h.app.session.doc.features.len();
        assert!(!combine(&h).unwrap_or(false), "the row shows New Body");
        ok(&mut h);
        h.frame();
        assert!(h.app.dialog.is_some(), "OK keeps the window open: it shows the Join before applying it");
        assert_eq!(combine(&h), Some(true), "the row now shows Join");
        let note = h.app.dialog.as_ref().and_then(|d| mirror_ok_note(&h.app, d));
        assert_eq!(note, Some(tr!("ui.mirror_ok_joins")), "the window says why");
        assert_eq!(h.app.session.doc.features.len(), features, "nothing was applied");
        assert_eq!(bodies(&h), 1);
        // The second OK applies what the row shows: one body, the copy joined to it.
        h.frames(2);
        ok(&mut h);
        closed(&mut h);
        assert_eq!(last_mirror(&h), Some(true), "a joined Mirror");
        assert_eq!(bodies(&h), 1, "the box and its copy, one body");

        // The preview in first, then OK with no click: OK applies what the row shows, at once.
        for placed in [false, true] {
            let mut h = open(placed);
            h.frames_after_preview(6);
            assert!(!h.app.preview.busy, "placed {placed}: the preview is in");
            assert_eq!(h.app.preview.mirror_meets.map(|(_, meets)| meets), Some(true), "placed {placed}: the copy touches the box");
            let shown = combine(&h).unwrap_or(false);
            assert!(shown, "placed {placed}: the preview set the row to Join");
            ok(&mut h);
            closed(&mut h);
            assert_eq!(last_mirror(&h), Some(shown), "placed {placed}: OK applied the operation the row showed");
        }

        // New Body picked by hand before any preview: the first OK applies it.
        let mut h = open(false);
        let mut d = h.app.dialog.take().unwrap();
        d.extra.insert("combine".into(), json!(false));
        mirror_operation_picked(&mut h.app, &d);
        h.app.dialog = Some(d);
        ok(&mut h);
        closed(&mut h);
        assert_eq!(last_mirror(&h), Some(false), "a New Body Mirror");
        assert_eq!(bodies(&h), 2, "the box and its copy, apart");
    }

    /// #34433: the note OK leaves under the Mirror's Operation row is read whole in the smallest
    /// window the app allows (960 × 600) and in a smaller one, with floating and with compact
    /// panels. There the form is taller than the room the card has, so it scrolls, and the note
    /// came in at the bottom of the view, its last line under the fade that says more rows follow
    /// (or under the footer's OK and Cancel in a smaller window). It now scrolls into view, clear of
    /// the fade, as it appears, as a refusal does (#8454).
    #[test]
    fn a_mirror_ok_note_is_in_view_in_the_smallest_window() {
        use crate::scenario::{Harness, count_of, rect_of};
        use solidcraft_engine::Sel;
        let mut scrolled = 0;
        for layout in ["floating", "compact"] {
            for (width, height) in [(960.0_f32, 600.0_f32), (800.0, 520.0)] {
                let case = format!("{layout} {width}x{height}");
                let mut h = Harness::new();
                h.call("ui.set", json!({"layout": layout}));
                h.call("ui.resize", json!({"width": width, "height": height}));
                h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
                let face = crate::dialogs::face_sel(&h.app.session, Vec3::new(10.0, 5.0, 5.0)).unwrap();
                let Sel::Face { body, .. } = &face else { panic!("{case}: the box's side face: {face:?}") };
                let body = body.clone();
                h.app.start("solid.mirror");
                h.frames(2);
                // The box and its own face picked and OK pressed before the preview came in: OK
                // sets the row to Join and keeps the window open with the note.
                let mut d = h.app.dialog.take().unwrap();
                d.inputs[0].items = vec![Sel::Body { name: body }];
                d.inputs[1].items = vec![face];
                d.confirm = true;
                h.app.dialog = Some(d);
                h.frame();
                // The form's scroll runs over a few frames.
                h.frames(30);
                let note = h.app.dialog.as_ref().and_then(|d| mirror_ok_note(&h.app, d));
                assert_eq!(note, Some(tr!("ui.mirror_ok_joins")), "{case}: the window stays open and says why");
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
                let card = h.app.viewport.dialog_rect.unwrap_or_else(|| panic!("{case}: the dialog is drawn"));
                assert!(screen.expand(1.0).contains_rect(card), "{case}: the card {card:?} is in the window");
                let view = rect_of("dialog:body:viewport").unwrap_or_else(|| panic!("{case}: the form's viewport"));
                let shown = rect_of("dialog:mirror_operation_set").unwrap_or_else(|| panic!("{case}: the note is drawn"));
                assert!(view.expand(0.5).contains_rect(shown), "{case}: the whole note {shown:?} is in the form's view {view:?}, above its footer");
                let content = count_of("dialog:body:content_height").unwrap_or(0.0);
                if content > f64::from(view.height()) + 0.5 {
                    scrolled += 1;
                }
                // While rows follow below, the bottom of the view fades out: the note ends above
                // the fade, or its last line can't be read.
                let below = content - count_of("dialog:body:scroll_y").unwrap_or(0.0) - f64::from(view.height());
                if below > 0.5 {
                    let fade = crate::ui_kit::Panel::body_fade().min(view.height() / 2.0);
                    assert!(
                        shown.bottom() <= view.bottom() - fade + 0.5,
                        "{case}: the note {shown:?} ends above the fade at the bottom of the view {view:?}"
                    );
                }
            }
        }
        assert!(scrolled > 0, "in at least one of these windows the form is taller than its room and scrolls");
    }

    /// #17154: the preview of a point along a path in a moved component marks where the point
    /// lands in the view, not where it lies in the component's own frame.
    #[test]
    fn a_point_along_a_path_in_a_moved_component_previews_where_it_lands() {
        let mut s = solidcraft_engine_app::session();
        s.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence": "Part:1", "translate": [50, 0, 0]})).unwrap();
        let cmds = [("construct.point.along_path".to_string(), json!({"path": {"edge": [55, 0, 10]}, "t": 0.5}))];
        let built = compute(&s, &cmds, colors()).unwrap();
        assert_eq!(built.points.len(), 1, "{:?}", built.points);
        assert!(built.points[0].dist(Vec3::new(55.0, 0.0, 10.0)) < 1e-6, "{:?}", built.points);
    }

    #[test]
    fn a_hole_shows_its_cut_faces_red() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let p = s.preview(&[("solid.hole".to_string(), json!({"position": [20, 15, 20], "diameter": 5, "depth": 10}))]).unwrap();
        let c = colors();
        let b = build(&p.before, &p.after, c);
        // The hole's walls are drawn red where they are, depth-tested like the rest of the body:
        // nothing of the cut is seen through the part, and the old shape is not ghosted.
        assert!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, cut_face(c)) > 0, "the hole's faces, red");
        assert!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, c.body) > 0, "the rest of the box as itself");
        assert!(b.scene.xray.is_empty(), "nothing drawn through the body");
        assert!(b.scene.ghost.is_empty(), "no ghost of the old shape");
        // A feature that only adds material shows no cut.
        let p = s.preview(&[("solid.box".to_string(), json!({"length": 10, "width": 10, "height": 30, "operation": "join"}))]).unwrap();
        let b = build(&p.before, &p.after, c);
        assert_eq!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, cut_face(c)), 0);
        assert_eq!(count(&b.scene, &b.scene.xray, crate::gpu::TRI_SIZE, c.removed), 0);
    }

    /// Graphics' Show removed material in red, off: the cut and the ghost of the shape the
    /// feature replaces are left out, and the body itself is still drawn.
    #[test]
    fn removed_material_can_be_left_fully_transparent() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let cmds = [("solid.hole".to_string(), json!({"position": [20, 15, 20], "diameter": 5, "depth": 10}))];
        let p = s.preview(&cmds).unwrap();
        let plain = colors();
        let b = build(&p.before, &p.after, plain);
        assert!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, cut_face(plain)) > 0, "the cut faces are red while the tint is on");
        let quiet = Colors { cut_tint: false, ..plain };
        let b = build(&p.before, &p.after, quiet);
        assert_eq!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, cut_face(quiet)), 0, "no red faces");
        assert_eq!(count(&b.scene, &b.scene.xray, crate::gpu::TRI_SIZE, quiet.removed), 0, "no see-through cut");
        assert_eq!(count(&b.scene, &b.scene.ghost, crate::gpu::TRI_SIZE, quiet.removed), 0, "no ghost of the old shape");
        assert!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, quiet.body) > 0, "the body is still drawn");
        // The tool of a cut is left out too, its outline alone showing where it goes.
        let cmds = [("solid.box".to_string(), json!({"length": 10, "width": 10, "height": 30, "operation": "new"}))];
        let p = s.preview(&cmds).unwrap();
        let shown = build_tool(&p.before, &p.after, plain, "cut");
        assert!(count(&shown.scene, &shown.scene.xray, crate::gpu::TRI_SIZE, plain.removed) > 0, "the tool is see-through red while the tint is on");
        let b = build_tool(&p.before, &p.after, quiet, "cut");
        assert_eq!(count(&b.scene, &b.scene.xray, crate::gpu::TRI_SIZE, quiet.removed), 0, "no see-through tool");
        assert!(!b.scene.overlay.is_empty(), "the tool's outline still shows where the cut goes");
    }

    #[test]
    fn assembly_motion_keeps_the_real_part_solid_and_only_the_original_pose_red() {
        let mut a = solidcraft_engine_app::session();
        let mut b = solidcraft_engine_app::session();
        a.execute("solid.box", &json!({"length":100,"width":80,"height":10})).unwrap();
        // Stand in for the small volume drift of a moved display mesh. The caller knows
        // these are two placements, not a material-removing feature.
        b.execute("solid.box", &json!({"length":100,"width":80,"height":9.99999999,"corner":[150,0,0]})).unwrap();
        let (before, after) = (a.model.state(), b.model.state());
        let c = colors();
        let generic = build(&before, &after, c);
        assert!(count(&generic.scene, &generic.scene.tris, 28, cut_face(c)) > 0, "reproduce the cut heuristic's false positive");
        let motion = build_motion(&before, &after, Colors { added: c.body, new_body: c.body, ..c });
        assert_eq!(count(&motion.scene, &motion.scene.xray, 28, c.removed), 0);
        assert_eq!(count(&motion.scene, &motion.scene.tris, 28, cut_face(c)), 0);
        assert!(count(&motion.scene, &motion.scene.tris, crate::gpu::TRI_SIZE, c.body) > 0);
        assert!(count(&motion.scene, &motion.scene.ghost, 28, c.removed) > 0);
        assert_eq!(motion.replaced, ["Body1"]);
    }

    /// #32861: the Joint tool drew the part it poses with faces and edges whatever the view's
    /// display style, though the view draws that part in the style before and after. Now it
    /// follows the style: Shaded has no edges, Wireframe no faces and its edges in the wireframe
    /// colour, and Shaded with Hidden Edges also the edges behind the model. A feature's preview
    /// keeps its faces and edges.
    #[test]
    fn a_part_a_joint_poses_is_drawn_in_the_views_display_style() {
        let mut a = solidcraft_engine_app::session();
        let mut b = solidcraft_engine_app::session();
        a.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        b.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0]})).unwrap();
        let (before, after) = (a.model.state(), b.model.state());
        let c = colors();
        // The colours the window's theme gave, not the worker thread's (#32934 review).
        let (wire, behind) = (c.wire_edge, c.hidden_edge);
        let drawn = |b: &Built| {
            (
                // A feature's preview tints the faces it moves as new surface.
                [c.body, c.added].iter().any(|col| count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, *col) > 0),
                count(&b.scene, &b.scene.lines, crate::gpu::LINE_SIZE, c.edge) > 0,
                count(&b.scene, &b.scene.lines, crate::gpu::LINE_SIZE, wire) > 0,
                count(&b.scene, &b.scene.hidden, crate::gpu::LINE_SIZE, behind) > 0,
            )
        };
        // (faces, edges, wireframe edges, hidden edges) for each style.
        for (style, expected) in [
            (0, (true, true, false, false)),
            (1, (true, false, false, false)),
            (2, (false, false, true, false)),
            (3, (true, true, false, true)),
            (4, (true, true, false, false)),
            (5, (true, true, false, false)),
        ] {
            let posed = build_motion(&before, &after, Colors { style, ..c });
            assert_eq!(drawn(&posed), expected, "style {style}");
        }
        for style in 0..=5 {
            assert_eq!(drawn(&build(&before, &after, Colors { style, ..c })), (true, true, false, false), "a feature's preview in style {style}");
        }
    }

    fn plate() -> Session {
        let mut s = solidcraft_engine_app::session();
        for (id, p) in [
            ("sketch.create", json!({"plane": "XY"})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance": 20})),
        ] {
            s.execute(id, &p).unwrap();
        }
        s
    }

    /// The surface test the preview used to run per face against every triangle.
    fn brute_force_on_surface(m: &Mesh, p: Vec3) -> bool {
        let bb = m.bounds();
        let tol = (bb.diagonal() * 2e-3).max(1e-4);
        m.triangles.iter().filter_map(|t| m.tri(t)).any(|[a, b, c]| cad_geom::simplify::closest_on_triangle(p, a, b, c).dist(p) < tol)
    }

    /// A flat sheet of `n × n` squares, two triangles and one face each, lifted by `z`.
    fn sheet(n: usize, z: f64) -> Mesh {
        let mut m = Mesh::default();
        for i in 0..=n {
            for j in 0..=n {
                m.positions.push(Vec3::new(i as f64, j as f64, z));
                m.normals.push(Vec3::Z);
            }
        }
        for i in 0..n {
            for j in 0..n {
                let a = (i * (n + 1) + j) as u32;
                let (b, c, d) = (a + 1, a + n as u32 + 1, a + n as u32 + 2);
                m.triangles.extend([[a, c, d], [a, d, b]]);
                m.tri_face.extend([(i * n + j) as u32; 2]);
            }
        }
        m
    }

    /// The grid answers as a scan of every triangle does, inside, beside and far from the mesh.
    #[test]
    fn surface_index_matches_a_scan() {
        let m = sheet(12, 0.0);
        let index = SurfaceIndex::new(&m).unwrap();
        for k in 0..2000 {
            let f = k as f64;
            let p = Vec3::new((f * 0.37).rem_euclid(15.0) - 1.5, (f * 0.61).rem_euclid(15.0) - 1.5, ((f * 0.13).rem_euclid(1.0) - 0.5) * 0.05);
            assert_eq!(index.contains(p), brute_force_on_surface(&m, p), "{p:?}");
        }
        assert!(SurfaceIndex::new(&Mesh::default()).is_none());
    }

    /// #42198: a grid cell that holds many small triangles measures a point only against those
    /// beside it, and answers as a scan does. 800 triangles of a sheet lie in one cell, as a
    /// triangle far away makes the grid coarse: a point off the sheet was measured against all 800,
    /// at every step of a drag.
    #[test]
    fn a_crowded_cell_measures_only_the_triangles_beside_the_point() {
        let mut m = sheet(20, 0.0);
        let first = m.positions.len() as u32;
        m.positions.extend([Vec3::new(1000.0, 1000.0, 0.0), Vec3::new(1001.0, 1000.0, 0.0), Vec3::new(1000.0, 1001.0, 0.0)]);
        m.normals.extend([Vec3::Z; 3]);
        m.triangles.push([first, first + 1, first + 2]);
        m.tri_face.push(400);
        let index = SurfaceIndex::new(&m).unwrap();
        for k in 0..2000 {
            let f = k as f64;
            let p = Vec3::new((f * 0.37).rem_euclid(30.0) - 5.0, (f * 0.61).rem_euclid(30.0) - 5.0, (f * 0.13).rem_euclid(8.0) - 4.0);
            assert_eq!(index.contains(p), brute_force_on_surface(&m, p), "{p:?}");
        }
        let measured = |z: f64| {
            let before = TRIANGLES_MEASURED.with(std::cell::Cell::get);
            for k in 0..400 {
                let p = Vec3::new(f64::from(k % 20) + 0.5, f64::from(k / 20) + 0.5, z);
                assert_eq!(index.contains(p), z == 0.0, "{p:?}");
            }
            TRIANGLES_MEASURED.with(std::cell::Cell::get) - before
        };
        assert_eq!(measured(5.0), 0, "a point 5 above the sheet, past the tolerance, is beside no triangle");
        let on = measured(0.0);
        assert!(on <= 10 * 400, "400 points on the sheet measured {on} triangles, not a few each");
    }

    /// How many triangles classifying the faces of a sheet of `n × n` squares, against an old
    /// sheet of the same size, measured points against ([`TRIANGLES_MEASURED`]): the work that
    /// used to freeze the app.
    fn classify_sheet(n: usize) -> usize {
        let (old, same, lifted) = (sheet(n, 0.0), sheet(n, 0.0), sheet(n, 5.0));
        let nf = n * n;
        let before = TRIANGLES_MEASURED.with(std::cell::Cell::get);
        let on = new_faces(&same, nf, &old);
        let off = new_faces(&lifted, nf, &old);
        let measured = TRIANGLES_MEASURED.with(std::cell::Cell::get) - before;
        assert!(on.iter().all(|new| !new), "faces on the old surface are not new");
        assert!(off.iter().all(|new| *new), "faces off the old surface are new");
        measured
    }

    /// Thousands of faces (a modeled thread's) are classified at once, not face by face against
    /// every triangle: filleting beside a thread froze the app for minutes.
    ///
    /// The triangles measured are counted, not the time taken, so a busy machine can't fail it
    /// (#9901). 900 faces are classified, then 3 600, four times as many: linear is 4x, the
    /// face-against-triangle cost 16x or more; at most eight.
    #[test]
    fn many_faces_are_classified_quickly() {
        let (small, big) = (classify_sheet(30), classify_sheet(60));
        assert!(small > 0 && big <= 8 * small, "900 faces measured {small} triangles, 3 600 measured {big}");
    }

    /// A fillet preview stands in for the body: the round, which cuts the edge away, is drawn
    /// red, the rest is kept, and the old body is not ghosted. The session is unchanged.
    #[test]
    fn fillet_preview_scene() {
        let s = plate();
        let (rev, undo) = (s.revision, s.undo.len());
        let b = compute(&s, &[("solid.fillet".into(), json!({"edges": [[0, 0, 10]], "radius": 3}))], colors()).unwrap();
        assert_eq!(b.replaced, vec!["Body1".to_string()]);
        let cut = count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, cut_face(colors()));
        let kept = count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, colors().body);
        assert!(cut > 0 && kept > 0, "cut {cut} kept {kept}");
        assert!(b.scene.ghost.is_empty() && b.scene.xray.is_empty());
        assert_eq!(s.revision, rev);
        assert_eq!(s.undo.len(), undo);
    }

    #[test]
    fn sharp_edges_hide_the_tangent_joins_in_a_fillet_preview() {
        let s = plate();
        let cmds = [("solid.fillet".to_string(), json!({"edges": [[0, 0, 10]], "radius": 3}))];
        let p = s.preview(&cmds).unwrap();
        let ordinary = build(&p.before, &p.after, colors()).scene;
        let sharp = build(&p.before, &p.after, Colors { style: 4, ..colors() }).scene;
        assert_eq!(sharp.tris, ordinary.tris, "the round is shaded as before");
        assert!(!sharp.lines.is_empty(), "the plate's corners and the ends of the round remain");
        assert!(sharp.lines.len() < ordinary.lines.len(), "the two tangent sides of the round disappear");
        let faint = build(&p.before, &p.after, Colors { style: 5, ..colors() }).scene;
        assert_eq!(faint.lines.len(), ordinary.lines.len());
        assert_ne!(faint.lines, ordinary.lines, "the preview draws the tangent sides with the faint line");
    }

    /// Scale's preview hides the old body and draws no ghost of it, so a body scaled down is not
    /// covered by its old self; the new body is still drawn and still stands in for the old one.
    #[test]
    fn scale_preview_draws_no_ghost_of_the_old_body() {
        let s = plate();
        let cmds = [("solid.scale".to_string(), json!({"bodies": ["Body1"], "factor": 0.5}))];
        let b = compute(&s, &cmds, Colors { replaced_ghost: false, ..colors() }).unwrap();
        assert_eq!(b.replaced, vec!["Body1".to_string()]);
        assert!(!b.scene.tris.is_empty(), "the scaled body is drawn");
        assert!(b.scene.ghost.is_empty(), "no ghost of the old body");
        assert!(b.scene.xray.is_empty(), "the smaller body is not shown as cut material");
        assert_eq!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, cut_face(colors())), 0, "nor drawn red");
    }

    /// A fillet on the outside edges of a part draws the round red where it is, opaque and
    /// depth-tested, instead of a see-through ghost of the material it removes. That ghost,
    /// draped down a long rounded rim, and the round seen through the part from every side,
    /// read as a large broken shape. Running into a boss, the boss stays the body's colour.
    #[test]
    fn a_fillet_preview_draws_its_cut_faces_red_without_a_ghost() {
        let s = session_of(&[
            ("solid.box", json!({"length": 60, "width": 40, "height": 30, "center": [0, 0, 15]})),
            ("solid.cylinder", json!({"radius": 12, "height": 50, "base": [10, -20, 0], "operation": "join"})),
        ]);
        let c = colors();
        let b = compute(&s, &[("solid.fillet".into(), json!({"edges": [[-16, -20, 30]], "radius": 4}))], c).unwrap();
        assert_eq!(b.replaced, vec!["Body1".to_string()]);
        assert!(b.scene.ghost.is_empty(), "no ghost of the removed material");
        assert!(b.scene.xray.is_empty(), "nothing drawn through the part");
        let red: Vec<[f64; 3]> = b
            .scene
            .tris
            .as_chunks::<{ crate::gpu::TRI_SIZE }>()
            .0
            .iter()
            .filter(|v| {
                v.get(24..28).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes).and_then(|i| b.scene.palette.get(crate::gpu::PaletteIndex(i)))
                    == Some(cut_face(c))
            })
            .map(|v| {
                let f = |k: usize| f32::from_le_bytes([v[4 * k], v[4 * k + 1], v[4 * k + 2], v[4 * k + 3]]) as f64;
                [f(0), f(1), f(2)]
            })
            .collect();
        assert!(!red.is_empty(), "the round is drawn red");
        // Every red point is on the round: within its radius of the edge it replaced (y = -20,
        // z = 30), never down the walls or over the top.
        for [_, y, z] in &red {
            assert!((y + 20.0).abs() <= 4.0 + 1e-3 && (30.0 - z) <= 4.0 + 1e-3, "red away from the round at y {y} z {z}");
        }
        assert!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, c.body) > 0, "the rest of the part, and the boss, as themselves");
    }

    /// Fillet and Chamfer show their result as any other feature does: no removed material in
    /// red at all (no ghost, nothing seen through the part, no red faces), the round tinted as
    /// new surface. A shell or a hole keeps its cut faces red, and the preference still turns the
    /// red off everywhere.
    #[test]
    fn fillet_and_chamfer_previews_show_no_removed_material() {
        use crate::scenario::Harness;
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        for (command, red) in
            [("solid.fillet", false), ("solid.chamfer", false), ("solid.vertex_chamfer", false), ("solid.shell", true), ("solid.hole", true)]
        {
            h.app.start(command);
            assert!(h.app.dialog.is_some(), "{command} opens its dialog");
            assert_eq!(super::colors(&h.app).cut_tint, red, "{command}");
            h.app.dialog = None;
        }
        h.app.preferences.cut_preview_tint = false;
        h.app.start("solid.shell");
        assert!(!super::colors(&h.app).cut_tint, "the preference turns the red off for every feature");
        h.app.dialog = None;
        // The scene the fillet's colours draw: the round as new surface, nothing red.
        let s = plate();
        let c = Colors { cut_tint: false, ..colors() };
        let b = compute(&s, &[("solid.fillet".into(), json!({"edges": [[0, 0, 10]], "radius": 3}))], c).unwrap();
        assert!(b.scene.ghost.is_empty() && b.scene.xray.is_empty(), "no ghost and nothing through the part");
        assert_eq!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, cut_face(c)), 0, "no red faces");
        assert!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, c.added) > 0, "the round, tinted as new surface");
        assert!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, c.body) > 0, "the rest as itself");
    }

    /// Graphics' Tint new surface in a preview, off: the changed body is drawn as itself, and
    /// no face of it is worked out.
    #[test]
    fn the_tint_on_new_surface_can_be_turned_off() {
        let s = plate();
        let cmds = [("solid.fillet".to_string(), json!({"edges": [[0, 0, 10]], "radius": 3}))];
        let plain = Colors { tint_new: false, ..colors() };
        let b = compute(&s, &cmds, plain).unwrap();
        assert_eq!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, plain.added), 0, "nothing is tinted");
        assert!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, plain.body) > 0, "the body is drawn as itself");
    }

    /// With the tint on, a round far smaller than the part is new surface too. Every facet of
    /// this one lies within the preview's tolerance (half a millimetre here) of the faces it is
    /// tangent to, so no point on it is off the old body and only the kernel's record of what
    /// the fillet generated can tell.
    #[test]
    fn a_small_round_on_a_large_part_is_tinted_as_new() {
        let mut s = solidcraft_engine_app::session();
        for (id, p) in [
            ("sketch.create", json!({"plane": "XY"})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [200, 150]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance": 10})),
        ] {
            s.execute(id, &p).unwrap();
        }
        // The plate's diagonal is 250 mm, so a point counts as on the old surface within half a
        // millimetre: a 0.5 mm round never leaves it, bulging 0.15 mm at the most.
        let tinted = Colors { tint_new: true, ..colors() };
        let b = compute(&s, &[("solid.fillet".into(), json!({"edges": [[100, 0, 10]], "radius": 0.5}))], tinted).unwrap();
        // The round cuts the edge away, so it is new surface in the cut colour.
        let added = count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, cut_face(tinted));
        assert!(added > 0, "the round is drawn as new surface, not as part of the old body");
        assert!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, tinted.body) > 0, "the rest of the plate is kept");
    }

    /// A cut shows its tool see-through and replaces nothing.
    #[test]
    fn cut_preview_scene() {
        let mut s = plate();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [20, 15], "radius": 5})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let b = compute(&s, &[("solid.extrude".into(), json!({"distance": 20, "operation": "cut"}))], colors()).unwrap();
        assert!(b.replaced.is_empty());
        assert!(b.scene.tris.is_empty() && !b.scene.xray.is_empty());
        assert!(b.error.is_none());
    }

    /// A new body is all new surface and replaces nothing; a bad value is an error.
    #[test]
    fn extrude_preview_scene() {
        let mut s = solidcraft_engine_app::session();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [0, 0], "radius": 5})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let b = compute(&s, &[("solid.extrude".into(), json!({"distance": "15 mm"}))], colors()).unwrap();
        assert!(b.replaced.is_empty());
        assert_eq!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, colors().body), 0);
        // #1805: a new body has its own colour, not a join's.
        assert!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, colors().new_body) > 0);
        assert_eq!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, colors().added), 0);
        assert!(b.scene.ghost.is_empty());
        assert!(compute(&s, &[("solid.extrude".into(), json!({"distance": "1 +"}))], colors()).is_err());
        assert!(s.model.state().bodies.is_empty());
    }

    /// A plugin's live preview shows the bodies it makes in the colours Run gives them (#19707):
    /// a new body with a look is drawn in it, one without keeps the New Body colour, and other
    /// commands' new bodies keep it whatever their look.
    #[test]
    fn new_bodies_are_drawn_in_the_colour_they_are_given() {
        let s = solidcraft_engine_app::session();
        let cmds = [
            ("solid.box".to_owned(), json!({"length": 10, "width": 10, "height": 2, "body_name": "Plate"})),
            ("solid.box".to_owned(), json!({"length": 4, "width": 4, "height": 4, "corner": [20, 0, 0], "body_name": "Text"})),
            ("appearance.assign".to_owned(), json!({"bodies": ["Plate"], "color": "#228b22", "name": "Forest"})),
        ];
        let p = s.preview(&cmds).unwrap();
        let looks = new_body_looks(&p);
        let green = *looks.get("Plate").expect("the plate has its look");
        assert!(green[1] > green[0] && green[1] > green[2] && green[3] == 255, "{green:?}");
        assert!(!looks.contains_key("Text"), "{looks:?}");
        let b = build_as(&p.before, &p.after, colors(), None, &looks);
        assert!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, green) > 0, "the plate in its colour");
        assert!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, colors().new_body) > 0, "the text in the New Body colour");
        let b = compute(&s, &cmds, colors()).unwrap();
        assert_eq!(count(&b.scene, &b.scene.tris, crate::gpu::TRI_SIZE, green), 0, "not a plugin run: the New Body colour");
    }

    /// A new body with a see-through look is drawn see-through, at the alpha the viewport gives
    /// that opacity (#33150: translucent stock around a part hid the part). The opaque new body
    /// beside it stays opaque, and the part inside is left to the model scene.
    #[test]
    fn a_see_through_new_body_is_drawn_see_through_beside_opaque_ones() {
        let s = session_of(&[("solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Part"}))]);
        let cmds = [
            ("solid.box".to_owned(), json!({"corner": [-3, -3, -3], "length": 36, "width": 26, "height": 16, "body_name": "Stock"})),
            ("appearance.assign".to_owned(), json!({"bodies": ["Stock"], "color": "#f59e0b", "opacity": 0.35})),
            ("solid.box".to_owned(), json!({"corner": [40, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Stop"})),
            ("appearance.assign".to_owned(), json!({"bodies": ["Stop"], "color": "#228b22"})),
        ];
        let p = s.preview_world(&cmds).unwrap();
        let looks = new_body_looks(&p);
        let b = build_as(&p.before, &p.after, colors(), None, &looks);
        assert!(b.replaced.is_empty(), "the part inside the stock remains in the model scene");
        assert!(!looks.contains_key("Part"));
        let vertices = |bytes: &[u8], color| count(&b.scene, bytes, crate::gpu::TRI_SIZE, color);
        let stock = [245, 158, 11, 89]; // 0.35 × 255 = 89.25, rounded as the viewport does.
        let stop = [34, 139, 34, 255];
        assert_eq!(looks["Stock"], stock);
        assert!(vertices(&b.scene.glass, stock) > 0);
        assert_eq!(vertices(&b.scene.tris, stock), 0);
        assert!(vertices(&b.scene.tris, stop) > 0);
        assert_eq!(vertices(&b.scene.glass, stop), 0);
        assert!(b.scene.ghost.is_empty() && b.scene.xray.is_empty());
    }

    /// Section Analysis caps the cut of a closed see-through body (#20870), and the stock a run
    /// makes is one once applied: its preview's triangles are in the section's stream as well,
    /// so the preview's cut is capped too. An open see-through body (four walls and no ends) has
    /// no cut face and stays out of it.
    #[test]
    fn a_closed_see_through_new_body_is_in_the_sections_cap_and_an_open_one_is_not() {
        let s = solidcraft_engine_app::session();
        let cmds = [
            ("solid.box".to_owned(), json!({"length": 36, "width": 26, "height": 16, "body_name": "Stock"})),
            ("appearance.assign".to_owned(), json!({"bodies": ["Stock"], "color": "#f59e0b", "opacity": 0.35})),
            ("sketch.create".to_owned(), json!({"plane": "XY", "name": "Square"})),
            ("sketch.rectangle.two_point".to_owned(), json!({"p0": [60, 0], "p1": [70, 10]})),
            ("sketch.finish".to_owned(), json!({})),
            ("surface.extrude".to_owned(), json!({"sketch": "Square", "distance": "10 mm", "body_name": "Tube"})),
            ("appearance.assign".to_owned(), json!({"bodies": ["Tube"], "color": "#2563eb", "opacity": 0.5})),
        ];
        let p = s.preview_world(&cmds).unwrap();
        assert!(p.after.body("Stock").unwrap().is_closed() && !p.after.body("Tube").unwrap().is_closed());
        let looks = new_body_looks(&p);
        let (stock, tube) = (looks["Stock"], looks["Tube"]);
        assert!(stock[3] < 255 && tube[3] < 255 && stock != tube, "{stock:?} {tube:?}");
        let b = build_as(&p.before, &p.after, colors(), None, &looks);
        let vertices = |bytes: &[u8], color| count(&b.scene, bytes, crate::gpu::TRI_SIZE, color);
        assert!(vertices(&b.scene.glass, stock) > 0 && vertices(&b.scene.glass, tube) > 0, "both are drawn see-through");
        assert_eq!(vertices(&b.scene.cut_glass, stock), vertices(&b.scene.glass, stock), "the whole stock is in the section's stream");
        assert_eq!(vertices(&b.scene.cut_glass, tube), 0, "the open tube is not");
    }

    fn session_of(cmds: &[(&str, Value)]) -> Session {
        let mut s = solidcraft_engine_app::session();
        for (id, p) in cmds {
            s.execute(id, p).unwrap();
        }
        s
    }

    /// A block and a two-letter text to cut into it.
    fn text_on_block() -> (Session, Vec<(String, Value)>) {
        let s = session_of(&[
            ("sketch.create", json!({"plane": "XY"})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 20]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance": 10})),
            ("sketch.create", json!({"plane": "XY"})),
            ("sketch.text", json!({"text": "AB", "at": [5, 5], "height": 10})),
            ("sketch.finish", json!({})),
        ]);
        (s, vec![("solid.extrude".to_string(), json!({"distance": 2, "operation": "cut"}))])
    }

    /// A tool feature's live preview builds its tool without the boolean: a cut into nothing
    /// shows its tool with no error (OK will report it), while the whole preview has the error.
    #[test]
    fn a_tool_preview_builds_the_tool_without_the_boolean() {
        let s = session_of(&[
            ("sketch.create", json!({"plane": "XY"})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})),
            ("sketch.finish", json!({})),
        ]);
        let cmds = vec![("solid.extrude".to_string(), json!({"distance": 2, "operation": "cut"}))];
        let tool = compute_tool(&s, &cmds, colors()).unwrap();
        assert!(tool.error.is_none() && !tool.scene.xray.is_empty(), "{:?}", tool.error);
        let whole = compute(&s, &cmds, colors()).unwrap();
        assert!(whole.error.as_deref().is_some_and(|e| e.contains("no body to cut")), "{:?}", whole.error);
        assert_eq!(whole.scene.xray.len(), tool.scene.xray.len());
    }

    /// #3085: a cut sketched in the root, where every body lives in a component, cuts every body
    /// it meets (#1234). The preview said "there is no body to cut or intersect" all the same,
    /// while the cut itself went through.
    #[test]
    fn a_cut_from_an_empty_root_is_not_refused_by_its_preview() {
        let mut s = session_of(&[
            ("component.create", json!({"name": "Part"})),
            ("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})),
            ("component.activate", json!({"component": "root"})),
            ("sketch.create", json!({"plane": "XY"})),
            ("sketch.rectangle.two_point", json!({"p0": [3, 3], "p1": [7, 7]})),
            ("sketch.finish", json!({})),
        ]);
        let params = json!({"distance": 20, "operation": "cut"});
        let cmds = vec![("solid.extrude".to_string(), params.clone())];
        assert_eq!(extrusion_target_error(&s, &cmds, &s.model.state()), None);
        s.execute("solid.extrude", &params).unwrap();
        let volume = s.model.state().body("Block").map(|b| solidcraft_engine::kernel::measure(&b.body).unwrap().volume).unwrap_or(0.0);
        assert!((volume - (1000.0 - 160.0)).abs() < 1e-6, "{volume}");
    }

    /// While an arrow is dragged the inputs change faster than a tool is built: a tool built
    /// for inputs since changed is shown anyway (then the latest computed), an error only for
    /// the inputs it belongs to.
    #[test]
    fn a_tool_for_inputs_since_changed_still_shows() {
        let (s, cmds) = text_on_block();
        let tool = compute_tool(&s, &cmds, colors()).unwrap();
        let mut pv = PreviewState::default();
        let (tx, rx) = std::sync::mpsc::channel();
        pv.running = Some((1, rx));
        pv.running_tool = true;
        tx.send(WorkerResult::settled(Ok(tool))).unwrap();
        pv.poll(2, None);
        assert!(pv.running.is_none() && pv.active && pv.shown_key == Some(1), "shown, and key 2 still to compute");
        let (tx, rx) = std::sync::mpsc::channel();
        pv.running = Some((3, rx));
        pv.running_tool = true;
        tx.send(WorkerResult::settled(Err("too far".into()))).unwrap();
        pv.poll(4, None);
        assert!(pv.error.is_none() && pv.shown_key == Some(1), "an old error is dropped");
    }

    /// A design leaving the window (another tab) takes its preview off the viewport: an empty
    /// scene in the slot the viewport reads, under a new key. A fresh slot left the fillet
    /// preview of the old design drawn over the new tab's empty design.
    #[test]
    fn reset_hands_the_viewport_an_empty_scene() {
        let mut pv = PreviewState::default();
        let mut sc = GpuScene::default();
        let white = sc.color([255; 4]);
        sc.xray_tri([0.0; 3], [0.0, 0.0, 1.0], white);
        pv.set_scene(sc);
        pv.active = true;
        pv.replaced = vec!["Body1".into()];
        let slot = pv.slot.clone();
        let key = pv.key;
        // The viewport took the scene.
        assert!(slot.lock().unwrap().take().is_some_and(|s| !s.xray.is_empty()));
        pv.reset();
        assert!(std::sync::Arc::ptr_eq(&slot, &pv.slot), "the slot the viewport reads");
        assert_ne!(pv.key, key, "a new key: the viewport takes the slot again");
        assert!(slot.lock().unwrap().as_ref().is_some_and(|s| s.xray.is_empty() && s.blocks.is_empty()));
        assert!(!pv.active && pv.replaced.is_empty());
    }

    /// #29568 with a refusal that names its faces: with "Certify geometry" off, a Draft the fast
    /// preview refuses (a post's four walls at 20°, one wall's edge closing) is shown with its
    /// list and marked unretried, so the preview waits and retries certified; the certified pass
    /// refuses it again, settled, with the same list. No kernel can build it: the walls meet
    /// 5 / tan 20° = 13.737 above the base, and the boss on the post's top at 50 would hang in the air.
    #[test]
    fn a_fast_preview_refusal_with_faces_is_retried_certified_and_keeps_its_list() {
        solidcraft_kernel::rigor::following_designs(|| {
            let mut s = Session::default();
            assert!(!s.doc.certify_geometry);
            s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 50, "body_name": "Post"})).unwrap();
            let boss = json!({"radius": 2, "height": 5, "base": [5, 5, 50], "axis": [0, 0, 1], "operation": "join", "targets": ["Post"]});
            s.execute("solid.cylinder", &boss).unwrap();
            let draft = json!({"faces": [[10, 5, 25], [0, 5, 25], [5, 10, 25], [5, 0, 25]], "angle": "20 deg", "neutral": "XY", "body": "Post"});
            let cmds = vec![("solid.draft".to_string(), draft)];
            let fast = compute_outcome(&s, &cmds, colors());
            assert!(fast.unretried, "the fast refusal waits for its certified retry");
            let Ok(shown) = &fast.job else { panic!("the model is shown with the refusal: {:?}", fast.job.as_ref().err()) };
            let listed = shown.refused.clone().unwrap_or_else(|| panic!("no faces listed: {:?}", shown.error));
            assert!(shown.error.is_some());
            let mut certified = s.scratch();
            certified.model.set_preview_certified(true);
            let retried = compute_outcome(&certified, &cmds, colors());
            assert!(!retried.unretried, "the certified refusal is settled");
            let Ok(again) = &retried.job else { panic!("{:?}", retried.job.as_ref().err()) };
            assert_eq!(again.refused.as_deref(), Some(&*listed), "the same faces, listed again");
        });
    }
}

#[cfg(test)]
#[path = "preview_drag_tests.rs"]
mod drag_tests;

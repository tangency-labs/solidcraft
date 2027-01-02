//! The SolidCraft engine.
//!
//! Every user-visible action is a command with a stable, dotted, lower-case id
//! (`solid.extrude`, `sketch.create`, `solid.fillet`, `timeline.rollback`). Commands take JSON
//! parameters and never open dialogs; the UI, the command palette, scripts, the CLI and the
//! control channel all run the same commands through [`Session::execute`].
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod agent_setup;
pub mod agent_tools;
pub mod apps;
pub mod batch_failing;
pub mod batch_params;
pub mod batch_preflight;
pub mod browser_ahead;
pub mod browser_find;
pub mod capture;
pub mod cmd;
pub mod control_auth;
pub mod control_pending;
pub mod cosmetic_threads;
pub mod crash;
pub mod crash_share;
#[cfg(not(target_arch = "wasm32"))]
mod crash_symbols;
pub mod cut_face;
pub mod drawing_balloon_paper;
pub mod drawing_dimension_paper;
pub mod drawing_hardware_callout;
pub mod drawing_note_paper;
pub mod drawing_picture;
pub mod drawing_pictures;
pub mod drawing_revision_paper;
pub mod drawing_scene;
mod drawing_table_paper;
pub mod drawing_view;
pub mod easyprint;
mod edit_start;
pub mod export_name;
mod failure_codes;
pub mod forms_prototype;
pub mod frames;
pub mod fuzz;
pub mod generator;
#[cfg(not(target_arch = "wasm32"))]
pub mod gpg;
pub mod kernel_case;
pub mod licences;
mod mesh_lines;
pub mod occurrences;
pub mod old_certificates;
pub mod origins;
mod packed_text;
pub mod panels;
pub mod paper_words;
pub mod params;
mod pattern_names;
pub mod pick_pieces;
pub mod plugin;
pub mod point_cloud_pick;
pub mod product_scene;
pub mod recovery;
pub mod render_decals;
pub mod render_jobs;
pub mod render_lights;
pub mod render_preparation;
pub mod render_screens;
pub mod report_issue;
pub mod ribbon;
pub mod sample;
pub mod schema;
pub mod script_api;
mod section_attachment;
pub mod selection_context;
#[cfg(not(target_arch = "wasm32"))]
pub mod slicer_files;
mod slicer_icon;
pub mod slicers;
pub mod snap;
pub mod status_details;
pub mod status_items;
pub mod step_delta;
pub mod thumbnail;
pub mod timing;
pub mod title_block_text;
#[cfg(feature = "usage-stats")]
pub mod usage;
pub mod version_compare;
pub mod view;
mod view_context;
pub mod weld_beads;

use solidcraft_geom::prelude::*;
use std::sync::{Arc, Weak};

use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_doc::drawing::Owner;
use solidcraft_doc::{Document, Model, ModelState};

pub use cmd::Addition;
pub use cmd::CommandInfo;
pub use cmd::CommandSpec;
pub use cmd::CopiedFeatures;
pub use cmd::FromSelection;
pub use cmd::LinkProblem;
pub use cmd::LinkState;
pub use cmd::NotKept;
pub use cmd::OpenSteps;
pub use cmd::PlaneNow as AnnotationPlaneNow;
pub use cmd::ThicknessJob;
pub use cmd::addition;
pub use cmd::annotation_plane_now;
pub use cmd::annotation_view_plane;
pub use cmd::auto_operation;
pub use cmd::command_specs;
pub use cmd::convert_blend_refusal;
pub use cmd::dimension_operands;
pub use cmd::dimension_roles;
pub use cmd::drawing_export::{PrintedPdf, print_pdf};
pub use cmd::extrude_reach;
pub use cmd::feature_to_object_target;
pub use cmd::find_command;
pub use cmd::gusset_largest_sizes;
pub use cmd::joinable_body;
pub use cmd::marked_body;
pub use cmd::motion::AutomaticExplode;
pub use cmd::motion::shown_exploded_view;
pub use cmd::motion_warm::{WarmStart, study_step_copy, warm_start_after};
pub use cmd::named_view_camera;
pub use cmd::normalize_command_id;
pub use cmd::parameter_completions;
pub use cmd::resolve_design_links;
pub use cmd::save_all_failure;
pub use cmd::save_all_skip_reason;
pub use cmd::scan_align::preview_align as preview_scan_align;
pub use cmd::settings::MAX_PROFILE_NAME;
pub use cmd::settings::profile_name;
pub use cmd::shown_scope;
pub use cmd::shown_scope_for;
pub use cmd::sketch_join_target;
pub use cmd::sketch_selection;
pub use cmd::standard_view;
pub use cmd::use_import_cache_dir;
pub use cmd::{use_step_import_store, wait_for_kept_designs};
pub use edit_start::EditStart;
pub use edit_start::RefreshedSketchModel;
pub use edit_start::SketchDomain;
pub use edit_start::SketchFinishEvent;
pub use solidcraft_doc as doc;
pub use solidcraft_doc::Visibility;
pub use solidcraft_geom as geom;
pub use solidcraft_geom::note;
pub use solidcraft_io as io;
pub use solidcraft_kernel as kernel;
pub use solidcraft_profile as profile;
pub use solidcraft_render as render;
pub use solidcraft_sketch as sketch;
pub use view_context::ViewContext;
pub use view_context::ViewDescriptor;

/// Longest accepted request line on the JSON-lines channels (MCP over stdio and the control
/// server over loopback), so both refuse runaway input at the same size.
pub const MAX_LINE: usize = 16 << 20;

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("{text}", text = panels::commands::error_text(.0.clone()))]
    Panel(#[from] panels::PanelError),
    #[error("unknown command `{0}`{hint}", hint = cmd::did_you_mean(.0))]
    UnknownCommand(String),
    #[error("`{0}` is not available right now: {1}")]
    Disabled(String, String),
    #[error("invalid parameters for `{cmd}`: {msg}")]
    BadParams { cmd: String, msg: String },
    /// Saving this design would overwrite another program's changes.
    #[error(
        "{0}: the file was changed by another program or computer since it was opened or last saved; save to another file with file.save_as, or pass `overwrite: true` to replace it"
    )]
    FileChangedOnDisk(String),
    /// A component link would depend on itself, directly or through other files.
    #[error("component link cycle (a design can't be linked into itself): {}", .paths.join(" → "))]
    LinkCycle { paths: Vec<String> },
    #[error("{0}")]
    Other(String),
    /// A feature that failed with a kernel call's error: its error, as [`EngineError::Other`]
    /// words it, and the call's stable code ([`solidcraft_kernel::failure`]).
    #[error("{}", .0.error)]
    Feature(Box<FeatureFailure>),
    /// A feature that refused some faces of its body: its error, as the result words it, and
    /// the faces, grouped by why ([`solidcraft_doc::DocError::RefusedFaces`]).
    #[error("{}", .0.error)]
    RefusedFaces(Box<RefusedFailure>),
    #[error("plugin: {0}")]
    Plugin(#[from] craft_plugin::HostError),
    /// A plugin failed while it ran or was refused before it ran: named, with its file.
    #[error("{}", .0.text())]
    PluginFailed(Box<plugin::PluginFailure>),
    /// The host's pre-command check ([`Session::set_command_check`]) refused the command, or a
    /// plugin run by name was refused a permission ([`plugin::missing_grant`]); the message is
    /// the reason it gave.
    #[error("{reason}")]
    Refused { cmd: String, reason: String },
    /// A command panicked; the document was kept as it was (a bug: please report it).
    #[error("internal error in `{0}` (the design was kept as it was): {1}")]
    Internal(String, String),
    /// The work running the command was cancelled ([`solidcraft_doc::progress::Progress::cancel`])
    /// while it ran: nothing was applied, whatever was computed before the cancel came in.
    #[error("`{0}` was cancelled; nothing was applied")]
    Cancelled(String),
}

impl From<solidcraft_doc::DocError> for EngineError {
    fn from(e: solidcraft_doc::DocError) -> Self {
        match e {
            solidcraft_doc::DocError::Kernel(e) => e.into(),
            e => EngineError::Other(e.to_string()),
        }
    }
}
impl From<solidcraft_sketch::SketchError> for EngineError {
    fn from(e: solidcraft_sketch::SketchError) -> Self {
        EngineError::Other(e.to_string())
    }
}
impl From<solidcraft_kernel::KernelError> for EngineError {
    fn from(e: solidcraft_kernel::KernelError) -> Self {
        match e {
            // A panic the kernel caught: internal, as one in the command would be. The command's id
            // is filled in where the command is run (`Session::execute`).
            solidcraft_kernel::KernelError::Internal(m) => EngineError::Internal(String::new(), m),
            e => EngineError::Other(e.to_string()),
        }
    }
}

impl EngineError {
    /// The plugin host's error underneath, for a program to tell refusals apart.
    pub fn host_error(&self) -> Option<&craft_plugin::HostError> {
        match self {
            EngineError::Plugin(error) => Some(error),
            EngineError::PluginFailed(failure) => Some(&failure.error),
            _ => None,
        }
    }
    /// The error a failed feature's result reports: internal when the kernel caught a panic,
    /// with the kernel call's code when the result has one and whether a fast preview skipped
    /// its certified retry (#29568).
    pub(crate) fn of_feature(r: &solidcraft_doc::FeatureResult, error: String) -> EngineError {
        if r.internal {
            return EngineError::Internal(String::new(), error);
        }
        match &r.error_code {
            _ if let Some(faces) = &r.refused_faces => {
                if let Some(code) = &r.error_code {
                    failure_codes::note(&error, code);
                }
                EngineError::RefusedFaces(Box::new(RefusedFailure {
                    error,
                    faces: faces.clone(),
                    code: r.error_code.clone(),
                    unretried: r.unretried,
                    size_unsearched: r.size_unsearched,
                }))
            }
            Some(code) => {
                failure_codes::note(&error, code);
                EngineError::Feature(Box::new(FeatureFailure {
                    error,
                    code: Some(code.clone()),
                    unretried: r.unretried,
                    size_unsearched: r.size_unsearched,
                }))
            }
            None if r.unretried || r.size_unsearched => {
                EngineError::Feature(Box::new(FeatureFailure { error, code: None, unretried: r.unretried, size_unsearched: r.size_unsearched }))
            }
            None => EngineError::Other(error),
        }
    }
    /// The faces a failed feature refused, grouped by why ([`EngineError::RefusedFaces`]).
    pub fn refused_faces(&self) -> Option<&std::sync::Arc<solidcraft_doc::RefusedFaces>> {
        match self {
            EngineError::RefusedFaces(f) => Some(&f.faces),
            _ => None,
        }
    }
    /// The stable code of the kernel call this error was made from, when it was made from one: a
    /// failed feature's ([`EngineError::Feature`]).
    pub fn error_code(&self) -> Option<&solidcraft_kernel::ErrorCode> {
        match self {
            EngineError::Feature(f) => f.code.as_ref(),
            EngineError::RefusedFaces(f) => f.code.as_ref(),
            _ => None,
        }
    }
    /// Whether this failure came from a live preview's fast pass that was not retried certified (#29568).
    pub fn is_unretried(&self) -> bool {
        match self {
            EngineError::Feature(f) => f.unretried,
            EngineError::RefusedFaces(f) => f.unretried,
            _ => false,
        }
    }
    /// Whether this refusal of a live preview's first pass is final, but left out the search for a
    /// size it can name: the preview at rest and OK search (#36093).
    pub fn is_size_unsearched(&self) -> bool {
        match self {
            EngineError::Feature(f) => f.size_unsearched,
            EngineError::RefusedFaces(f) => f.size_unsearched,
            _ => false,
        }
    }
    /// The largest fitting size reported by the kernel when a blend is refused as too large, if
    /// the backend reported one (#10849). None where the refusal only names a size at which the
    /// blend stays on its faces: larger ones may build (#36093 review).
    pub fn largest_fit(&self) -> Option<solidcraft_kernel::BlendFit> {
        let text = match self {
            EngineError::Feature(f) => f.error.as_str(),
            EngineError::Other(s) => s.as_str(),
            _ => return None,
        };
        solidcraft_kernel::largest_blend_fit(text)
    }
}

/// A feature that refused some faces of its body ([`EngineError::RefusedFaces`]).
#[derive(Debug, Clone, PartialEq)]
pub struct RefusedFailure {
    /// The feature's error, as its result words it.
    pub error: String,
    pub faces: std::sync::Arc<solidcraft_doc::RefusedFaces>,
    /// The code of the kernel call that refused them, where one did.
    pub code: Option<solidcraft_kernel::ErrorCode>,
    /// Whether this refusal came from a fast preview run that was not retried certified (#29568).
    pub unretried: bool,
    /// Whether it is final but for a size it can name ([`EngineError::is_size_unsearched`]).
    pub size_unsearched: bool,
}

/// A feature that failed with a kernel call's error or an unretried fast preview refusal ([`EngineError::Feature`]).
#[derive(Debug, Clone, PartialEq)]
pub struct FeatureFailure {
    /// The feature's error, as its result words it.
    pub error: String,
    /// The kernel call's stable code, when the failure came from a kernel call.
    pub code: Option<solidcraft_kernel::ErrorCode>,
    /// Whether this refusal came from a fast preview run that was not retried certified (#29568).
    pub unretried: bool,
    /// Whether it is final but for a size it can name ([`EngineError::is_size_unsearched`]).
    pub size_unsearched: bool,
}
impl From<serde_json::Error> for EngineError {
    fn from(e: serde_json::Error) -> Self {
        EngineError::Other(e.to_string())
    }
}

impl From<solidcraft_io::IoError> for EngineError {
    fn from(e: solidcraft_io::IoError) -> Self {
        EngineError::Other(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, EngineError>;

pub use failure_codes::failure_code_of;

/// Why [`Session::drawn`] gives no design for a drawing's source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Undrawn {
    /// The drawing has no source of that id.
    NoSource,
    /// The source is another design's file, which a drawing can't read yet.
    Linked,
}

impl std::fmt::Display for Undrawn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Undrawn::NoSource => f.write_str("the drawing has no such source"),
            Undrawn::Linked => f.write_str("not supported yet: reading a linked design (#3890)"),
        }
    }
}

/// What a click on the model picks while no dialog or tool takes the pick: the window's selection
/// mode (#4255, `select.mode`). The selection filter narrows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PickMode {
    /// Faces, edges and vertices.
    #[default]
    Faces,
    /// The body of the face clicked.
    Bodies,
    /// The feature that made the face clicked.
    Features,
    /// The innermost placement holding the body clicked.
    Parts,
    /// The top-level placement holding the body clicked.
    Components,
    /// Sketch curves, points and profiles only.
    Sketch,
}

impl PickMode {
    pub const ALL: [PickMode; 6] = [PickMode::Faces, PickMode::Bodies, PickMode::Features, PickMode::Parts, PickMode::Components, PickMode::Sketch];

    /// A click on a face picks a whole object (its body, feature or placement).
    pub fn whole(self) -> bool {
        matches!(self, PickMode::Bodies | PickMode::Features | PickMode::Parts | PickMode::Components)
    }
}

/// Something selected in the model. It reads through [`Sel`]'s own `Deserialize`, which takes a
/// sketch point's `sketch` (`remote = "Self"` keeps the derived reading and writing for it).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", remote = "Self")]
pub enum Sel {
    /// An exact placement, including its containing occurrence placements.
    Occurrence {
        path: Vec<u64>,
    },
    Body {
        name: String,
    },
    /// A named origin made by joint.origin, distinct from a joint with the same name.
    JointOrigin {
        name: String,
    },
    /// An edge, identified by a point on it.
    Edge {
        body: String,
        index: usize,
        point: Vec3,
    },
    Face {
        body: String,
        index: usize,
        point: Vec3,
    },
    Feature {
        id: u64,
    },
    /// A selectable object of the drawing open.
    Drawing {
        #[serde(with = "solidcraft_doc::ids")]
        drawing: u64,
        #[serde(with = "solidcraft_doc::ids")]
        object: u64,
    },
    /// A sketch curve or point (by id) of the active sketch. A curve picked into a dialog also
    /// names its `sketch`: curve ids repeat from one sketch to the next (#3726).
    SketchCurve {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sketch: Option<u64>,
    },
    /// A sketch point by id: of the active sketch, or of the sketch `<sketch id>:<point id>`
    /// names. An item read with a `sketch` has it written into its id that way.
    SketchPoint {
        id: String,
    },
    /// A point of a component sketch, picked on another copy of its part than the one the sketch
    /// is edited at: the copy's placement (occurrence ids from the root), as a joint's origin
    /// takes it.
    PlacedSketchPoint {
        sketch: u64,
        id: String,
        path: Vec<u64>,
    },
    /// The associative midpoint of a line in the active sketch. Selection alone creates no geometry.
    SketchMidpoint {
        id: String,
    },
    /// Geometry of a different sketch, retained for projection preselection.
    ExternalSketchCurve {
        sketch: u64,
        id: String,
    },
    ExternalSketchPoint {
        sketch: u64,
        id: String,
    },
    /// A constraint or dimension (by id) of the active sketch.
    SketchConstraint {
        id: String,
    },
    /// A pattern (by id) of the active sketch, picked from its row when it has no copies to
    /// select (a count of 1). Deleting it removes the pattern, never its sources (#12081).
    SketchPattern {
        id: String,
    },
    /// A closed profile of a sketch (by index).
    Profile {
        sketch: u64,
        index: usize,
    },
    /// An origin plane (XY, XZ, YZ) or a construction plane (by feature name). A pick of a
    /// construction plane also carries its `feature` id, which a command uses in place of the
    /// name: two features can share a name (#28984).
    Plane {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        feature: Option<u64>,
    },
    /// A construction point, by feature name, and by `feature` id when it was picked (#28984).
    ConstructionPoint {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        feature: Option<u64>,
    },
    /// An origin axis (X, Y, Z) or a construction axis (by feature name). A pick of a
    /// construction axis also carries its `feature` id (#28984).
    Axis {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        feature: Option<u64>,
    },
    /// A body vertex at a point.
    Vertex {
        body: String,
        point: Vec3,
    },
    /// A sampled point of an imported point cloud (#8933).
    PointCloudPoint {
        cloud: solidcraft_doc::ids::ObjectId,
        index: usize,
        point: Vec3,
    },
    /// The cut face of a body that a Section Analysis shows at `point`, in the section's plane of
    /// that id (#6620): no face of the body, and gone with its cut ([`cut_face`]).
    CutFace {
        body: String,
        plane: u64,
        point: Vec3,
    },
    /// An edge around such a cut face, by a point on it.
    CutEdge {
        body: String,
        plane: u64,
        point: Vec3,
    },
    /// A corner of such a cut face, at `point`.
    CutVertex {
        body: String,
        plane: u64,
        point: Vec3,
    },
}

impl Sel {
    /// What a command is given for a plane, axis or construction point pick: the feature's id
    /// written as text when the pick carries one, which finds that feature even where another
    /// shares its name, else the name (an origin plane or axis, or a selection typed by name)
    /// (#28984).
    pub fn pick_key(name: &str, feature: Option<u64>) -> String {
        feature.map_or_else(|| name.to_string(), |id| id.to_string())
    }

    /// [`Sel::pick_key`] of a plane, axis or construction point pick; `None` for anything else.
    pub fn construction_key(&self) -> Option<String> {
        match self {
            Sel::Plane { name, feature } | Sel::Axis { name, feature } | Sel::ConstructionPoint { name, feature } => {
                Some(Sel::pick_key(name, *feature))
            }
            _ => None,
        }
    }

    /// The body this item names, when it names one: the body itself, or the body a face, edge
    /// or vertex belongs to. Session state that names a body has to follow its renames (#9737).
    pub(crate) fn body_name(&self) -> Option<&str> {
        match self {
            Sel::Body { name } => Some(name),
            Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } if !body.is_empty() => Some(body),
            Sel::CutFace { body, .. } | Sel::CutEdge { body, .. } | Sel::CutVertex { body, .. } => Some(body),
            _ => None,
        }
    }

    /// What a Section Analysis cuts, for a cut face, an edge or a corner of one: the body, the
    /// section's plane by its id, and the picked point.
    pub fn cut(&self) -> Option<(&str, u64, Vec3)> {
        match self {
            Sel::CutFace { body, plane, point } | Sel::CutEdge { body, plane, point } | Sel::CutVertex { body, plane, point } => {
                Some((body, *plane, *point))
            }
            _ => None,
        }
    }

    /// The sketch and the point's own id a sketch point id `<sketch id>:<point id>` names.
    pub fn point_sketch(id: &str) -> Option<(u64, &str)> {
        id.split_once(':').and_then(|(sketch, point)| Some((sketch.parse::<u64>().ok()?, point)))
    }

    /// A point of the sketch being edited named with that sketch (`<sketch id>:<point id>`), as
    /// the commands that edit the sketch name its points: by the point's own id. Only a point the
    /// sketch has: any other keeps the sketch it names, so no other sketch's point stands in.
    pub(crate) fn in_edited_sketch(self, s: &Session) -> Sel {
        let has = |sketch: u64, point: &str| {
            let edited = if s.active_sketch == Some(sketch) {
                s.doc.sketch(sketch).ok()
            } else {
                s.active_sheet_sketch.as_ref().filter(|entry| entry.sketch == sketch).and_then(|entry| {
                    s.doc.drawings.iter().find(|drawing| drawing.id == entry.drawing)?.sheet_sketch(sketch).map(|record| &record.sketch)
                })
            };
            edited.is_some_and(|sk| sk.point_index(point).is_some())
        };
        match self {
            Sel::SketchPoint { id } => {
                let own = Sel::point_sketch(&id).filter(|(sketch, point)| has(*sketch, point)).map(|(_, point)| point.to_string());
                Sel::SketchPoint { id: own.unwrap_or(id) }
            }
            other => other,
        }
    }
}

/// A sketch point read with the sketch it is in (`{"type": "sketch_point", "sketch": 62, "id":
/// "corner1"}`) is that sketch's point: `sketch` goes into its id as `<sketch id>:<point id>`,
/// which every reader of a sketch point takes as a point of that sketch, so a point of the same
/// id in another sketch is never taken for it. An id that already names its sketch is kept, one
/// that names another is refused. Without `sketch` (or with `null`) an item reads as it always did.
impl<'de> Deserialize<'de> for Sel {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error as _;
        let mut v = Value::deserialize(d)?;
        if v.get("type").and_then(Value::as_str) == Some("sketch_point") {
            let sketch = match v.get("sketch") {
                None | Some(Value::Null) => None,
                Some(k) => Some(k.as_u64().ok_or_else(|| D::Error::custom("`sketch` must be a sketch id"))?),
            };
            if let (Some(sketch), Some(Value::String(id))) = (sketch, v.get_mut("id")) {
                match Sel::point_sketch(id) {
                    Some((named, _)) if named == sketch => {}
                    Some(_) => return Err(D::Error::custom(format!("`sketch` {sketch} and id `{id}` name different sketches"))),
                    None => *id = format!("{sketch}:{id}"),
                }
            }
        }
        Sel::deserialize(v).map_err(D::Error::custom)
    }
}

impl Serialize for Sel {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        Sel::serialize(self, s)
    }
}

/// Whether the document differs from the one its file holds, as last worked out for this pair
/// of documents at this revision. The window asks every frame for every tab (the tab strip, the
/// autosave), and a large design compared field by field cost more than the rest of an idle
/// frame. Holding both documents keeps their contents fixed and their addresses unused by
/// another document while the answer stands: shared, a document can't be edited in place (an
/// edit copies it to a new address), and [`Session::doc_mut`] lets the answer go first so an
/// edit stays in place.
struct DirtyAnswer {
    revision: u64,
    doc: Arc<Document>,
    saved: Arc<Document>,
    differs: bool,
}

/// A body rename between two designs (see `Session::body_renames`).
#[derive(Clone)]
struct BodyRename {
    before: std::sync::Weak<Document>,
    after: std::sync::Weak<Document>,
    old: String,
    new: String,
    names_only: bool,
}

/// A rename that kept the evaluated geometry and placement of a single body.
#[derive(Clone)]
pub struct BodyNameChange {
    before_doc: Weak<Document>,
    after_doc: Weak<Document>,
    before_model: Weak<solidcraft_doc::ModelState>,
    after_model: Weak<solidcraft_doc::ModelState>,
    world: Option<(Weak<solidcraft_doc::ModelState>, Weak<solidcraft_doc::ModelState>)>,
    pub old: String,
    pub new: String,
    pub component: u64,
    pub feature: u64,
    /// Old and new display names for the placements of the renamed body.
    pub placed_names: std::collections::BTreeMap<String, String>,
}

impl BodyNameChange {
    /// Was this cache made from the document and model just before the rename?
    pub fn follows(&self, doc: &Weak<Document>, model: &Weak<solidcraft_doc::ModelState>) -> bool {
        self.before_doc.ptr_eq(doc) && self.before_model.ptr_eq(model)
    }

    /// The inputs a scene drew before the rename, if it draws the updated world now.
    pub fn previous_scene_inputs(&self, world: &Arc<solidcraft_doc::ModelState>) -> Option<(Arc<Document>, Weak<solidcraft_doc::ModelState>)> {
        let (before, after) = self.world.as_ref()?;
        (after.as_ptr() == Arc::as_ptr(world)).then_some((self.before_doc.upgrade()?, before.clone()))
    }
}

/// Minimal per-feature evaluation metadata retained in [`CopiedModel`] for pasting components
/// into another design.
#[derive(Clone, Debug)]
pub struct CopiedFeatureResult {
    pub skipped: bool,
    pub has_error: bool,
    /// Body names created by this feature in the source design, apart from `kept_bodies`.
    pub created_bodies: Vec<String>,
    /// The material this cut kept of what it removed (`Feature::keep_removed`), by name.
    pub kept_bodies: Vec<String>,
    /// The pieces this join split off its targets (`cmd::component_clone::split_off`). Each counts as made
    /// by the feature that made its target, so it is not in `created_bodies`.
    pub split_bodies: Vec<(String, String)>,
    /// The single body changed by this feature on the full source model, if uniquely identified.
    pub edited_body: Option<String>,
    /// Slim state just after this feature, keeping only externally-transferred bodies needed when
    /// freezing transferred geometry into the copy.
    pub external_after: Option<Arc<solidcraft_doc::ModelState>>,
    /// Slim state just before this feature, keeping only externally-transferred bodies.
    pub external_before: Option<Arc<solidcraft_doc::ModelState>>,
}

/// Minimal evaluated snapshot of copied components for [`ForeignCopy`]: drops `Model::cache`
/// (`EvalCache`), `HeldReads`, `KeptSlot`, `rolled_results`, `primed`, `frame_bodies`, and every
/// unrelated feature result or body from the source design.
#[derive(Clone, Debug, Default)]
pub struct CopiedModel {
    /// Final bodies belonging to the copied components or created by their features.
    pub state: Option<Arc<solidcraft_doc::ModelState>>,
    /// Total final body count of the source design (for copy work-limit parity).
    pub source_body_count: usize,
    /// Per-feature results for features belonging to the copied component subgraphs.
    pub results: std::collections::BTreeMap<u64, CopiedFeatureResult>,
}

fn model_state_with_bodies(bodies: solidcraft_doc::BodyList) -> Arc<solidcraft_doc::ModelState> {
    let mut state = solidcraft_doc::ModelState::default();
    state.bodies = bodies;
    Arc::new(state)
}

impl CopiedModel {
    /// Final slim state of the copied components (empty when no bodies were copied).
    pub fn state(&self) -> Arc<solidcraft_doc::ModelState> {
        self.state.clone().unwrap_or_default()
    }

    /// Whether this snapshot holds no copied component state or feature results.
    pub fn is_empty(&self) -> bool {
        self.state.is_none() && self.results.is_empty()
    }

    fn filter_bodies(state: &solidcraft_doc::ModelState, names: &std::collections::BTreeSet<String>) -> Option<Arc<solidcraft_doc::ModelState>> {
        if names.is_empty() {
            return None;
        }
        let bodies = state.bodies.only(|b| names.contains(&b.name));
        if bodies.is_empty() {
            return None;
        }
        Some(model_state_with_bodies(bodies))
    }

    pub(crate) fn of(session: &Session, placed: &[(u64, u64, solidcraft_doc::Mat)]) -> CopiedModel {
        use std::collections::{BTreeMap, BTreeSet, HashMap};
        if placed.is_empty() {
            return CopiedModel::default();
        }
        let mut selected_all: BTreeSet<u64> = BTreeSet::new();
        let mut selected_sets: Vec<BTreeSet<u64>> = Vec::with_capacity(placed.len());
        for (component, _, _) in placed {
            if let Ok(defs) = cmd::component_clone::graph(&session.doc, *component) {
                let set: BTreeSet<u64> = defs.into_iter().collect();
                selected_all.extend(&set);
                selected_sets.push(set);
            }
        }
        let feature_components: HashMap<u64, u64> = session.doc.features.iter().map(|f| (f.id, f.component)).collect();
        let body_comp = |b: &solidcraft_doc::ModelBody| session.doc.model_body_component_with(b, |id| feature_components.get(&id).copied());
        let owned_all: BTreeSet<u64> = session.doc.features.iter().filter(|f| selected_all.contains(&f.component)).map(|f| f.id).collect();
        let full_state = session.model.state();
        let source_body_count = full_state.bodies.len();
        let slim_bodies = full_state.bodies.only(|b| selected_all.contains(&body_comp(b)) || owned_all.contains(&b.feature));
        let mut external_body_names: BTreeSet<String> = BTreeSet::new();
        for selected_i in &selected_sets {
            let owned_i: BTreeSet<u64> = session.doc.features.iter().filter(|f| selected_i.contains(&f.component)).map(|f| f.id).collect();
            for body in &slim_bodies {
                if selected_i.contains(&body_comp(body)) && !owned_i.contains(&body.feature) {
                    external_body_names.insert(body.name.clone());
                }
            }
            for f in &session.doc.features {
                if !f.suppressed
                    && let solidcraft_doc::FeatureKind::BodyTransfer { bodies, from, to, .. } = &f.kind
                    && !selected_i.contains(from)
                    && selected_i.contains(to)
                {
                    for name in bodies {
                        external_body_names.insert(name.as_ref().to_string());
                    }
                }
            }
        }
        let mut external_feature_bodies: BTreeMap<u64, BTreeSet<String>> = BTreeMap::new();
        for f in &session.doc.features {
            if let Some(r) = session.model.result(f.id)
                && !r.skipped
                && r.error.is_none()
            {
                let before = session.model.state_before(f.id);
                if Arc::ptr_eq(&before, &r.state) {
                    continue;
                }
                let before_by_name = before.bodies_by_name();
                let after_by_name = r.state.bodies_by_name();
                let mut changed = BTreeSet::new();
                for b_after in &r.state.bodies {
                    let comp = body_comp(b_after);
                    if !selected_all.contains(&comp) || !selected_sets.iter().any(|s| s.contains(&comp) && !s.contains(&f.component)) {
                        continue;
                    }
                    let b_before = before_by_name.get(b_after.name.as_str()).copied();
                    if b_before.is_none_or(|prev| !prev.body.same(&b_after.body) || body_comp(prev) != comp) {
                        changed.insert(b_after.name.clone());
                    }
                }
                for b_before in &before.bodies {
                    let comp = body_comp(b_before);
                    if !selected_all.contains(&comp) {
                        continue;
                    }
                    let after_comp = after_by_name.get(b_before.name.as_str()).map(|b| body_comp(b));
                    if selected_sets.iter().any(|s| s.contains(&comp) && !s.contains(&f.component) && after_comp.is_none_or(|ac| !s.contains(&ac))) {
                        changed.insert(b_before.name.clone());
                    }
                }
                if !changed.is_empty() {
                    external_body_names.extend(changed.iter().cloned());
                    if !owned_all.contains(&f.id) {
                        external_feature_bodies.insert(f.id, changed);
                    }
                }
            }
        }
        let mut external_dep_ids: BTreeSet<u64> = BTreeSet::new();
        let mut frontier: Vec<u64> = external_feature_bodies.keys().copied().collect();
        for _ in 0..16 {
            let mut next = Vec::new();
            for id in frontier {
                let Some(f) = session.doc.feature(id) else { continue };
                let mut refs = f.kind.referenced_features();
                if let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &f.kind {
                    for link in &sketch.links {
                        for pin in &link.sketch_placements {
                            refs.push(pin.sketch);
                        }
                    }
                }
                for dep_id in refs {
                    if !owned_all.contains(&dep_id)
                        && !external_feature_bodies.contains_key(&dep_id)
                        && let Some(dep) = session.doc.feature(dep_id)
                        && matches!(
                            dep.kind,
                            solidcraft_doc::FeatureKind::Sketch { .. }
                                | solidcraft_doc::FeatureKind::ConstructionPlane { .. }
                                | solidcraft_doc::FeatureKind::ConstructionAxis { .. }
                                | solidcraft_doc::FeatureKind::ConstructionPoint { .. }
                        )
                        && external_dep_ids.insert(dep_id)
                    {
                        next.push(dep_id);
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        let mut results: BTreeMap<u64, CopiedFeatureResult> = BTreeMap::new();
        for f in &session.doc.features {
            if let Some(r) = session.model.result(f.id) {
                if owned_all.contains(&f.id) {
                    let made = |kept: bool| -> Vec<String> {
                        r.state.bodies.iter().filter(|b| b.feature == f.id && b.kept_removed == kept).map(|b| b.name.clone()).collect()
                    };
                    let (created_bodies, kept_bodies) = (made(false), made(true));
                    let edited_body = cmd::component_clone::edited_body_live(&session.model, f.id);
                    let external_after = Self::filter_bodies(&r.state, &external_body_names);
                    let external_before = if external_body_names.is_empty() {
                        None
                    } else {
                        Self::filter_bodies(&session.model.state_before(f.id), &external_body_names)
                    };
                    results.insert(
                        f.id,
                        CopiedFeatureResult {
                            skipped: r.skipped,
                            has_error: r.error.is_some(),
                            created_bodies,
                            kept_bodies,
                            split_bodies: cmd::component_clone::split_off(&r.state, f.id),
                            edited_body,
                            external_after,
                            external_before,
                        },
                    );
                } else if let Some(changed) = external_feature_bodies.get(&f.id) {
                    let mut keep_bodies = changed.clone();
                    let before = session.model.state_before(f.id);
                    for name in f.kind.input_bodies().into_iter().chain(solidcraft_doc::feature_face_anchor_bodies(f)) {
                        if before.body(&name).is_some_and(|b| selected_all.contains(&body_comp(b))) {
                            keep_bodies.insert(name);
                        }
                    }
                    let external_after = Self::filter_bodies(&r.state, &keep_bodies);
                    let external_before = Self::filter_bodies(&before, &keep_bodies);
                    results.insert(
                        f.id,
                        CopiedFeatureResult {
                            skipped: false,
                            has_error: false,
                            created_bodies: Vec::new(),
                            kept_bodies: Vec::new(),
                            split_bodies: Vec::new(),
                            edited_body: None,
                            external_after,
                            external_before,
                        },
                    );
                } else if external_dep_ids.contains(&f.id) {
                    let mut dep_bodies: BTreeSet<String> = solidcraft_doc::feature_face_anchor_bodies(f).into_iter().collect();
                    dep_bodies.extend(f.kind.input_bodies());
                    if let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &f.kind {
                        for link in &sketch.links {
                            for b in link.source.bodies() {
                                dep_bodies.insert(b.to_string());
                            }
                        }
                        for constraint in &sketch.wire_constraints {
                            if let Some(solidcraft_sketch::PlaneOf::Model(plane)) = constraint.kind.plane() {
                                for b in plane.source.bodies() {
                                    dep_bodies.insert(b.to_string());
                                }
                            }
                        }
                    }
                    if !dep_bodies.is_empty() {
                        dep_bodies.extend(external_body_names.iter().cloned());
                    }
                    let external_before =
                        if dep_bodies.is_empty() { None } else { Self::filter_bodies(&session.model.state_before(f.id), &dep_bodies) };
                    results.insert(
                        f.id,
                        CopiedFeatureResult {
                            skipped: r.skipped,
                            has_error: r.error.is_some(),
                            created_bodies: Vec::new(),
                            kept_bodies: Vec::new(),
                            split_bodies: Vec::new(),
                            edited_body: None,
                            external_after: None,
                            external_before,
                        },
                    );
                }
            }
        }
        let state = if slim_bodies.is_empty() { None } else { Some(model_state_with_bodies(slim_bodies)) };
        CopiedModel { state, source_body_count, results }
    }
}

/// What the copied bodies `names` of `session` are made of and look like, in a design holding
/// nothing else: each one's material (a material the design defines with its definition), the mass it
/// is given (`body.mass`) and its look, its own or else its component's. A pasted body is made of,
/// weighs and looks like that.
fn copied_body_properties(session: &Session, names: &[String]) -> Document {
    let mut doc = Document::new(&session.doc.name);
    let state = session.model.state();
    for name in names {
        if let Some(style) = session.doc.body_visual_styles.get(name) {
            doc.body_visual_styles.insert(name.clone(), *style);
        }
        if let Some(material) = session.doc.resolved_body_material(name) {
            if let Some(defined) = session.doc.user_material(material)
                && !doc.user_materials.iter().any(|m| m.name == defined.name)
            {
                doc.user_materials.push(defined.clone());
                doc.set_material_contact(&defined.name, session.doc.material_contact(&defined.name));
            }
            doc.materials.insert(name.clone(), material.to_string());
        }
        if let Some(mass) = session.doc.body_mass(name) {
            doc.body_masses.insert(name.clone(), mass);
        }
        doc.take_built_in_contact(&session.doc, session.doc.resolved_body_material(name).unwrap_or(solidcraft_doc::DEFAULT_MATERIAL));
        let component = state.body(name).map(|body| session.doc.model_body_component(body)).filter(|c| *c != 0);
        let look = session.doc.appearances.bodies.get(name).or_else(|| component.and_then(|c| session.doc.appearances.components.get(&c)));
        if let Some(look) = look {
            doc.appearances.bodies.insert(name.clone(), look.clone());
        }
    }
    doc
}

/// Bodies, component placements or timeline features copied in one design, for pasting into another:
/// only the minimal copied bodies/features and component state needed on paste,
/// so the copy is what was copied without retaining the source tab's full `EvalCache` or unrelated
/// evaluated geometry.
#[derive(Clone, Debug)]
pub struct ForeignCopy {
    /// The design's name (it names what the paste adds).
    pub design: String,
    /// Timeline features, in their original order (`timeline.paste` with `from_design`).
    pub features: Vec<solidcraft_doc::Feature>,
    /// Copied bodies in world coordinates (only the copied bodies, never unrelated bodies).
    pub world: Arc<solidcraft_doc::ModelState>,
    /// The bodies copied, as its Browser names them (a body seen in another placement under the
    /// name it has there).
    pub bodies: Vec<String>,
    /// The name each of `bodies` has in its component (without the placement a body seen in
    /// another placement is named after): the name it pastes as.
    pub names: Vec<String>,
    /// The component placements copied, by path.
    pub placements: Vec<Vec<u64>>,
    /// Each of `placements`: the component placed, the occurrence and where it is in the world.
    pub placed: Vec<(u64, u64, solidcraft_doc::Mat)>,
    /// The design, its minimal copied model snapshot and its placements moved but not yet applied:
    /// what a pasted component's history or pasted sketch is copied from.
    pub doc: Arc<Document>,
    pub model: CopiedModel,
    pub pending_moves: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
}

impl ForeignCopy {
    /// What `session` copies when `bodies` and `placements` are copied in it now.
    pub fn of(session: &Session, bodies: Vec<String>, placements: Vec<Vec<u64>>) -> Result<ForeignCopy> {
        let names = if bodies.is_empty() {
            Vec::new()
        } else {
            let frames = session.placed_document().body_frames_with_source(&session.model.state());
            bodies.iter().map(|b| frames.iter().find(|f| f.0 == *b).map_or_else(|| b.clone(), |f| f.1.clone())).collect()
        };
        let placed: Vec<_> =
            placements.iter().filter_map(|p| session.occurrence_placement(p).ok()).map(|p| (p.component, p.occurrence, p.world)).collect();
        let world = if bodies.is_empty() {
            Arc::new(solidcraft_doc::ModelState::default())
        } else {
            let full = session.world_state()?;
            let mut copied_bodies = solidcraft_doc::BodyList::default();
            for seen in &bodies {
                if let Some(body) = full.bodies.as_slice().iter().find(|body| body.name == *seen)
                    && !copied_bodies.iter().any(|existing| existing.name == body.name)
                {
                    copied_bodies.push_shared(body.clone());
                }
            }
            model_state_with_bodies(copied_bodies)
        };
        let model = CopiedModel::of(session, &placed);
        let (doc, pending_moves) = if placed.is_empty() {
            (Arc::new(copied_body_properties(session, &names)), std::collections::BTreeMap::new())
        } else {
            (session.doc.clone(), session.pending_moves.clone())
        };
        Ok(ForeignCopy {
            design: session.doc.name.clone(),
            features: Vec::new(),
            world,
            bodies,
            names,
            placements,
            placed,
            doc,
            model,
            pending_moves,
        })
    }

    /// Timeline Copy's snapshot. No placed body geometry or evaluation cache is needed to paste sketches.
    pub fn of_features(session: &Session) -> ForeignCopy {
        ForeignCopy {
            design: session.doc.name.clone(),
            features: session.clipboard.clone(),
            world: Arc::new(solidcraft_doc::ModelState::default()),
            bodies: Vec::new(),
            names: Vec::new(),
            placements: Vec::new(),
            placed: Vec::new(),
            doc: session.doc.clone(),
            model: CopiedModel::default(),
            pending_moves: session.pending_moves.clone(),
        }
    }
}

/// A drawing-sketch editing entry. Its owner, a sheet or a view of the drawing, is never a model
/// feature id. Original geometry is only the cancel boundary; Session keeps the one undo history.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetSketchEdit {
    pub drawing: u64,
    pub owner: Owner,
    /// Stable host Sheet tile, independent of the drawing view the geometry belongs to.
    /// Headless sessions have no tile identity.
    pub view: Option<u64>,
    pub sketch: u64,
    pub(crate) original: Option<Arc<solidcraft_doc::drawing::SheetSketch>>,
}

impl SheetSketchEdit {
    /// The sheet displayed by the editing tile, including sketches owned by a drawing view.
    pub fn sheet(&self, document: &Document) -> Option<u64> {
        let drawing = document.drawing(self.drawing)?;
        match self.owner {
            Owner::Sheet(sheet) => drawing.sheets.iter().any(|record| record.id == sheet).then_some(sheet),
            Owner::View(view) => drawing.view(view).map(|record| record.sheet),
        }
    }

    /// Whether the sketch being edited is among `gone`, taken out of drawing `drawing`: a delete
    /// that would take it waits until it is finished or cancelled.
    pub(crate) fn goes_with(&self, drawing: u64, gone: &solidcraft_doc::drawing::OnSheet) -> bool {
        self.drawing == drawing && gone.sketches.binary_search(&self.sketch).is_ok()
    }
}

/// One pending occurrence move recorded before `component.capture_position`, preserving exact
/// chronological order and parameter expressions alongside `Session::pending_moves`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PendingMoveRecord {
    pub(crate) occurrence: u64,
    pub(crate) step: solidcraft_doc::CapturedOccurrenceMove,
    pub(crate) after: solidcraft_doc::Mat,
}

pub(crate) const MAX_PENDING_MOVE_RECORDS: usize = 4096;

pub(crate) fn normalize_joint_exprs(raw: &[Option<String>], dofs: usize) -> Vec<Option<String>> {
    let mut out: Vec<Option<String>> = raw.iter().take(dofs).cloned().collect();
    while out.last().is_some_and(Option::is_none) {
        out.pop();
    }
    out
}

/// What a run of per-frame commands holds still ([`Session::joint_value_hold`]): the named joint
/// values the model reads (joint id and value index), the design the first frame started from,
/// and whether that design was already unsettled.
#[derive(Debug)]
struct JointHold {
    values: std::collections::BTreeMap<(u64, usize), f64>,
    start: Arc<Document>,
    unsettled: bool,
    /// The history and the ids as the first frame found them, for a release that fails.
    undo_len: usize,
    ids: solidcraft_doc::ids::IdSource,
    design_revision: String,
    /// The values uncaptured joints go back to ([`Session::pending_joint_bases`]).
    pending_joint_bases: std::collections::BTreeMap<u64, (Vec<f64>, Vec<Option<String>>)>,
}

/// The component being worked in, and the placement path to it ([`Session::active_component`]).
pub(crate) type ActiveComponent = (u64, Option<Vec<u64>>);

/// A step that changed the component being worked in (making a component activates it): where it
/// went from and to. Undo goes back to `from` and Redo on to `to`, so history leaves the user in
/// the component the step was made in, not at the top of the design.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ActiveSwitch {
    pub(crate) from: ActiveComponent,
    pub(crate) to: ActiveComponent,
}

/// Which undo step a [`Snapshot`] is. Two steps can hold the same state (hiding a body, showing it
/// and hiding it again), and a full history keeps its length, so neither the contents nor the place
/// in the history tells one step from another.
///
/// A later step has a larger id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct StepId(u64);

impl StepId {
    pub(crate) fn next() -> StepId {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        StepId(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

/// One undo step.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub plugin_owner: Option<String>,
    /// Which step this is. A copy of the step keeps it, and so does the step after Undo and Redo.
    pub id: StepId,
    pub label: String,
    /// How many commands this one step takes back: 1, or more for a step that grouped several (an
    /// agent chat message's changes, Move/Copy).
    pub steps: usize,
    pub doc: Arc<Document>,
    pub active_sketch: Option<u64>,
    pub sketching_view: Option<u64>,
    /// Temporary editor position to finalize if its former view has since closed.
    pub sketch_restore_marker: Option<Option<usize>>,
    /// Where Cancel returns when history reopens the model sketch.
    pub(crate) sketch_entry: Option<SketchEntry>,
    /// Explicitly owned sheet edit, independent of the model sketch being edited.
    pub active_sheet_sketch: Option<Arc<SheetSketchEdit>>,
    pub pending_moves: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    /// Which of `pending_moves` an exploded view put there ([`Session::exploded`]).
    pub(crate) exploded: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    /// The view shown last ([`Session::exploded_view`]), so Undo and Redo name the view they bring back.
    pub(crate) exploded_view: Option<u64>,
    pub(crate) pending_move_records: Vec<PendingMoveRecord>,
    pub(crate) pending_joint_bases: std::collections::BTreeMap<u64, (Vec<f64>, Vec<Option<String>>)>,
    pub(crate) last_capture_state:
        Option<(std::collections::BTreeMap<u64, solidcraft_doc::Mat>, std::collections::BTreeMap<u64, solidcraft_doc::CapturedJoint>)>,
    /// What was hidden or shown then (`browser.visibility`). It is saved with the design, so
    /// hiding a body is undone and redone like any other change.
    pub visibility: Visibility,
    /// What Show/Hide All Bodies would show again then ([`Session::bodies_hidden_together`]).
    pub(crate) bodies_hidden_together: std::collections::BTreeSet<String>,
    /// The part of the design the step changed: a drawing (by id), or the model and the list of
    /// drawings (`None`). Undo and redo go through one part's steps (`edit.undo`).
    pub part: Option<u64>,
    /// A drawing's step: the bill of materials views whose saved item numbers it changed
    /// ([`solidcraft_doc::bom::renumbered_views`]). Item numbers are the design's, not the
    /// drawing's, so undo and redo put these views back with the drawing (#3874).
    pub numbers: Vec<(u64, solidcraft_doc::bom::View)>,
    /// The Section Analysis before a step that changed it (none: the step left it alone).
    pub section: Option<SectionState>,
    /// The component the step switched to, when it did: see [`ActiveSwitch`].
    pub(crate) active_switch: Option<ActiveSwitch>,
    /// The model's evaluation at this step, for the newest steps only
    /// ([`Session::trim_step_evaluations`]): taking the step offers it to the evaluation, so
    /// undoing an edit in the middle of a long timeline takes the results the features had
    /// instead of evaluating them again. Never anything but a shortcut: a feature whose inputs
    /// differ from the ones it had there is evaluated as usual.
    pub evaluated: Option<solidcraft_doc::KeptEvaluation>,
}

/// A session before a change made outside a command, which no undo step takes back
/// ([`Session::before_change`]).
pub(crate) struct BeforeChange {
    at: Snapshot,
    model: Model,
    joints_settled: Option<SettledJoints>,
    cam_tables_settled: Option<(Arc<Document>, std::sync::Weak<solidcraft_doc::ModelState>)>,
    joint_issues: Arc<JointIssues>,
    /// A joint value that never settled: of the design as it was, not of the change tried.
    joint_param_cycle: Option<String>,
    joint_unsettled_now: bool,
    browser_stamp: [u64; 7],
    /// The design's revision named the design as it was.
    token_current: bool,
}

impl Snapshot {
    /// The session as it is now, as a step of the model, under `label`: the one place a step is
    /// taken.
    pub fn of(s: &Session, label: &str) -> Snapshot {
        Snapshot {
            plugin_owner: None,
            id: StepId::next(),
            label: label.to_string(),
            steps: 1,
            doc: s.doc.clone(),
            active_sketch: s.active_sketch,
            sketching_view: s.sketching_view,
            sketch_restore_marker: s.sketch_restore_marker(),
            sketch_entry: s.sketch_entry.clone(),
            active_sheet_sketch: s.active_sheet_sketch.clone(),
            pending_moves: s.pending_moves.clone(),
            exploded: s.exploded.clone(),
            exploded_view: s.exploded_view,
            pending_move_records: s.pending_move_records.clone(),
            pending_joint_bases: s.pending_joint_bases.clone(),
            last_capture_state: s.last_capture_state.clone(),
            visibility: s.visibility.clone(),
            bodies_hidden_together: s.bodies_hidden_together.clone(),
            part: None,
            numbers: Vec::new(),
            section: None,
            active_switch: None,
            evaluated: None,
        }
    }

    /// Empty snapshot of `doc` (used by callers/tests that construct synthetic undo entries).
    pub fn with_doc(doc: Arc<Document>) -> Snapshot {
        Snapshot {
            plugin_owner: None,
            id: StepId::next(),
            label: String::new(),
            steps: 1,
            doc,
            active_sketch: None,
            sketching_view: None,
            sketch_restore_marker: None,
            sketch_entry: None,
            active_sheet_sketch: None,
            pending_moves: Default::default(),
            exploded: Default::default(),
            exploded_view: None,
            pending_move_records: Vec::new(),
            pending_joint_bases: Default::default(),
            last_capture_state: None,
            visibility: Default::default(),
            bodies_hidden_together: Default::default(),
            part: None,
            numbers: Vec::new(),
            section: None,
            active_switch: None,
            evaluated: None,
        }
    }

    /// The plugin that made every one of `steps`, for the step they become when they are merged:
    /// none when they had different makers, so that a plugin never owns a step of the user's.
    pub fn shared_owner(steps: &[Snapshot]) -> Option<String> {
        let (first, rest) = steps.split_first()?;
        rest.iter().all(|step| step.plugin_owner == first.plugin_owner).then(|| first.plugin_owner.clone()).flatten()
    }

    /// A copy of this step without its cached model evaluation, so long-lived checkpoints never
    /// retain evaluated body geometry.
    pub(crate) fn clone_without_evaluated(&self) -> Snapshot {
        Snapshot {
            plugin_owner: self.plugin_owner.clone(),
            id: self.id,
            label: self.label.clone(),
            steps: self.steps,
            doc: self.doc.clone(),
            active_sketch: self.active_sketch,
            sketching_view: self.sketching_view,
            sketch_restore_marker: self.sketch_restore_marker,
            sketch_entry: self.sketch_entry.clone(),
            active_sheet_sketch: self.active_sheet_sketch.clone(),
            pending_moves: self.pending_moves.clone(),
            exploded: self.exploded.clone(),
            exploded_view: self.exploded_view,
            pending_move_records: self.pending_move_records.clone(),
            pending_joint_bases: self.pending_joint_bases.clone(),
            last_capture_state: self.last_capture_state.clone(),
            visibility: self.visibility.clone(),
            bodies_hidden_together: self.bodies_hidden_together.clone(),
            part: self.part,
            numbers: self.numbers.clone(),
            section: self.section.clone(),
            active_switch: self.active_switch.clone(),
            evaluated: None,
        }
    }
}

/// A Section Analysis as an undo step keeps it. View state, never saved with the design.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SectionState {
    pub planes: Vec<SectionPlane>,
    pub hidden: Vec<SectionPlane>,
    pub hatch: bool,
    pub folder: Option<Vec<u64>>,
    /// Slice thickness by plane id ([`Session::section_slices`]).
    pub slices: std::collections::BTreeMap<u64, f64>,
    pub sources: std::collections::BTreeMap<u64, (u64, u64)>,
}

/// A joint drag's frame, drawn before the drag applies it (#6325): the transforms (in their
/// parents) its solve gave the occurrences it moved, which the world state places them by.
/// Running `joint.reach` on every pointer move evaluated, re-placed and redrew the whole design
/// and pushed an undo step each frame; the drag now solves on a copy of the design and shows the
/// result here, and its release applies the last frame as one `joint.reach`. It is no part of
/// the design, its history or a save, and stands only while the design is the one it was
/// worked out for: any change to the design leaves it out.
#[derive(Clone, Debug)]
pub struct DragPreview {
    /// The design the frame was worked out for.
    pub design: Arc<Document>,
    /// The occurrences the frame moved, and where it moved them (in their parents).
    pub moves: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
}

/// What `motion.play` with `preview` shows its steps over: the design, the world placed before
/// the first previewed step and the moves not captured then. Each previewed step is a
/// [`DragPreview`] frame over this world, so the view moves the parts on the GPU and places,
/// builds and uploads no body, as it does for a joint drag. It stands while the design and those
/// moves are unchanged; a `motion.play` without `preview` ends it.
#[derive(Clone, Debug)]
pub struct PlayPreview {
    pub design: Arc<Document>,
    pub world: Arc<solidcraft_doc::ModelState>,
    pub pending: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    /// The step shown turns parts of a flexible subassembly, shown by their poses
    /// (`Session::pending_poses`, set by the preview). The GPU moves only occurrences, so such a
    /// step is drawn from the placed world, as the Motion Study dialog draws it.
    pub poses: bool,
    /// The copy the last step shown left posed, for the next step to start from
    /// ([`cmd::motion_warm`]).
    pub warm: Option<WarmStart>,
}

/// What an edit stores so that the bodies a feature makes keep their names when one of them goes
/// ([`Session::name_marks`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct NameMarks {
    /// Features that counted their bodies, with one for each pick
    /// ([`Session::counted_with_a_body_per_pick`]).
    by_pick: Vec<u64>,
    /// `Feature::pieces_by_face` of each Unstitch of a whole body that doesn't say so yet.
    pieces: Vec<(u64, Vec<solidcraft_doc::PieceOfFace>)>,
}

impl NameMarks {
    fn is_empty(&self) -> bool {
        self.by_pick.is_empty() && self.pieces.is_empty()
    }

    /// The features they are of.
    fn features(&self) -> Vec<u64> {
        self.by_pick.iter().copied().chain(self.pieces.iter().map(|(id, _)| *id)).collect()
    }
}

/// Where the open sketch was entered (`sketch.create`, `sketch.edit`): the design before it and
/// the undo history then, so `sketch.cancel` can tell the entry still describes the history.
#[derive(Clone, Debug)]
pub(crate) struct SketchEntry {
    pub(crate) sketch: u64,
    pub(crate) doc: Arc<Document>,
    /// Features that worked at entry. Each new edit owns one set, shared with its snapshots and workers.
    pub(crate) working_features: Arc<std::collections::BTreeSet<u64>>,
    /// What could be stored then of the names of bodies ([`Session::name_marks`]).
    pub(crate) name_marks: Arc<NameMarks>,
    /// The features' warnings when Edit Sketch opened the sketch, by id, for Finish to say which
    /// changed. `None` for a sketch just created, which no feature uses yet.
    pub(crate) warned: Option<Arc<std::collections::HashMap<u64, Option<String>>>>,
    pub(crate) undo_len: usize,
    pub(crate) undo_top: Option<Arc<Document>>,
    /// Set for a sketch opened with Edit Sketch: how many redo steps there were then, so Undo can tell
    /// that nothing was done or undone in it since (#29572). None for a sketch just created.
    pub(crate) edit_redo_len: Option<usize>,
    /// A temporary editor rollback, restored by the engine even without a window.
    pub(crate) restore_marker: Option<Option<usize>>,
    /// The model then, for a sketch opened with such a rollback: while the sketch is open the features
    /// after it are not built, so what the edit split off (`carry_looks_to_late_pieces`) is told from this.
    pub(crate) model: Option<Arc<solidcraft_doc::ModelState>>,
    pub(crate) pending_moves: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    pub(crate) exploded: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    /// The view shown then ([`Session::exploded_view`]), so the step folded at Finish names it.
    pub(crate) exploded_view: Option<u64>,
    pub(crate) pending_move_records: Vec<PendingMoveRecord>,
    pub(crate) pending_joint_bases: std::collections::BTreeMap<u64, (Vec<f64>, Vec<Option<String>>)>,
    pub(crate) last_capture_state:
        Option<(std::collections::BTreeMap<u64, solidcraft_doc::Mat>, std::collections::BTreeMap<u64, solidcraft_doc::CapturedJoint>)>,
    pub(crate) visibility: Visibility,
    bodies_hidden_together: std::collections::BTreeSet<String>,
}

/// A copy of a session that evaluates commands ahead of it ([`Session::ahead`]), and the
/// checkpoint it goes back to when one of them fails, if any ([`Session::ahead_for_batch`]), and
/// whether it leaves a run of sketch moves to its last one ([`Ahead::with_moves_together`]), and
/// which steps leave the design to the next one where the caller says so
/// ([`Ahead::with_deferred_steps`]).
pub struct Ahead(Session, Option<u64>, bool, Option<Vec<bool>>);

impl Ahead {
    /// Set per-step edit-deferral flags matching `commands` (two edits defer only when their
    /// original positions in the batch plan are adjacent).
    pub fn with_deferred_steps(mut self, deferred: Vec<bool>) -> Self {
        self.3 = Some(deferred);
        self
    }
    /// What the evaluation computes, kept for the run that follows here whatever the evaluation
    /// cache drops meanwhile: hand it to [`solidcraft_doc::Model::keep`] for that run.
    pub fn kept(&self) -> Arc<solidcraft_doc::KeptResults> {
        self.0.model.kept().unwrap_or_default()
    }

    /// With `on`, a run of moves of sketch points is evaluated once, for a session that runs them
    /// so ([`batch_params::evaluate_together`]). Without it each move is evaluated, as a session
    /// that runs them one by one will need every design between them (#39688).
    pub fn with_moves_together(mut self, on: bool) -> Ahead {
        self.2 = on;
        self
    }

    /// Run `commands` (their results stay in the shared evaluation cache, and in [`Ahead::kept`]),
    /// then make the display meshes and plans of the bodies they end with, so the window draws,
    /// fits and picks without tessellating anything. What they evaluated comes back for
    /// [`Session::prime`], so running them for real evaluates nothing again: the shared cache
    /// drops results past its budget, and a large design's states are past it.
    pub fn evaluate(self, commands: &[(String, Value)]) -> Result<Evaluated> {
        self.evaluate_counting(commands, &std::sync::atomic::AtomicUsize::new(0))
    }

    /// [`Ahead::evaluate`], setting `step` to the number of the command running (from 1), so a
    /// front end can say how far a batch has got.
    pub fn evaluate_counting(self, commands: &[(String, Value)], step: &std::sync::atomic::AtomicUsize) -> Result<Evaluated> {
        self.evaluate_with_document(commands, step, true).map(|(_, evaluated)| evaluated)
    }

    /// [`Ahead::evaluate`], also giving the bodies the commands' cuts leave a closed cavity in
    /// ([`solidcraft_doc::Model::sealed_by_cut`]), for the window that makes them to say so (#35111).
    /// Asked of every feature the commands make, not only of the one a reply names: an Extrude of
    /// faces in several planes makes one for each plane and its reply names the last.
    pub fn evaluate_cut(self, commands: &[(String, Value)]) -> Result<(Evaluated, Vec<String>)> {
        let had: std::collections::HashSet<u64> = self.0.doc.features.iter().map(|f| f.id).collect();
        let (doc, evaluated, replies) = self.evaluate_replying(commands, &std::sync::atomic::AtomicUsize::new(0), true)?;
        let made = doc.features.iter().map(|f| f.id).filter(|id| !had.contains(id));
        let edited = replies.iter().filter_map(|r| r.get("feature").and_then(Value::as_u64)).filter(|id| had.contains(id));
        let sealed = evaluated.0.sealed_by_cut(&doc, made.chain(edited));
        Ok((evaluated, sealed))
    }

    /// [`Ahead::evaluate_counting`], also giving the document the commands end with: what the
    /// evaluation is of, for writing it down ([`browser_ahead`]). `display`: also work out the
    /// bodies' display meshes, as a window shows them next; the web app's worker sends the B-rep
    /// only, so it leaves them to the page.
    pub(crate) fn evaluate_with_document(
        self,
        commands: &[(String, Value)],
        step: &std::sync::atomic::AtomicUsize,
        display: bool,
    ) -> Result<(Arc<Document>, Evaluated)> {
        self.evaluate_replying(commands, step, display).map(|(doc, evaluated, _)| (doc, evaluated))
    }

    /// [`Ahead::evaluate_with_document`], also giving each command's reply.
    fn evaluate_replying(
        self,
        commands: &[(String, Value)],
        step: &std::sync::atomic::AtomicUsize,
        display: bool,
    ) -> Result<(Arc<Document>, Evaluated, Vec<Value>)> {
        let Ahead(mut copy, rollback, moves_together, deferred) = self;
        let stop = copy.stop.clone();
        stop.within(|| {
            let replies = match copy.run_in_place(commands, Some(step), moves_together, deferred.as_deref()) {
                Ok(replies) => replies,
                Err(e) => {
                    // A batch goes back to its checkpoint when a step fails: the copy too, so the
                    // design it goes back to is evaluated here and kept for that restore.
                    if let Some(id) = rollback
                        && !solidcraft_doc::progress::cancelled()
                    {
                        let _ = copy.restore_checkpoint(id);
                    }
                    return Err(e);
                }
            };
            // Stopped by its watcher: nothing it ends with will be shown.
            if display && !solidcraft_doc::progress::cancelled() {
                copy.world_state()?.warm_display();
            }
            Ok((copy.doc.clone(), Evaluated(copy.model), replies))
        })
    }

    /// Run `commands` one after another, each reply or error in turn (what they evaluate stays
    /// in the shared evaluation cache): the checks a front end makes before a command, such as
    /// what a delete takes with it (#2678), computed off its window thread.
    pub fn replies(mut self, commands: &[(String, Value)]) -> Vec<Result<Value>> {
        let stop = self.0.stop.clone();
        stop.within(|| commands.iter().map(|(id, params)| self.0.execute(id, params)).collect())
    }
}

/// The model a session copy evaluated ahead ([`Ahead::evaluate`]).
#[derive(Clone, Debug)]
pub struct Evaluated(solidcraft_doc::Model);

/// What some commands would make, evaluated on a scratch copy of a session
/// ([`Session::preview`]). The session itself is not changed.
#[derive(Clone, Debug)]
pub struct Preview {
    /// The model now.
    pub before: Arc<ModelState>,
    /// The model after the commands.
    pub after: Arc<ModelState>,
    /// Sketches shown after the commands, using the same visibility rule as Home/Fit.
    /// The models retain hidden sketches for geometry comparisons and editing previews.
    pub shown_sketches: std::collections::BTreeSet<u64>,
    /// What each command replied (as `execute` returns it).
    pub replies: Vec<Value>,
    /// The joints the commands posed, with their effective values now: the ones they drove and
    /// the ones they moved (a motion link's follower, a joint a closed loop moved). Their values
    /// are as the solver placed them, after motion links and limits, as `joint.inspect` and
    /// `joint.drive` give them. Empty when the commands posed no joint.
    pub joints: Vec<crate::schema::joints::ReachedJoint>,
    /// Routes resolved in the same solved pose as the parts, for a preview whose result has
    /// cable routes: a joint it posed, or a placement it moved without posing any joint.
    pub routes: Option<Vec<(String, Vec<Vec3>)>>,
    /// The document after the commands: for what a front end works out of a previewed feature
    /// (Frame Member's centrelines).
    pub doc: Arc<Document>,
    /// `doc` with its parts where `after` shows them ([`Session::placed_document`]).
    pub shown_doc: Arc<Document>,
    /// The evaluation of `doc`, which gives each feature's state before it (`Model::state_before`).
    pub model: Model,
}

impl Preview {
    /// Keep the model evaluated by this preview for OK. In a placed preview, this is the
    /// original model in its own frame, independent of the visible bodies in `after`.
    pub fn into_evaluated(self) -> Evaluated {
        Evaluated(self.model)
    }

    fn new(before: Arc<ModelState>, after: Arc<ModelState>, source: &Session, result: &Session, replies: Vec<Value>) -> Self {
        let shown_sketches = after.sketches.iter().filter(|sketch| view::sketch_shown(result, sketch.feature)).map(|sketch| sketch.feature).collect();
        let driven = replies.iter().filter_map(|reply| reply.get("joint").and_then(Value::as_u64));
        let joints = cmd::joints::posed_joints(&source.doc, &result.doc, driven);
        let routes = (!result.doc.cable_routes.is_empty()).then(|| result.shown_routes());
        let shown_doc = match result.placed_document() {
            std::borrow::Cow::Borrowed(_) => result.doc.clone(),
            std::borrow::Cow::Owned(doc) => Arc::new(doc),
        };
        Self { before, after, shown_sketches, replies, joints, routes, doc: result.doc.clone(), shown_doc, model: result.model.clone() }
    }

    fn visible_world(before: &Session, after: &Session, replies: Vec<Value>) -> Result<Self> {
        let visible = |session: &Session| -> Result<Arc<ModelState>> {
            let world = session.world_state()?;
            let mut shown = (*world).clone();
            shown.bodies.retain(|body| session.body_visible(&body.name));
            Ok(Arc::new(shown))
        };
        Ok(Self::new(visible(before)?, visible(after)?, before, after, replies))
    }
}

/// Prepared world geometry depends on design/model identity and placement context, not
/// selection or the view revision. Retained Arcs prevent pointer reuse after a design closes.
#[derive(Clone)]
struct WorldCache {
    doc: Arc<Document>,
    /// `doc` as its drawings have been edited since ([`Session::edit_drawing`]): a drawing places nothing, so
    /// this placed model is that design's too. Held weakly, and let go before the design changes again, so
    /// the next edit in the same command stays in place; `doc` stays, for a command that is taken back.
    drawn: std::sync::Weak<Document>,
    model: Arc<solidcraft_doc::ModelState>,
    pending_moves: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    pending_poses: Option<Vec<solidcraft_doc::joints::PlacedPose>>,
    drag_moves: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    active_component: u64,
    active_occurrence_path: Option<Vec<u64>>,
    /// The placed model, or why it could not be placed (kept too, so a model that cannot be
    /// placed is not placed again on every read).
    world: std::result::Result<Arc<solidcraft_doc::ModelState>, String>,
    /// The moved components' bodies as placed for `world`, reused by the next world state.
    placed: Arc<std::sync::Mutex<solidcraft_doc::PlacedBodies>>,
    /// Every placed body's world name, own name and frame for `world` ([`Session::body_frames`]),
    /// worked out when a command first maps a body name.
    frames: Arc<std::sync::OnceLock<BodyFrames>>,
}

/// Every placed body's world name, its component's own name for it, and its frame.
pub(crate) type BodyFrames = Arc<Vec<(String, String, solidcraft_doc::Mat)>>;

impl WorldCache {
    /// Whether this placed model is still the one `session` shows for `model`: the same design and
    /// model, by identity, with the same pending moves, pending poses and active placement.
    /// Whatever the placed model is made from has to be compared here, or a stale one is shown.
    fn matches(&self, session: &Session, model: &Arc<solidcraft_doc::ModelState>) -> bool {
        self.places(&session.doc) && Arc::ptr_eq(&self.model, model) && self.same_placement(session)
    }

    /// Whether `doc` is the design this placed model was made from, or that design with only drawings edited.
    fn places(&self, doc: &Arc<Document>) -> bool {
        // A weak handle keeps its allocation, so an address seen again is the same design.
        Arc::ptr_eq(&self.doc, doc) || self.drawn.as_ptr() == Arc::as_ptr(doc)
    }

    fn same_placement(&self, session: &Session) -> bool {
        self.pending_moves == session.pending_moves
            && self.pending_poses == session.pending_poses
            && &self.drag_moves == session.drag_moves()
            && self.active_component == session.active_component
            && self.active_occurrence_path == session.active_occurrence_path
    }
}

/// Source of [`Session::uid`].
static NEXT_UID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Commands evaluated in isolation, ready for an atomic handoff to their source session.
pub struct ComputedCommands {
    source: Session,
    computed: Session,
    steps: Vec<ComputedCommand>,
    editor_original: Option<Arc<Document>>,
    /// The design the commands start from: the source, for a feature editor with the History marker
    /// back where it was before the editor rolled to its feature.
    start: Snapshot,
    /// The editor's own document, which the steps the editor session recorded start from, and the
    /// mark they were all taken after ([`Session::copied_at`]).
    editor_rollback: Option<(Arc<Document>, StepId)>,
    /// How long the computed history was when [`Self::execute_step`] began the last step, which
    /// the next ones with its id fold into.
    step_undo: Option<usize>,
}

/// Output of evaluating a multi-step `engine.batch` off the window thread via
/// [`Session::compute_batch`].
pub struct ComputedBatch {
    pub prepared: ComputedCommands,
    pub failing_before: batch_failing::Before,
    pub results: Vec<Value>,
    pub timings: Vec<Value>,
    pub total_ms: f64,
    pub completed: usize,
    pub failed: Option<(usize, Option<String>, String)>,
}

struct ComputedCommand {
    id: String,
    params: Value,
    /// Each command run into this step, in order: its parameters and whether it changed anything.
    /// One the next ones with its id were folded into ([`ComputedCommands::execute_step`]) holds
    /// them all, and the recovery journal replays them all: a frame's parameters can say where to
    /// go from where the one before left the design (`joint.reach`'s `at`).
    runs: Vec<(Value, bool)>,
    before: Arc<Document>,
    after: Arc<Document>,
    changed: bool,
    reply: Value,
}

impl ComputedCommand {
    /// Run `id` on `computed` and note what it changed.
    fn run(computed: &mut Session, id: &str, params: &Value) -> Result<ComputedCommand> {
        let before = computed.doc.clone();
        let active_sketch = computed.active_sketch;
        let sketching_view = computed.sketching_view;
        let active_sheet_sketch = computed.active_sheet_sketch.clone();
        let open_drawing = computed.open_drawing;
        let pending_moves = computed.pending_moves.clone();
        let form_replay_before = computed.form_replay_revision();
        let pending_move_records = computed.pending_move_records.clone();
        let pending_joint_bases = computed.pending_joint_bases.clone();
        let reply = computed.execute(id, params)?;
        let changed = !Arc::ptr_eq(&before, &computed.doc)
            || active_sketch != computed.active_sketch
            || sketching_view != computed.sketching_view
            || active_sheet_sketch != computed.active_sheet_sketch
            || open_drawing != computed.open_drawing
            || pending_moves != computed.pending_moves
            || computed.form_replay_revision() != form_replay_before
            || pending_move_records != computed.pending_move_records
            || pending_joint_bases != computed.pending_joint_bases
            || id.starts_with("select.");
        Ok(ComputedCommand {
            id: id.to_string(),
            params: params.clone(),
            runs: vec![(params.clone(), changed)],
            before,
            after: computed.doc.clone(),
            changed,
            reply,
        })
    }
}

impl ComputedCommands {
    /// Run one more command on the computed copy, after the ones it holds: a gesture's next frame
    /// (a joint drag with contact sets on runs `joint.reach` on a copy at each pointer move). A
    /// command with the same id as the last one run here is folded into it: one step from the
    /// first one's start to this one's result, with this one's parameters and reply, and one undo
    /// step, the first one's, so a long gesture keeps one copy of the design in its history rather
    /// than one per frame; the recovery journal still gets every frame, as when each runs on the
    /// design. The source is not touched.
    pub fn execute_step(&mut self, id: &str, params: &Value) -> Result<Value> {
        let undo = self.computed.undo.len();
        let stop = self.computed.stop.clone();
        let step = stop.within(|| ComputedCommand::run(&mut self.computed, id, params))?;
        let reply = step.reply.clone();
        match (self.steps.last_mut(), self.step_undo) {
            (Some(last), Some(start)) if last.id == step.id => {
                // The first of these steps left its undo step already: this one's goes.
                if undo > start {
                    self.computed.undo.truncate(undo);
                }
                last.params = step.params;
                last.runs.extend(step.runs);
                last.changed |= step.changed;
                last.after = step.after;
                last.reply = step.reply;
            }
            _ => {
                self.step_undo = Some(undo);
                self.steps.push(step);
            }
        }
        Ok(reply)
    }

    /// Replies produced by the steps completed in this transaction, in order.
    pub fn replies(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.steps.iter().map(|step| (step.id.as_str(), &step.reply))
    }

    /// Run one more command on the computed copy, after the ones it holds, as a step and an undo step
    /// of its own. One that fails is not among them.
    pub fn execute_after(&mut self, id: &str, params: &Value) -> Result<()> {
        let stop = self.computed.stop.clone();
        let step = stop.within(|| ComputedCommand::run(&mut self.computed, id, params))?;
        self.step_undo = None;
        self.steps.push(step);
        Ok(())
    }

    /// The design as the computed commands leave it.
    pub fn computed_doc(&self) -> &Arc<Document> {
        &self.computed.doc
    }

    /// Read-only Forms feedback from this exact, still-unaccepted transaction.
    /// Displaying it does not change the source design or its recovery journal.
    pub fn form_preview(&self) -> Option<&forms_prototype::Form> {
        self.computed.forms_prototype.as_deref()
    }

    /// Exact logical seam IDs from this still-unaccepted Form Insert Loop.
    pub fn form_loop_seams(&self) -> Result<Vec<[usize; 2]>> {
        let [step] = self.steps.as_slice() else { return Err(EngineError::Other("expected one Form Insert Loop transaction".into())) };
        if step.id != "form.prototype.insert_loop" {
            return Err(EngineError::Other("expected a Form Insert Loop transaction".into()));
        }
        if let Some(seams) = step.reply.get("loop_seams") {
            return serde_json::from_value(seams.clone()).map_err(|error| EngineError::Other(error.to_string()));
        }
        let before = self.source.forms_prototype.as_ref().and_then(|form| form.hierarchy.as_ref());
        let after = self.computed.forms_prototype.as_ref().and_then(|form| form.hierarchy.as_ref());
        let (Some(before), Some(after)) = (before, after) else {
            return Err(EngineError::Other("Insert Loop lost its original or edited hierarchy".into()));
        };
        after.inserted_loop_edges(before).map_err(|error| EngineError::Other(error.to_string()))
    }

    /// Collapse all undo snapshots produced by this multi-command batch into one undo step
    /// restoring the state before the first command (including pending moves/joints), with the
    /// History marker where it was before a feature editor opened.
    pub fn coalesce_undo(&mut self, label: &str) {
        if self.computed.undo.is_empty() {
            return;
        }
        let part = self.computed.undo[0].part;
        // Every view a step of the batch renumbered, which its one step puts back.
        let mut numbers = Vec::new();
        for view in self.computed.undo.iter().flat_map(|step| &step.numbers) {
            if !numbers.contains(view) {
                numbers.push(*view);
            }
        }
        let steps = self.computed.undo.iter().map(|s| s.steps).sum::<usize>().max(1);
        self.computed.undo.truncate(1);
        if let Some(first) = self.computed.undo.first_mut() {
            *first = Snapshot { id: StepId::next(), label: label.to_string(), part, numbers, steps, ..self.start.clone() };
        }
    }

    /// Make these commands one undo step, named after the last of them: the first one's, which
    /// takes the design back to before them all. In an edit that is the whole design, where the
    /// source [`Self::coalesce_undo`] goes back to is rolled back to the edited feature.
    pub fn one_undo_step(&mut self) {
        let undo = &mut self.computed.undo;
        let steps = undo.iter().map(|step| step.steps).sum();
        let Some(label) = undo.last().map(|step| step.label.clone()) else { return };
        let owner = Snapshot::shared_owner(undo);
        undo.truncate(1);
        if let Some(first) = undo.first_mut() {
            first.plugin_owner = owner;
            (first.label, first.steps) = (label, steps);
        }
    }

    /// Whether accepting this undoes a step instead of adding one: a plugin's undo of its own.
    pub fn undoes_own_step(&self) -> bool {
        self.computed.plugin_state.pending_own_undo.is_some()
    }

    /// Whether the source design and authoring context still match this result.
    pub fn is_current(&self, session: &Session) -> bool {
        let source = &self.source;
        session.same_document_context(source)
            && session.checked_sketch_owner(self.computed.active_sketch, self.computed.sketching_view).is_ok()
            && session.checked_sheet_sketch_owner(&session.view_context, self.computed.active_sheet_sketch.as_deref(), &self.computed.doc).is_ok()
            && self.selection_is_current(session)
            && (!self.steps.iter().any(|step| {
                step.id.eq_ignore_ascii_case("plugin.run")
                    || step.id.split_once('.').is_some_and(|(package, _)| source.plugin_state.packages.contains_key(package))
            }) || (session.plugin_limits == source.plugin_limits
                && session.disabled_plugins == source.disabled_plugins
                && session.plugin_state.same_execution_context(&source.plugin_state)))
    }

    /// Whether the resulting document differs in content from its source.
    pub fn changes_document(&self) -> bool {
        self.source.doc != self.computed.doc
    }

    /// Show the prepared model in occurrence coordinates, with visibility applied, and return
    /// the replies from its evaluation.
    pub fn preview_visible_world(&self) -> Result<Preview> {
        Preview::visible_world(&self.source, &self.computed, self.steps.iter().map(|step| step.reply.clone()).collect())
    }

    /// Carry what is selected in `session` now through commands that selected nothing themselves:
    /// a pick made while they ran stays, unless they removed what it names, and is no reason to
    /// compute them again.
    pub fn keep_live_selection(&mut self, session: &Session) {
        let (source, computed) = (&mut self.source, &mut self.computed);
        if computed.selection_all_bodies != source.selection_all_bodies || computed.selection != computed.surviving_picks(&source.selection) {
            return;
        }
        computed.selection = computed.surviving_picks(&session.selection);
        computed.selection_all_bodies = session.selection_all_bodies;
        source.selection.clone_from(&session.selection);
        source.selection_all_bodies = session.selection_all_bodies;
    }

    /// Commands that select what they made whatever was selected before them (a paste): a pick made
    /// in `session` while they ran is no reason to compute them again.
    pub fn whatever_is_selected(&mut self, session: &Session) {
        self.source.selection.clone_from(&session.selection);
        self.source.selection_all_bodies = session.selection_all_bodies;
    }

    fn selection_is_current(&self, session: &Session) -> bool {
        if session.selection == self.source.selection && session.selection_all_bodies == self.source.selection_all_bodies {
            return true;
        }
        // A Model transaction keeps its captured picks when focus moves to the retained
        // Drawing. That receiver's new picks neither change the Model inputs nor belong to
        // the worker. Drawing/mixed transactions and same-receiver changes stay strict.
        (self.source.model_focus || self.source.open_drawing.is_none())
            && !session.model_focus
            && session.open_drawing.is_some()
            && self.steps.iter().all(|step| crate::find_command(&step.id).is_some_and(|spec| spec.part == cmd::Part::Model))
            && session.selection.iter().all(|item| match item {
                Sel::Drawing { drawing, object } if Some(*drawing) == session.open_drawing => {
                    session.doc.drawing(*drawing).is_some_and(|record| record.has_object(*object))
                }
                _ => false,
            })
    }

    /// Prepare display tessellation before returning the transaction to the window; a model that
    /// cannot be placed is the error.
    pub fn warm_meshes(&self, keep_going: impl Fn() -> bool + Sync) -> Result<()> {
        self.warm_display(solidcraft_doc::display_quality::DisplayQuality::Normal, keep_going)
    }

    /// Prepare both the reference picking mesh and the GPU plan/highlight mesh at the
    /// selected quality. Warming only the reference mesh leaves cold planning on the UI.
    pub fn warm_display(&self, quality: solidcraft_doc::display_quality::DisplayQuality, keep_going: impl Fn() -> bool + Sync) -> Result<()> {
        self.computed.world_state()?.warm_display_at(quality, keep_going);
        Ok(())
    }
}

/// A check an app that embeds the engine runs before every command ([`Session::set_command_check`]):
/// it is shown the command's id, its parameters and the session (read only), and returns `Ok` to
/// let the command run or `Err(reason)` to refuse it.
pub type CommandCheck = Arc<dyn Fn(&str, &Value, &Session) -> std::result::Result<(), String> + Send + Sync>;
/// Only redo owners relevant to a scratch's parent. Keys are fixed when the scratch
/// is made; they do not grow as unrelated drawings are edited or history is evicted.
type RedoWatch = std::collections::BTreeMap<Option<u64>, bool>;

/// An editing session on one design.
/// Starts an upload of a file (its name, its bytes) to EasyPrint and returns at once; the host
/// reports how it went and opens the answer itself. `Err`: it couldn't start.
pub type EasyPrintUpload = Arc<dyn Fn(&str, Vec<u8>) -> std::result::Result<(), String> + Send + Sync>;

/// See [`Session::made_bodies`].
/// Per feature: the state read, the names of the bodies it made there, and apart from them the
/// names of the bodies of material its cut kept (#29393), which are stored in their own list.
type MadeBodies = std::collections::HashMap<u64, (std::sync::Weak<ModelState>, Vec<String>, Vec<String>)>;

/// What the joints' last solve after a change to the design said of the joints it could not apply
/// and of those in conflict, each joint's why by its id (#27039). The Browser and the History mark
/// these joints every frame from it, without solving again; a drag's, a drive's or a motion
/// study's solves leave it as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JointIssues {
    /// Joints the solve left out (an origin no longer found, an expression that failed).
    pub errors: std::collections::BTreeMap<u64, String>,
    /// Joints that disagree with where the others put their parts.
    pub conflicts: std::collections::BTreeMap<u64, String>,
}

impl JointIssues {
    /// What `solved` says of each joint, the first why of a joint it names twice.
    pub fn of(solved: &solidcraft_doc::joints::Solution) -> Self {
        let by_id = |list: &[(u64, String, String)]| {
            let mut out = std::collections::BTreeMap::new();
            for (id, _, why) in list {
                out.entry(*id).or_insert_with(|| why.clone());
            }
            out
        };
        Self { errors: by_id(&solved.errors), conflicts: by_id(&solved.conflicts) }
    }

    /// No joint in error or in conflict.
    pub fn is_empty(&self) -> bool {
        self.errors.is_empty() && self.conflicts.is_empty()
    }
}

/// Only an ordinary placement solve that changed nothing can provide a fixed point
/// for a free drag. A drive or reach may have held a value or used a different seed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DragProof {
    Unverified,
    Unchanged,
    /// Only a free occurrence moved. Recheck the document after evaluation and capture sync.
    Moved,
    /// The same move also wrote a Capture Position marker.
    Captured,
}

/// Whether `a` and `b` have the same occurrences in the same places in their parents.
fn same_placements(a: &Document, b: &Document) -> bool {
    a.occurrences.iter().map(|o| (o.id, o.transform)).eq(b.occurrences.iter().map(|o| (o.id, o.transform)))
}

#[derive(Clone)]
struct SettledJoints {
    doc: Arc<Document>,
    model: Weak<ModelState>,
    drag: DragProof,
}

/// Pre-key document and model snapshot retained across consecutive `motion.play` steps on a
/// model-keyed study so stepping backward restores parameters and configurations cleanly.
#[derive(Clone)]
pub(crate) struct StudyModelBaseline {
    pub(crate) study_id: u64,
    pub(crate) base_doc: Arc<Document>,
    pub(crate) base_model: solidcraft_doc::Model,
    /// The base carries occurrences a keyed study generated beyond its own parameters,
    /// merged in when a route-only edit kept this baseline: they are deliberately not in
    /// `base_model`, so a step with no keyed config or parameter settles the model before
    /// the baseline is captured, keeping the document the play ends with and the one it
    /// records the same.
    pub(crate) carries_generated: bool,
    pub(crate) after_doc: Arc<Document>,
}

pub struct Session {
    /// Active Forms draft. Idle sessions and their UI snapshots only reserve a pointer.
    pub forms_prototype: Option<Box<forms_prototype::Form>>,
    pub doc: Arc<Document>,
    pub model: Model,
    pub undo: Vec<Snapshot>,
    pub redo: Vec<Snapshot>,
    /// Scratch-only owner provenance, independent of the bounded undo vector.
    /// Ordinary sessions keep None; adoption never installs a child's watch map.
    redo_watch: Option<RedoWatch>,
    /// The feature whose constructor is running in a timeline.redefine trial.
    redefining: Option<u64>,
    /// A blend constructor running inside timeline.redefine only makes its feature: the trial
    /// builds the edited feature itself at its own place right after, so building the
    /// constructor's temporary copy too would build the same round twice.
    pub(crate) construct_only: bool,
    /// A new feature, or a feature edit, whose build fails is kept in the timeline in its failed
    /// state instead of being refused ([`Session::set_keep_failed_features`]).
    pub(crate) keep_failed_features: bool,
    /// Sketch feature being edited (sketch mode).
    pub active_sketch: Option<u64>,
    pub sketching_view: Option<u64>,
    /// Live host view identities; never restored from history or a worker snapshot.
    pub view_context: ViewContext,
    sketch_finish_events: std::collections::VecDeque<SketchFinishEvent>,
    /// The bill of materials views the running command numbered on purpose (a renumber, an item set):
    /// a drawing step's undo puts them back even when they had no numbers before
    /// ([`solidcraft_doc::bom::renumbered_views`]). Cleared as each outermost command starts.
    pub(crate) numbered_views: Vec<(u64, solidcraft_doc::bom::View)>,
    sketch_finish_sequence: u64,
    sketch_finish_pending: bool,
    /// The commands that leave the evaluation of their change to the next command that reads
    /// the model: a standard part's drawing commands while `parts.insert` or `parts.resize`
    /// builds it. None otherwise.
    pub(crate) leaves_evaluation: &'static [&'static str],
    /// The sketch a person entered from the UI (not a command): finishing it empty deletes it.
    sketch_by_person: Option<u64>,
    edit_source_sketch: Option<u64>,
    prepared_edit_source: Option<(String, SketchFinishEvent)>,
    edit_entry_depth: u32,
    /// Whether a command that edits the design is running, not one that brings a design back as it
    /// was (undo, redo, a checkpoint, Cancel), moves the timeline marker or opens one ([`Session::hold_sheet_sketches`]).
    editing: bool,
    /// What holds the sketches of an older design to their sheet metal bends, worked out while the
    /// model has them and written by the first edit ([`Session::hold_sheet_sketches`]).
    sheet_holds: solidcraft_doc::face_anchor::SheetHolds,
    edit_start_sequence: u64,
    prepared_edit_intent: Option<String>,
    /// Explicitly owned sheet edit, independent of the model sketch being edited.
    pub active_sheet_sketch: Option<Arc<SheetSketchEdit>>,
    /// The drawing open (by id): drawing commands change it. The model's commands work with it
    /// open too ([`cmd::Part`]); the views they leave out of date wait for the drawing's Update.
    pub open_drawing: Option<u64>,
    /// The design's drawings kept in a drawing file (`.scdwg`) of their own, by id, each with its
    /// file, whole: saving the design writes each there and leaves it out of the design's own file
    /// (`drawing.open_file`, `drawing.save_file`). Not part of the design: opening another forgets them.
    pub drawing_files: std::collections::BTreeMap<u64, String>,
    /// While a save runs: whether it saves to the design's own file ([`Session::saves_own_file`]),
    /// worked out once, so that every part of the save treats the drawing files the same.
    pub(crate) own_file_save: Option<bool>,
    /// Whether the last save went to another file than the design's own: what
    /// [`Session::adopt_save`] goes by.
    pub(crate) saved_to_another_file: bool,
    /// The extension an unsaved design's first Save offers: `scprt` for New Part, `scasm` for New
    /// Assembly, none (`.sc`) otherwise. Only a label for the file: the design is the same.
    pub save_extension: Option<&'static str>,
    /// The host shows the model (the app's Design and Render): undo, redo and the shared sketch
    /// tools take the model's part even with a drawing open or a sheet sketch entered in it, so
    /// each workspace works on its own part and none holds another. Off (the default), they take
    /// the open drawing's ([`Session::history_part`], [`Session::sheet_sketching`]).
    pub model_focus: bool,
    /// The design as it was when the open sketch was entered, for Cancel Sketch.
    pub(crate) sketch_entry: Option<SketchEntry>,
    /// Annotate or Assemble mode, while one is open (`cmd/mode.rs`).
    pub(crate) mode: Option<cmd::mode::Entry>,
    /// Sketch temporarily shown while editing a feature that consumes it. View state only.
    pub feature_edit_sketch: Option<u64>,
    pub selection: Vec<Sel>,
    /// Every shown body of the design is selected: "select all" in the body scope is a *scope*
    /// rather than a list of 56,100 names. [`Session::selected_items`] resolves it where an
    /// operation needs the bodies; code that only asks whether anything is selected reads
    /// [`Session::has_selection`]. Any explicit select replaces the scope.
    pub selection_all_bodies: bool,
    pub path: Option<String>,
    /// The file of the design this session is a scratch copy of ([`Session::scratch`]): the copy's
    /// own `path` stays `None` so nothing run on it saves over that file. Read by `doc.info`, Break Link and a
    /// drawing's file name field ([`Session::design_path`]); never saved, never adopted. `None` in a session that is not a copy.
    pub(crate) source_path: Option<String>,
    /// Where the drawing commands' object ids come from: one source for the session, kept across
    /// a file change, so a session seeded alike and run alike gives the same ids
    /// ([`Session::seed_ids`]). A failed command draws none.
    pub(crate) ids: solidcraft_doc::ids::IdSource,
    /// The highest the design's id counter (`Document::next_id`) has been after a finished
    /// command: every id below it was given out (#28014). Undo, redo, a rolled-back batch and a
    /// cancelled sketch put back an older design with its older counter; the next command that
    /// edits the design starts from here, so the design never gives an id twice. Kept outside
    /// the undo steps, as the revision counter is. A failed command and a preview on a scratch
    /// copy finish nothing in this session, so the ids they drew stay free.
    pub(crate) issued_ids: u64,
    /// Tells this document from every other one opened or started in this process: new for each
    /// `Session::new` (so for each New, Open and Recover), the same for the life of the document.
    /// Not saved.
    pub uid: u64,
    /// Which list `checkpoints` is, unlike every other design's ([`Session::checkpoint_list`]).
    checkpoint_list: u64,
    /// The file as it was opened or last saved, for detecting another writer's changes.
    pub disk: Option<solidcraft_io::design_lock::FileStamp>,
    /// Opened read-only (`doc.open {read_only}`, the "open elsewhere" notice): saving to its own
    /// file is refused; Save As to another file is how its changes are kept.
    pub read_only: bool,
    /// `read_only` is set only because the file was read-only on disk, not because the open asked
    /// for it: the design can be saved again once the file can ([`Session::recheck_read_only`]).
    pub read_only_on_disk: bool,
    /// The provenance records the open file carries; a signed save appends one to them.
    pub provenance_chain: Option<solidcraft_io::ProvenanceChain>,
    /// The last provenance verification of this design, when one was asked for.
    pub provenance: Option<solidcraft_io::ProvenanceReport>,
    /// Set only by the app's own Save, after the user chose the key in Preferences: a script,
    /// agent or control-channel caller cannot make the engine sign with a keyring key on its own.
    /// Not saved and not copied by [`Session::scratch`].
    pub signing_allowed: bool,
    /// The pictures the app's live plugin screens show now, for ray-traced renders
    /// ([`render_screens`]). Set by the app as it draws them; never saved. A scratch copy keeps them.
    pub screen_pictures: Arc<Vec<render_screens::ScreenPicture>>,
    /// Whether the design's name is one its user chose for it (`file.new {name}`) rather than
    /// one it borrowed — from a file's name, a sample's name, or a file that stored another
    /// design's name. A borrowed name follows Save As to the new file's name (#4907); a name
    /// the user chose is kept.
    pub user_named: bool,
    /// One-shot display-only notification during doc.open, before authoritative evaluation.
    /// Interactive loaders may show it provisionally; it never becomes model state.
    pub open_preview: Option<Box<dyn Fn(solidcraft_io::DesignPreview) + Send + Sync>>,
    /// One-shot during `doc.open` of a design whose file keeps a model cache another build
    /// computed ([`solidcraft_io::CacheStanding::Stale`]): it is given the design as that cache
    /// has it, a [`Session::provisional`] one, before this build evaluates the design. An
    /// interactive loader shows it until the evaluated design takes its place. So is a design of any
    /// build whose file left out states that take long to evaluate again (#41291).
    pub open_stale: Option<Box<dyn Fn(Session) + Send + Sync>>,
    /// Shows a model another build computed, while this build evaluates the design
    /// ([`Session::open_stale`]): view only. Commands that would change the design, save it or
    /// export from it are refused ([`PROVISIONAL_REFUSAL`]), so a body that build computed is
    /// never saved or exported as this build's. Not copied by [`Session::scratch`] into a
    /// session that is not provisional itself.
    pub provisional: bool,
    /// The rebuild of a design that opened as another build's saved model, running beside the
    /// window ([`Session::settle_recheck`]). Shared with its copies ([`Session::scratch`]), so a
    /// save on a copy waits for it.
    pub(crate) recheck: Option<Arc<cmd::open_saved_model::Recheck>>,
    /// The rebuilds a copy took, in order, for the session it is a copy of to take as well
    /// ([`Session::take_rebuilds_of`]).
    pub(crate) rebuilds_taken: Vec<Arc<cmd::open_saved_model::Recheck>>,
    /// What the features before each body kept as saved build, to tell an edit it ignores.
    kept_watch: cmd::kept_body::Watch,
    saved: Arc<Document>,
    /// Messages for the command line / log.
    pub log: Vec<String>,
    /// Increments on every document change (views use it to refresh).
    pub revision: u64,
    /// Revision increments caused only by what is shown ([`Session::refresh_display`]
    /// and [`Session::invalidate_view`]), including jumps when switching document tabs.
    /// Comparing both counters proves that every intervening increment left an editor's
    /// document and model untouched.
    visibility_revision: u64,
    /// [`Document::browser_stamp`] when the browser's groups and order were last checked.
    browser_stamp: [u64; 7],
    /// The open-session design identity for programs that follow it (`document.revision`).
    pub document_id: String,
    /// The current plugin revision, outside authored data and undo snapshots.
    design_revision: String,
    /// The immutable authored state named by `design_revision`. A weak association
    /// retains no snapshot or document contents. Mutation invalidates it through
    /// copy-on-write; automatic refresh, pinning and save-name changes may retarget
    /// an equivalent representation without allocating another revision.
    design_state: std::sync::Weak<Document>,
    /// The design as `document.revision` last saw it, and the revision it gave it.
    pub(crate) followed: Option<cmd::inspect::Followed>,
    /// Project a face's edges into a sketch created on it (the default; `sketch.auto_project`).
    pub auto_project: bool,
    /// Project, Intersect, Include 3D Geometry and the face edges projected into a new sketch
    /// make construction geometry rather than normal geometry (off by default; #13142). A
    /// preference, kept like `auto_project` when another design is opened or started.
    pub project_construction: bool,
    /// Host preferences; never saved in a design.
    pub disabled_plugins: std::collections::BTreeSet<String>,
    /// User resource ceilings; never loaded from or saved in a design.
    pub plugin_limits: plugin::HostLimits,
    /// Trusted package locations and folder grants, kept outside the design.
    pub plugin_state: plugin::AppState,
    /// Installed generator packages folder override; `None` reads `installed::dir()`.
    pub generators_dir: Option<std::path::PathBuf>,
    /// Trusted UI invocation context; never a command parameter or a saved preference.
    pub plugin_forms_interactive: bool,
    /// The library places this session reads from and what their scans found, shared with every copy
    /// of the session; never saved in a design. The app gives it the user's places.
    pub libraries: std::sync::Arc<io::library::Libraries>,
    /// The user's starred and recent library entries, shared like `libraries`; never saved in a
    /// design. The app gives it the user's picks (`library.entry.picks`).
    pub library_picks: std::sync::Arc<io::library::Picks>,
    /// How calls that break a command's parameter contract are treated (off by default). It
    /// belongs to the session, not the design, so it survives opening and starting designs.
    pub param_check: schema::ParamCheck,
    /// Overlaps declared intended (`inspect.interference` with `exclude_pairs: [[a, b, reason]]`):
    /// later checks call them intended and a step's delta leaves them out. Opening or starting a
    /// design forgets them.
    pub(crate) declared_overlaps: Vec<cmd::interference::DeclaredOverlap>,
    /// How the host uploads a model to EasyPrint (`file.open_in_easyprint`); `None`: it can't. It
    /// belongs to the session like `param_check`, so it survives opening and starting designs.
    pub easyprint_upload: Option<EasyPrintUpload>,
    /// Whether print faces (`body.print_face`) are saved with the design and kept when one is
    /// opened (#11512). On by default, so scripts and the command line keep them; the app sets it
    /// from its "Keep print faces" preference, which is off unless the user turns it on. Off: a
    /// save leaves them out of the file and an opened design starts without them. The user's,
    /// like `param_check`, so it survives opening and starting designs.
    pub keep_print_faces: bool,
    /// Whether undo and redo steps keep a [`solidcraft_doc::KeptEvaluation`] of the model
    /// before each edit (within [`solidcraft_doc::step_evaluation_bytes`]). On by default; batch
    /// CLI runs whose scripts contain no undo, redo or checkpoint commands turn it off so edits
    /// do not pin superseded states across evaluation.
    keep_step_evaluations: bool,
    /// The local appearance library the user keeps (the Appearance panel's, a
    /// `solidcraft-library` file): `appearance.assign` finds a look in it by name when the
    /// built-in library has none (#23643). The app sets it from its preference before each
    /// command; `None` in scripts and on the command line. The user's, like `keep_print_faces`.
    pub appearance_library: Option<String>,
    /// Whether a save keeps the bodies of linked designs in the design's file. On for a new
    /// design. Off: `file.save` writes each link without its bodies, and opening the file reads
    /// them from the linked design files again (#8170). The design's own choice, set by
    /// `file.save`'s `linked_bodies` and carried by its file
    /// ([`Document::linked_bodies_left_out`]), so it follows the design and not the user.
    pub linked_bodies: bool,
    /// After a live frame: its sketch, the document it left and the revision. Its links were
    /// brought up to date by that frame, so the gesture's next frame needn't project them again
    /// while nothing else has run (#3222).
    pub(crate) live_links: Option<(u64, Arc<Document>, u64)>,
    /// A live sketch edit (a drag) is open: a live frame changed the design, and neither
    /// `sketch.drag_end` nor another change to the design has come since. The features after the
    /// sketch are as last evaluated until then (#25965).
    pub(crate) live_drag: bool,
    /// The component new sketches and features go into (0 = the root).
    pub active_component: u64,
    /// The placement used when authoring shared component geometry.
    pub active_occurrence_path: Option<Vec<u64>>,
    /// Occurrence moves not captured yet (Capture Position keeps them, a recompute drops them).
    pub pending_moves: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    /// Chronological expression-preserving move records matching `pending_moves`.
    pub(crate) pending_move_records: Vec<PendingMoveRecord>,
    /// Pre-drive/reach baselines for non-rigid joints before any `CapturePosition` takes ownership.
    pub(crate) pending_joint_bases: std::collections::BTreeMap<u64, (Vec<f64>, Vec<Option<String>>)>,
    /// Last synced `CapturePosition` resolved state (`Model::resolved_occurrences/joints`), runtime only.
    pub(crate) last_capture_state:
        Option<(std::collections::BTreeMap<u64, solidcraft_doc::Mat>, std::collections::BTreeMap<u64, solidcraft_doc::CapturedJoint>)>,
    /// The placements the exploded view (`explode.show`) put in `pending_moves` to be shown:
    /// display only. An entry of `pending_moves` still equal to its one here is the exploded view's,
    /// not a move of the design's, so the placements the design reports and Capture Position
    /// keeps leave it out ([`Session::uncaptured_moves`]).
    pub exploded: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    /// The exploded view `explode.show` showed last, by id, kept when it is left: with `exploded`
    /// it tells apart views that move the same way ([`shown_exploded_view`], #26898).
    pub exploded_view: Option<u64>,
    /// The poses shown in place of the design's own (`Assembly::poses`) for the copies that
    /// flexible occurrences of linked subassemblies have of their parts: display only, as an
    /// entry of `pending_moves` is for an occurrence. Such a copy is no occurrence, so no move
    /// can show it. A dialog that previews a motion takes them from the copy of the design it
    /// solved on, and puts `None` back when it closes. `None` shows the design's own and costs
    /// nothing. Not saved, no undo step, and not handed to a [`Session::scratch`] copy, which
    /// solves and shows its own design.
    pub pending_poses: Option<Vec<solidcraft_doc::joints::PlacedPose>>,
    /// The design as a configuration row last put it or took it in (`config.activate`,
    /// `config.update_from_design`), with the session's document id: what
    /// `config.update_from_design` compares the design with to name the changes the table has no
    /// column for. The session's only, never saved.
    pub(crate) config_baseline: Option<(String, Arc<Document>)>,
    /// Pre-key baseline snapshot when `motion.play` steps across model-keyed studies, runtime only.
    pub(crate) study_model_baseline: Option<StudyModelBaseline>,
    /// The model each of the last two configuration rows left built, by row id
    /// (`config.activate`): going back to one offers its results to the evaluation
    /// ([`solidcraft_doc::Model::prime`]), which takes each whose feature has the same inputs,
    /// instead of computing what the cache has dropped meanwhile. The session's only, never saved.
    pub(crate) row_models: Vec<(u64, Model)>,
    /// What each configuration row's rebuild left wrong, by row id, from the last time the row
    /// was built (switched to, previewed, or `config.rebuild_all`; the active row's whenever the
    /// design matches it). A row is taken off only by building it without problems (#28994). The
    /// session's only, never saved.
    pub(crate) row_failures: std::collections::BTreeMap<u64, crate::schema::config::RowProblems>,
    /// The designs each configuration row's last build answers for, by row id: a row none of them
    /// matches is `unchecked` ([`Session::unchecked_rows`]). The session's only, never saved.
    pub(crate) row_checks: std::collections::BTreeMap<u64, cmd::config::RowCheck>,
    /// The sketches the last value edit left in their stored shape instead of refusing it, as
    /// `<name>: <why>`: a configuration switched to anyway (#28994). Empty after any other edit.
    pub(crate) kept_sketches: Vec<String>,
    /// A joint drag's frame, drawn before the drag applies it (#6325): see [`DragPreview`].
    pub drag_preview: Option<DragPreview>,
    /// The steps `motion.play` previews are shown over: see [`PlayPreview`].
    pub play_preview: Option<PlayPreview>,
    /// Stops the work computing off the window thread for this design, shared with its copies.
    stop: solidcraft_kernel::Stop,
    /// A copy of a design ([`Session::scratch`]), sharing its token.
    pub(crate) is_copy: bool,
    /// When a copy was made: every undo step with a larger id was taken since. A copy of an
    /// untouched copy keeps it. The design's own session doesn't use it.
    copied_at: StepId,
    /// The versions of the design parameter commands led through ([`ParameterEdits`]).
    parameter_edits: ParameterEdits,
    /// The provenance stamp a STEP export of this copy carries instead of its own: the design's,
    /// made before the copy was edited (#24613, a file with its threads modelled). `None`: the
    /// session's own stamp.
    pub(crate) stamp_as: Option<solidcraft_io::export_stamp::ExportStamp>,
    /// A design's refresh shows its results without waiting for the SMLib checks of its last
    /// features ([`Session::set_background_checks`]). Never a copy's.
    background_checks: bool,
    /// An insert or an open waits for SMLib's check of the parts it read and answers with what it found
    /// ([`Session::set_answers_import_checks`]). A design's own session does; a copy does not.
    answers_import_checks: bool,
    /// Optional deadline bounding how long an import check wait may block a caller (such as a window
    /// control request). `None` (the default for CLI / scripts / standalone sessions) waits until the
    /// check finishes or is stopped.
    import_check_wait_limit: Option<std::time::Duration>,
    /// `timeline.edit`, `parameters.change`, and `timeline.delete` leave the design to be
    /// evaluated with the edits after them ([`Session::set_defer_edit_refreshes`]): a batch's
    /// run of edits evaluates once.
    defer_edit_refresh: bool,
    /// The features edits changed without evaluating the design (in the order edited), and
    /// whether the model is still older than the design they left.
    deferred_edits: Vec<u64>,
    deferred_dirty: bool,
    /// With `deferred_dirty`: a run of moves of sketch points left it, not the other edits.
    deferred_moves: bool,
    world_cache: std::sync::Mutex<Option<WorldCache>>,
    /// The welds' beads in the view (display only), shared with this session's copies.
    weld_beads: Arc<std::sync::Mutex<weld_beads::WeldBeads>>,
    /// The design and its model before its history was rolled back or a sketch opened, for the weld-on parts to follow once
    /// all of it is there again ([`cmd::weld_on::keep::since`]).
    weld_on_held: Option<(Arc<Document>, Arc<ModelState>)>,
    overhang_plate: std::sync::Mutex<Option<view::OverhangPlate>>,
    /// The design the joints were last solved for, as the solve left it, and the model it read
    /// (see [`Session::solve_joints`]).
    joints_settled: Option<SettledJoints>,
    /// While a command runs on a design with welds and joints: the design as the command found it,
    /// then as each solve in it left it, for where the parts stood before the command moved them
    /// ([`solidcraft_doc::joints::solve_after_moves`]).
    stood: Option<Arc<Document>>,
    /// The design and model state at which cam link tables were last refreshed.
    cam_tables_settled: Option<(Arc<Document>, std::sync::Weak<solidcraft_doc::ModelState>)>,
    /// What that solve said of the joints in error and in conflict ([`Session::joint_issues`]).
    joint_issues: Arc<JointIssues>,
    /// Why the last refresh stopped settling: a feature changes what a named joint value it reads
    /// comes to (`Document::joint_value_params`). The command that caused it fails with this
    /// text, which restores the design (see [`Session::refresh_with_joint_report`]).
    joint_param_cycle: Option<String>,
    /// While a run of per-frame commands (`joint.drive` or `joint.reach` with `continuous`) moves
    /// joints on the design, the named joint values (joint and value index) as they were before
    /// the first frame: the model reads these, so a drag's frames do not rebuild what reads a
    /// joint value. The first command that is not such a frame ends the hold and its refresh
    /// builds the readers once, for the values the drag came to.
    joint_value_hold: Option<Arc<JointHold>>,
    /// Whether the last refresh ended with a feature that changes a named joint value it reads
    /// ([`Session::joint_param_cycle`]); and whether the design already was so when the running
    /// command began: such a design opens and edits, its readers failing with the reason.
    joint_unsettled_now: bool,
    joint_unsettled_start: bool,
    /// Whether the command that is running fails on a cycle and puts the design back, so a
    /// refresh need not.
    joint_cycle_refused: bool,
    /// The same for the build that ends a drag's hold, which runs before its command.
    joint_release_refused: bool,
    /// Whether a frame of the drag held by [`Session::joint_value_hold`] has pushed its undo step:
    /// the frames after it take that step's place, so the drag is one undo step.
    joint_hold_pushed: bool,
    /// The redo steps (with their places) the drag's first frame superseded, for a release that fails.
    joint_hold_superseded: Vec<(usize, Snapshot)>,
    /// The model to tie the welds to if the joints move a part (W121, [`weld_beads::LateTies`]).
    late_ties: weld_beads::LateTies,
    /// Whether a solve has filled `joint_issues` since the design was opened: opening solves nothing.
    joint_issues_known: bool,
    /// The components a Move/Copy just moved bodies inside: the next refresh lets the joints on
    /// their occurrences keep the parts where they are before it solves them (#26624).
    hold_after_body_move: std::collections::BTreeSet<u64>,
    /// The design and model the last body-name pinning pass saw: a command that changes neither
    /// the features nor the model's results (a joint drag frame) has no new body to pin.
    names_pinned: Option<(Arc<Document>, std::sync::Weak<solidcraft_doc::ModelState>)>,
    /// The design as its file has it, and as opening it pinned its body names, when they differ and
    /// it keeps a body as saved with no Remove for a rebuilt one: with that body there twice, later
    /// bodies are pinned under other names (`cmd::kept_body::settle_built_again` puts them back).
    names_in_file: Option<(Arc<Document>, Arc<Document>)>,
    /// The joined Patterns as their names were last settled ([`Session::settle_pattern_names`]).
    noted_patterns: pattern_names::NotedPatterns,
    /// Whether each pattern and mirror makes its copies, for the welds that go along with them (W59).
    copies_made: cmd::weld_along::CopiesMade,
    occurrence_visibility_cache: std::sync::Mutex<Option<occurrences::VisibilityCache>>,
    /// How opaque each body is drawn ([`Session::display_opacity`]): asked of every body several
    /// times a frame.
    opacity_cache: std::sync::Mutex<Option<occurrences::OpacityCache>>,
    /// The display opacity a copy ([`Session::scratch`]) began with, its bodies' names followed
    /// as the copy's are: what the copy changed since is adopted with it
    /// ([`Session::accept_computed`]).
    opacity_base: Arc<solidcraft_doc::display_opacity::DisplayOpacity>,
    /// The bodies of disabled placements ([`Session::body_disabled`]).
    disabled_cache: std::sync::Mutex<Option<occurrences::DisabledCache>>,
    /// The view before the last Swap Shown and Hidden and the one it left
    /// (`browser.swap_visibility`), for a second swap to put back exactly. Not saved.
    pub(crate) swap_memory: Option<Box<cmd::browser::SwapMemory>>,
    /// The bodies Show/Hide All Bodies hid last (`browser.toggle_bodies`), which it shows again
    /// while they are all still hidden. Not saved.
    pub(crate) bodies_hidden_together: std::collections::BTreeSet<String>,
    /// [`Session::design_hidden`]'s last answer (#22107).
    design_hidden_cache: std::sync::Mutex<Option<occurrences::DesignHiddenCache>>,
    /// The hidden joints, folders and bodies of the view, as sets: the browser asks about every
    /// joint of the design on every frame (#3892), the viewport about every body, and an answer
    /// that walked the hidden lists made a frame cost grow with the size of the design.
    visibility_index_cache: std::sync::Mutex<Option<occurrences::VisibilityIndex>>,
    /// The sketches a feature uses, with the design they were read from
    /// ([`view::sketch_consumed`]): the viewport asks about every sketch several times a frame,
    /// and walking the features for each made that cost grow with sketches times features.
    /// Keyed on the design itself, so an edit of any kind builds the set again.
    consumed_sketches_cache: std::sync::Mutex<Option<view::ConsumedSketches>>,
    /// The press-in hardware holes a drawing view's callouts can name, with the design, the model
    /// and the view they were read from ([`drawing_hardware_callout::holes`]): a view's edit
    /// panel asks on every frame, and a view of the model lays out each sheet with hardware.
    hardware_holes_cache: std::sync::Mutex<Option<drawing_hardware_callout::HolesAnswer>>,
    /// The bodies each feature made, by name, with the state they were read from
    /// ([`Session::pin_body_names`]).
    made_bodies: MadeBodies,
    /// The numbered face pieces whose counting was looked up ([`Session::piece_axes_to_keep`]).
    piece_axes_asked: cmd::piece_axes::PieceAxesAsked,
    /// The splits whose piece's side could not be told ([`cmd::split_picks::settle`]).
    split_picks_asked: cmd::split_picks::SplitPicksAsked,
    removed_later_cache: std::sync::Mutex<Option<occurrences::RemovedLaterCache>>,
    occurrence_bodies_cache: std::sync::Mutex<Option<occurrences::OccurrenceBodiesCache>>,
    placement_index_cache: std::sync::Mutex<Option<occurrences::PlacementIndex>>,
    /// The last answer of [`Session::is_dirty`] on the document (see [`DirtyAnswer`]).
    dirty_cache: std::sync::Mutex<Option<DirtyAnswer>>,
    /// Pairs `inspect.clearance` measured, by the bodies' geometry where they stood (shared with
    /// scratch copies): a body that did not change or move is not measured again.
    clearance_cache: std::sync::Arc<std::sync::Mutex<cmd::clearance::PairCache>>,
    /// The section's exact cut faces found last (shared with scratch copies): [`cut_face`].
    cut_faces: cut_face::Cache,
    /// Pairs `inspect.interference` answered, by the bodies' geometry where they stood (shared
    /// with scratch copies): a pair whose bodies did not change or move is not checked again.
    interference_cache: std::sync::Arc<std::sync::Mutex<cmd::interference::PairCache>>,
    /// The trial repairs `mesh.check` ran, by the mesh's geometry (shared with scratch copies):
    /// a mesh checked on a copy is not repaired again on the window thread.
    mesh_checks: std::sync::Arc<std::sync::Mutex<cmd::mesh::CheckCache>>,
    /// Numbers `measurement.list` measured, by the bodies' geometry where they stood (shared with
    /// scratch copies): a kept measurement whose bodies did not change or move is not measured again.
    measured_cache: std::sync::Arc<std::sync::Mutex<cmd::measurements::MeasuredCache>>,
    /// Recent body renames: the design before and after each, and the names, so undo and redo
    /// follow them without evaluating either.
    body_renames: Vec<BodyRename>,
    body_name_change: Option<BodyNameChange>,
    /// Bodies' contact meshes (shared with scratch copies): a joint driven again meshes no body
    /// that did not change.
    contact_meshes: std::sync::Arc<std::sync::Mutex<cmd::motion::contact_sweep::ContactMeshes>>,
    /// The pairs of bodies the last joint drive with contact sets on found clear, and where (shared with
    /// scratch copies): the next drive does not decide them again where both bodies still stand there.
    contact_clear: std::sync::Arc<std::sync::Mutex<cmd::motion::contact_sweep::ClearPairs>>,
    /// Monotonic counter bumped whenever `self.doc` is mutated or replaced (#24011).
    doc_generation: u64,
    /// The joint graph the last `joint.reach` laid out, carried on to the next one with the model
    /// state it was laid out on ([`solidcraft_doc::joints::SharedLayout::carry`]), and the
    /// document as that reach left it: the steps of a drag lay their design out once. Taken up
    /// only on that very document: while a weak handle to it is held, every write through
    /// [`Session::doc`] puts the document at another address, one that does not go through
    /// [`Session::doc_mut`] too. Dropped by every other command, by a command that fails and by
    /// every change made with `doc_mut`; never copied, saved or put in an undo step.
    pub(crate) carried_layout: Option<(std::sync::Weak<Document>, solidcraft_doc::joints::CarriedLayout)>,
    /// Successful undo and redo steps, including steps that only change visibility.
    history_traversals: u64,
    /// Features copied with `timeline.copy` (pasted by `timeline.paste`).
    pub clipboard: Vec<solidcraft_doc::Feature>,
    /// For each copied revolve and coil, how it saw its profile sketch and where its component
    /// stood when it was copied: a paste moves its axis as it moves that profile.
    pub(crate) copied_profiles: std::collections::BTreeMap<u64, cmd::CopiedProfile>,
    /// For each Surface Chamfer in [`Self::clipboard`], the feature that made the surface whose frame
    /// its `up` is in, and the way from that frame to the one the surface was made in (#38421).
    pub(crate) clipboard_ups: std::collections::BTreeMap<u64, (u64, solidcraft_doc::Mat)>,
    /// For each feature in [`Self::clipboard`] that keeps its picks on the bodies they lie on, those
    /// bodies: the feature that made each, and the way back to the frame it was made in (#41126).
    pub(crate) clipboard_picks: std::collections::BTreeMap<u64, std::collections::BTreeMap<String, cmd::MadeIn>>,
    /// For each join in [`Self::clipboard`], the pieces it had split off its targets as it was
    /// copied (`cmd::component_clone::split_off`).
    pub(crate) clipboard_splits: std::collections::BTreeMap<u64, Vec<(String, String)>>,
    /// For each feature in [`Self::clipboard`] that picks faces or edges by name, the names of those
    /// on bodies the copied features made on their own, as they were copied: a paste gives the copy
    /// these names, pointed at the pasted features (#43004).
    pub(crate) clipboard_names: std::collections::BTreeMap<u64, std::collections::BTreeSet<String>>,
    /// The copied features that split a body the copied features made on their own: only there does a
    /// copy's order of the pieces go by the same names as its original's.
    pub(crate) clipboard_splits_own: std::collections::BTreeSet<u64>,
    /// The design [`Self::clipboard`] was copied from, as it was then: what its bodies have been
    /// renamed to since is read from the two designs (#39383).
    pub(crate) clipboard_doc: Option<Arc<Document>>,
    /// Sketch geometry copied with `sketch.copy` (pasted by `sketch.paste`).
    pub sketch_clipboard: Option<cmd::sketch_clipboard::SketchClip>,
    /// Resolved appearance copied by appearance.copy; transient, outside design/history.
    pub appearance_clipboard: Option<solidcraft_doc::appearance::Look>,
    /// What was copied in another design, to paste here (`component.paste_from_design`). The
    /// host puts it here; each design's own copies stay in its own clipboard.
    pub foreign_copy: Option<Arc<ForeignCopy>>,
    /// Section Analysis: a view cut by planes, at most [`view::MAX_SECTION_PLANES`]: what lies
    /// on the normal side of any one is hidden (none: no section).
    pub section: Vec<SectionPlane>,
    /// The section's planes hidden with their eye: kept, cutting nothing (`inspect.section`'s
    /// `hide` and `show`).
    pub section_hidden: Vec<SectionPlane>,
    /// The Analysis folder hidden with its eye (`inspect.section`'s `folder: false`): the hidden
    /// planes that come back when it is shown (none: the folder is shown).
    pub section_folder: Option<Vec<u64>>,
    /// Whether the section's cut faces are hatched (`inspect.section`'s `hatch`; on by default).
    pub section_hatch: bool,
    /// The section's slices, by plane id: such a plane hides both sides and keeps only a slab
    /// that thick (mm) about it (`inspect.section`'s `slice`); see [`section_cuts`].
    pub section_slices: std::collections::BTreeMap<u64, f64>,
    /// Attached display slot → (saved section identity, original slot), including hidden planes.
    pub section_sources: std::collections::BTreeMap<u64, (u64, u64)>,
    /// Component identification colours are enabled when present; view state only.
    pub colored_components: Option<()>,
    /// Every face is coloured by the surface label the kernel stores it on (`inspect.surface_types`);
    /// view state only, kept per view like the component colours.
    pub surface_types: bool,
    /// Surface analysis shading the model (zebra, draft, curvature map).
    pub analysis: Option<SurfaceAnalysis>,
    /// The seams `inspect.continuity` last measured, for the viewport to shade. View state: not
    /// part of the design and not an undo step.
    pub continuity: Vec<ContinuitySeam>,
    /// The faces Isocurve Analysis shows the isoparametric curves of, for the viewport to draw
    /// ([`Session::isocurve_lines`]). View state: not part of the design and not an undo step.
    pub isocurves: Vec<IsoPick>,
    /// The faces Control Net Analysis shows the control nets of, for the viewport to draw
    /// ([`Session::control_net_overlay`]). View state: not part of the design and not an undo
    /// step. Shown beside the other analyses, not in their one-at-a-time group.
    pub control_nets: Vec<NetPick>,
    /// The curvature combs `inspect.curvature_comb` shows, for the viewport to draw; `None` when
    /// the analysis is off. View state: not part of the design and not an undo step.
    pub comb: Option<Arc<CombView>>,
    /// What a Thickness analysis measured, one map a body's display mesh, kept while that mesh
    /// lives ([`Session::thickness_map`]). View state: not part of the design and not an undo step.
    /// Shared with the worker that measures them in the desktop app ([`Session::start_thickness_job`]).
    pub(crate) thickness: Arc<std::sync::Mutex<Vec<Arc<ThicknessMap>>>>,
    /// How many times a Thickness measurement was kept ([`Session::thickness_generation`]).
    pub(crate) thickness_kept_count: Arc<std::sync::atomic::AtomicU64>,
    /// Counts the times `inspect.thickness` was run: a measurement a stopped worker keeps for an
    /// earlier run no longer stands for one ([`ThicknessMap::request`]).
    pub(crate) thickness_request: u64,
    /// A Thickness analysis's minimum, maximum and edge margin as given when they were
    /// expressions (text), so they follow the parameters they name
    /// ([`Session::follow_thickness_limits`]); `None` for a number or no limit.
    pub(crate) thickness_limits: [Option<String>; 3],
    /// Oldest active slot first; replacing an effect retains its row position.
    status_order: Vec<status_items::StatusId>,
    /// Successful source activations, independently of row order and sharing policy.
    status_activation: Vec<status_items::StatusId>,
    single_surface_analysis: bool,
    latest_analysis: Option<status_items::StatusId>,
    /// What is hidden or shown in the view (`browser.visibility`): saved with the design and an
    /// undo step of its own ([`Snapshot::visibility`]). A design brings its saved visibility when
    /// it opens (`Session::new`).
    pub visibility: Visibility,
    /// The camera `view.apply` asked the view to use (view state, not saved). The desktop app
    /// moves its viewport there and takes it; headless renders keep using it until a standard
    /// view is chosen.
    pub camera: Option<solidcraft_viewport::Camera>,
    /// The host viewport's up axis, used for camera requests in world coordinates.
    pub view_up_axis: solidcraft_viewport::UpAxis,
    /// The explicit render camera set by `render.camera.set`, `render.camera.fit`, or
    /// `render.settings.apply`, retained after the desktop viewport consumes `camera`.
    pub render_camera: Option<solidcraft_viewport::Camera>,
    /// Host-owned viewport metadata, never saved or included in history.
    render_viewport: Option<Arc<render::ExecutorDescriptor>>,
    render_jobs: render_jobs::Jobs,
    /// The sheet scenes of the drawing open, for the sheet page ([`drawing_scene::extract`]): view
    /// state, never saved or an undo step, dropped when the drawing closes.
    pub(crate) drawing_scenes: drawing_scene::Cache,
    /// The visibility the design file holds (what `is_dirty` compares with).
    saved_visibility: Visibility,
    /// The visibility when this session was made as a [`Session::scratch`] copy: what
    /// [`Session::accept_computed`] compares with to keep the copy's own visibility changes.
    scratch_visibility: Option<Box<Visibility>>,
    /// The document when this session was made as a [`Session::scratch`] copy, used by
    /// [`Session::adopt_save`] to tell whether concurrent edits happened while saving.
    scratch_doc: Option<Arc<Document>>,
    /// The design as `doc.open` made it from a STEP, IGES or mesh file, never saved yet: while it
    /// is still that, closing it loses nothing the file doesn't hold ([`Session::unchanged_import`]).
    opened_import: Option<Arc<Document>>,
    /// States to go back to (`edit.checkpoint`, `edit.restore_checkpoint`): how batches of
    /// commands are undone however long the undo history is.
    pub(crate) checkpoints: Vec<Checkpoint>,
    next_checkpoint: u64,
    /// How many times [`Session::replace_design`] gave this session another design. A command
    /// that did is no edit of the design before it, so [`Session::execute`] never takes it for a
    /// change of render intent or part properties alone.
    replacements: u64,
    /// The host's pre-command check (none by default: every command may run). It belongs to the
    /// host, not the design: opening or starting a design keeps it, and scratch copies carry it.
    command_check: Option<CommandCheck>,
    /// Record this session's top-level commands in the crash journal (the app's own design;
    /// never previews or other scratch sessions). See [`crash`].
    pub crash_journal: bool,
    /// Crash attribution for isolated work that may be discarded.
    pub(crate) crash_compute: Option<crash::Compute>,
    /// Count the commands the person runs in this session for the app's usage statistics
    /// ([`usage`]): the app's own design only, like [`Session::crash_journal`].
    #[cfg(feature = "usage-stats")]
    pub count_usage: bool,
    /// The last value each drawing dimension read this session, by drawing and dimension: what a
    /// dimension that can't be measured now last measured. Only the file's copy of the document
    /// keeps it ([`as_saved`]): a read is no change to undo or to ask about saving.
    pub(crate) dimension_values: DimensionValues,
    /// Live-model evaluations after this session's initialization; never serialized.
    pub(crate) evaluations: usize,
    /// Body-name pinning passes that walked the features (`pin_body_names`), for tests.
    #[cfg(test)]
    pub(crate) body_name_passes: usize,
    /// Document and model state just refreshed during the current `execute` call, so the
    /// post-command `refresh_from` skips a redundant second full evaluation when the command
    /// itself (e.g. `add_feature`) already refreshed the exact same document.
    refreshed_doc: Option<(usize, std::sync::Weak<solidcraft_doc::ModelState>, solidcraft_doc::kernel::Validation, bool)>,
    /// Resolved associative trace inputs, independent of the document revision and view state.
    pub(crate) motion_traces: cmd::motion::associative::Cache,
    /// File `(modified, len)` stamps captured during the most recent `component.links` check,
    /// keyed by component id (`None` when a link was not found or skipped). Lets the UI record
    /// the exact stamp the engine decided `changed` against without re-stating files.
    pub(crate) last_link_stamps: std::collections::BTreeMap<u64, Option<(std::time::SystemTime, u64)>>,
}

/// A sketch changed by one frame of an interactive gesture (`live: true`).
#[derive(Clone, Debug)]
pub struct LiveEdit {
    pub sketch: u64,
    /// What the frame's solve found: a full solve's report, or, when the sketch was solved
    /// without a rank analysis, its last report's degrees of freedom and determined flags (a
    /// drag does not change them; the evaluation at the gesture's end brings them up to date).
    pub report: solidcraft_sketch::SolveReport,
}

/// The design, editing sessions, open drawing, pending positions, undo history and section at an `edit.checkpoint`.
#[derive(Clone)]
pub(crate) struct Checkpoint {
    pub id: u64,
    pub document_id: String,
    pub doc: Arc<Document>,
    // Absent until a Form command needs to preserve this checkpoint's editor.
    form: Option<Arc<Option<Box<forms_prototype::Form>>>>,
    pub active_sketch: Option<u64>,
    pub sketching_view: Option<u64>,
    /// The edit to resume, including the timeline position to restore when it ends.
    sketch_entry: Option<SketchEntry>,
    /// Annotate or Assemble mode then, with its history.
    mode: Option<cmd::mode::Entry>,
    /// Explicitly owned sheet edit, independent of the model sketch being edited.
    pub active_sheet_sketch: Option<Arc<SheetSketchEdit>>,
    pub open_drawing: Option<u64>,
    pub pending_moves: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    exploded: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    pub(crate) pending_move_records: Vec<PendingMoveRecord>,
    pub(crate) pending_joint_bases: std::collections::BTreeMap<u64, (Vec<f64>, Vec<Option<String>>)>,
    pub(crate) last_capture_state:
        Option<(std::collections::BTreeMap<u64, solidcraft_doc::Mat>, std::collections::BTreeMap<u64, solidcraft_doc::CapturedJoint>)>,
    pub visibility: Visibility,
    bodies_hidden_together: std::collections::BTreeSet<String>,
    pub undo: Vec<Snapshot>,
    pub redo: Vec<Snapshot>,
    redo_watch: Option<RedoWatch>,
    pub section: SectionState,
    pub internal: bool,
    /// The design's file, once another design took the place of this checkpoint's design. `None`
    /// while that design is open: a Save As after the checkpoint is still its file.
    file: Option<Arc<DesignFile>>,
    /// What a batch or a tool goes back to while it runs ([`Session::held_checkpoint`]).
    held: bool,
    /// The recovery copies to delete once what was done since stands ([`Session::discard_recovery_copy`]).
    discards: Vec<recovery::Discard>,
    /// A dry run's: nothing done since is to stay, though the checkpoint is only dropped.
    dry: bool,
}

/// Which file a design belongs to and what that file holds of it: what goes with a design that
/// leaves the session, and comes back with it when a checkpoint of it is restored. Without it a
/// design gone back to kept the file of the one opened since, and saved over it (#42257).
#[derive(Clone)]
struct DesignFile {
    path: Option<String>,
    source_path: Option<String>,
    disk: Option<solidcraft_io::design_lock::FileStamp>,
    read_only: bool,
    read_only_on_disk: bool,
    provenance_chain: Option<solidcraft_io::ProvenanceChain>,
    provenance: Option<solidcraft_io::ProvenanceReport>,
    user_named: bool,
    save_extension: Option<&'static str>,
    drawing_files: std::collections::BTreeMap<u64, String>,
    linked_bodies: bool,
    saved: Arc<Document>,
    saved_visibility: Visibility,
    opened_import: Option<Arc<Document>>,
}

/// The design that is open and what is open in it, before a restore that may bring another one.
struct BeforeRestore {
    file: DesignFile,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    checkpoints: Vec<Checkpoint>,
    form: Option<Box<forms_prototype::Form>>,
    mode: Option<cmd::mode::Entry>,
    model: Model,
    revision: u64,
}

impl BeforeRestore {
    fn of(s: &Session) -> BeforeRestore {
        BeforeRestore {
            file: DesignFile::of(s),
            undo: s.undo.clone(),
            redo: s.redo.clone(),
            checkpoints: s.checkpoints.clone(),
            form: s.forms_prototype.clone(),
            mode: s.mode.clone(),
            model: s.model.clone(),
            revision: s.revision,
        }
    }

    fn put_back(self, s: &mut Session) {
        self.file.put_back(s);
        s.undo = self.undo;
        s.redo = self.redo;
        s.checkpoints = self.checkpoints;
        s.forms_prototype = self.form;
        s.mode = self.mode;
        // As evaluated: a refresh that is cancelled too would leave features out.
        s.model = self.model;
        if s.revision != self.revision {
            s.invalidate_view(s.revision);
        }
    }
}

impl DesignFile {
    fn of(s: &Session) -> DesignFile {
        DesignFile {
            path: s.path.clone(),
            source_path: s.source_path.clone(),
            disk: s.disk,
            read_only: s.read_only,
            read_only_on_disk: s.read_only_on_disk,
            provenance_chain: s.provenance_chain.clone(),
            provenance: s.provenance.clone(),
            user_named: s.user_named,
            save_extension: s.save_extension,
            drawing_files: s.drawing_files.clone(),
            linked_bodies: s.linked_bodies,
            saved: s.saved.clone(),
            saved_visibility: s.saved_visibility.clone(),
            opened_import: s.opened_import.clone(),
        }
    }

    /// Give `s`, which shows this file's design again, the file back.
    fn give_back(self, s: &mut Session) {
        // The same file, read again since (a revert): what is known of it now is the newer.
        if self.path.is_some() && self.path == s.path {
            return;
        }
        self.put_back(s);
    }

    /// Give `s` the file back whatever it has now: a restore that failed changes nothing.
    fn put_back(self, s: &mut Session) {
        s.forget_dirty_answer();
        s.path = self.path;
        s.source_path = self.source_path;
        s.disk = self.disk;
        s.read_only = self.read_only;
        s.read_only_on_disk = self.read_only_on_disk;
        s.provenance_chain = self.provenance_chain;
        s.provenance = self.provenance;
        s.user_named = self.user_named;
        s.save_extension = self.save_extension;
        s.drawing_files = self.drawing_files;
        s.linked_bodies = self.linked_bodies;
        s.saved = self.saved;
        s.saved_visibility = self.saved_visibility;
        s.opened_import = self.opened_import;
    }
}

impl Checkpoint {
    fn strip_evaluations(&mut self) {
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            step.evaluated = None;
        }
    }
}

/// Written out because a Form editor is not `Debug`: its cage and history are large. The
/// checkpoint says only whether it holds an editor.
impl std::fmt::Debug for Checkpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Checkpoint")
            .field("id", &self.id)
            .field("doc", &self.doc)
            .field("form", &self.form.as_ref().map(|form| form.is_some()))
            .field("active_sketch", &self.active_sketch)
            .field("active_sheet_sketch", &self.active_sheet_sketch)
            .field("open_drawing", &self.open_drawing)
            .field("pending_moves", &self.pending_moves)
            .field("visibility", &self.visibility)
            .field("undo", &self.undo)
            .field("redo", &self.redo)
            .field("redo_watch", &self.redo_watch)
            .field("section", &self.section)
            .finish()
    }
}

/// How Thickness Analysis measures wall thickness behind each face point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ThicknessMethod {
    /// Ray along the face's inward normal to the opposite face (default).
    #[default]
    Ray,
    /// Diameter of the largest inscribed sphere touching the face at the point (shrinking ball).
    Ball,
}

/// A way of shading the model's faces to judge their shape (view state, not part of the design).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SurfaceAnalysis {
    /// Stripes that show how smoothly faces join: `stripes` across the view, reflected. With a
    /// `light` (unit length) they are isophotes instead, bands of equal angle to it, which stay
    /// where they are on the model as the view turns.
    Zebra {
        stripes: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        light: Option<Vec3>,
    },
    /// Faces by draft angle to `pull`: past +`angle` green, past −`angle` red, between yellow.
    Draft { pull: Vec3, angle: f64 },
    /// Downward-facing regions past `angle` degrees from vertical in the build `direction`.
    Overhang { direction: Vec3, angle: f64, angle_tolerance_deg: f64 },
    /// Colour by curvature: blue flat, through green, to red at 1 / `radius`.
    Curvature { radius: f64 },
    /// Mirror finish reflecting a studio (sky, horizon, floor, light panels).
    Environment,
    /// Green where a tool coming along `dir` reaches the face (facing it, nothing above), red
    /// elsewhere.
    Access { dir: Vec3 },
    /// Colour each solid body by the thickness of material behind its faces
    /// ([`Session::thickness_map`]), on the curvature colours' ramp from `min` (light yellow) to
    /// `max` (dark blue; twice `min` without a `max`), with out-of-range regions clipped and
    /// hatched (`< min` black, `> max` white when `max` is set).
    Thickness {
        min: f64,
        max: Option<f64>,
        #[serde(default)]
        method: ThicknessMethod,
        #[serde(default)]
        focus: bool,
        #[serde(default)]
        edge_margin: f64,
    },
}

/// One plane of a Section Analysis: what lies on its normal's side is hidden, whatever the other
/// planes keep. View state only.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct SectionPlane {
    /// Its number in the section, from 1 (`inspect.section`'s `remove` takes it).
    pub id: u64,
    pub origin: Vec3,
    /// Unit length.
    pub normal: Vec3,
}

/// Thinnest slab a slice keeps: a slice of thickness 0 keeps this much, so its cut still draws.
pub const SLICE_MIN_MM: f64 = 0.01;

/// The half-spaces `planes` cut with: a plane hides its normal side, and a slice (`slices`, its
/// thickness by id) is two planes facing each other, keeping the slab between them (at least
/// [`SLICE_MIN_MM`]) centred on it. Both walls keep the plane's id, so they share its hatch.
pub fn section_cuts(planes: &[SectionPlane], slices: &std::collections::BTreeMap<u64, f64>) -> Vec<SectionPlane> {
    let mut cuts = Vec::with_capacity(planes.len());
    for c in planes {
        match slices.get(&c.id) {
            Some(&t) => {
                let half = t.max(SLICE_MIN_MM) / 2.0;
                cuts.push(SectionPlane { id: c.id, origin: c.origin + c.normal * half, normal: c.normal });
                cuts.push(SectionPlane { id: c.id, origin: c.origin - c.normal * half, normal: -c.normal });
            }
            None => cuts.push(*c),
        }
    }
    cuts
}

/// The box `planes` keep, where they are its three slices, one square to each world axis
/// (`inspect.section`'s `box`, or three slices added one by one).
pub fn section_box(planes: &[SectionPlane], slices: &std::collections::BTreeMap<u64, f64>) -> Option<geom::Aabb3> {
    let slabs = planes.iter().map(|c| Some((c.origin, c.normal, slices.get(&c.id)?.max(SLICE_MIN_MM)))).collect::<Option<Vec<_>>>()?;
    cad_geom::plane_geom::box_of_slabs(&slabs)
}

impl SectionPlane {
    /// The plane as (normal, d): what lies where normal·p > d is hidden.
    pub fn clip(&self) -> (Vec3, f64) {
        (self.normal, self.normal.dot(self.origin))
    }

    /// Its cut faces' hatch (an index into `solidcraft_viewport::SECTION_HATCH_ANGLES`), kept by its id.
    pub fn hatch(&self) -> usize {
        solidcraft_viewport::section_hatch_of(self.id)
    }

    /// Whether the plane keeps `p` (within `eps`).
    pub fn keeps(&self, p: Vec3, eps: f64) -> bool {
        self.normal.dot(p - self.origin) <= eps
    }
}

/// Commands that only set values: given the values already there, they add no undo step.
const SETS_A_VALUE: &[&str] = &[
    "parameters.change",
    "appearance.assign",
    "material.assign",
    "occurrence.ground",
    "body.collision",
    "body.mass",
    "body.visual_style",
    "component.physical_override",
    "timeline.suppress",
    "timeline.roll_to",
    "config.row",
    "config.rule",
    "config.activate",
    "sheet.manage_rules",
    "parameters.import",
    "body.print_face",
    "contact.enable_sets",
    "component.rename",
    "occurrence.rename",
    "component.set_color",
    "joint.drive",
    "joint.edit",
    "joint.limits",
    "joint.set_zero",
    "parameters.comment",
    "parameters.rename",
    "timeline.edit",
];

/// Whether `a` is `b` but for the counter ids are given from: the raise an edit makes past the ids
/// already given out (#28014) is not a change of what the design holds. Nor are the marks it gave
/// the features `marked` ([`Session::to_mark_names`]).
fn same_but_for_an_edits_start(a: &Document, b: &Document, marked: &NameMarks) -> bool {
    let mut a = a.clone();
    a.next_id = b.next_id;
    for id in &marked.by_pick {
        if let Some(f) = a.feature_mut(*id) {
            f.names_by_pick = false;
        }
    }
    for (id, _) in &marked.pieces {
        if let Some((f, was)) = a.feature_mut(*id).zip(b.feature(*id)) {
            f.pieces_by_face.clone_from(&was.pieces_by_face);
        }
    }
    a == *b
}

impl Session {
    /// Where the component being worked in went since `from`, as the undo step of what did it keeps it.
    fn active_switch_since(&self, from: &ActiveComponent) -> Option<ActiveSwitch> {
        let to = (self.active_component, self.active_occurrence_path.clone());
        (to != *from).then(|| ActiveSwitch { from: from.clone(), to })
    }

    /// The Section Analysis as an undo step keeps it.
    pub fn section_state(&self) -> SectionState {
        SectionState {
            planes: self.section.clone(),
            hidden: self.section_hidden.clone(),
            hatch: self.section_hatch,
            folder: self.section_folder.clone(),
            slices: self.section_slices.clone(),
            sources: self.section_sources.clone(),
        }
    }

    /// The half-spaces the section cuts with now: [`section_cuts`] of the planes on show.
    pub fn section_cuts(&self) -> Vec<SectionPlane> {
        section_cuts(&self.section, &self.section_slices)
    }

    /// The box the section is, its hidden planes counted: [`section_box`] of every plane it has.
    pub fn section_box(&self) -> Option<geom::Aabb3> {
        let planes: Vec<SectionPlane> = self.section.iter().chain(&self.section_hidden).copied().collect();
        section_box(&planes, &self.section_slices)
    }

    pub fn set_section_state(&mut self, state: SectionState) {
        let was_on = !self.section.is_empty();
        self.section_sources = state.sources;
        (self.section, self.section_hidden, self.section_hatch, self.section_folder, self.section_slices) =
            (state.planes, state.hidden, state.hatch, state.folder, state.slices);
        self.status_slot(crate::status_items::StatusId::Section, !self.section.is_empty());
        if !was_on && !self.section.is_empty() {
            self.status_activated(crate::status_items::StatusId::Section);
        }
        self.refresh_display();
    }
}

/// One seam measured by `inspect.continuity`, where the viewport shades it: the stations it was
/// sampled at, in world coordinates, and how it reads. View state only: the design is untouched.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ContinuitySeam {
    /// The body the seam is an edge of.
    pub body: String,
    /// The edge's index in the body's display mesh edge order.
    pub edge: usize,
    /// Sample points along the seam, in world coordinates.
    pub points: Vec<Vec3>,
    /// The seam's worst verdict along its length.
    pub verdict: kernel::SeamVerdict,
    /// The highest continuity order it meets along its whole length (`None`: the faces do not
    /// meet).
    pub order: Option<kernel::Continuity>,
    /// Successful measurement settings and diagnostics, owned by this particular seam.
    pub details: status_details::ContinuityDetail,
}

/// The thickness of material behind each point of a body's display mesh, as a Thickness
/// analysis measures it ([`Session::thickness_map`]): exact, from the body's faces, at the mesh's
/// positions. View state only: the design is untouched.
#[derive(Clone, Debug)]
pub struct ThicknessMap {
    /// The body measured.
    pub body: String,
    /// Weak key to the body's original display mesh that keys this measurement in the cache.
    pub source_mesh: std::sync::Weak<solidcraft_geom::Mesh>,
    /// The mesh whose positions are measured and drawn (equal to `source_mesh` in ray mode; may
    /// subdivide coarse planar triangles in rolling-ball mode so interior thick spots are sampled
    /// and rendered cleanly).
    pub mesh: Arc<solidcraft_geom::Mesh>,
    /// At each of the mesh's positions, in order: the thickness (mm), measured from the position
    /// into the body along its face's inward normal to the face across; NaN where it could not
    /// be measured.
    pub thickness: Vec<f64>,
    /// At each position, the face it was measured from (the face of the first triangle that uses
    /// it); `u32::MAX` for a position no triangle uses.
    pub face: Vec<u32>,
    /// [`ThicknessMap::thickness`] negated, as the viewport colours by
    /// ([`solidcraft_viewport::AnalysisMode::Values`]). A position not measured takes the value
    /// of the measured one nearest it on its own face, so a face measured at a few points is
    /// coloured whole (display only); NaN on a face with none measured.
    pub values: Arc<Vec<f32>>,
    /// The measurement method used to compute this map.
    pub method: ThicknessMethod,
    /// Sharp convex edge exclusion margin (mm) used when computing this map.
    pub edge_margin: f64,
    /// At each position, the inscribed sphere centre (mm) when `method == ThicknessMethod::Ball`;
    /// `None` in ray mode or where the position was not measured.
    pub centers: Vec<Option<[f64; 3]>>,
    /// Positions excluded because they lie within `edge_margin` of a sharp convex edge.
    pub near_edge: usize,
    /// Positions where the shrinking-ball iteration did not settle within its iteration cap.
    pub unsettled: usize,
    /// Why the body has no thicknesses at all, if it has none: a surface body, a mesh body, too
    /// many positions.
    pub skipped: Option<&'static str>,
    /// Positions left unmeasured because the analysis's work for the body was spent (a large or
    /// blended body: the points measured are spread over its faces, as far as they go).
    pub over_budget: usize,
    /// The work the measuring did: closed-form face tests, general ray fires and rays measured by
    /// every hit along them (see `THICKNESS_FACE_TESTS` and the others).
    pub spent: [usize; 3],
    /// The measurement was stopped (Esc) before it was done: kept as far as it got, and measured
    /// again when the analysis is run again.
    pub stopped: bool,
    /// The run of `inspect.thickness` a stopped measurement was made for: a later run measures
    /// the body again.
    pub request: u64,
}

impl ThicknessMap {
    /// How many faces the body's points lie on, and how many of those have a measured point.
    fn faces_measured(&self) -> (usize, usize) {
        let mut faces: std::collections::BTreeMap<u32, bool> = std::collections::BTreeMap::new();
        for (f, t) in self.face.iter().zip(&self.thickness).filter(|(f, _)| **f != u32::MAX) {
            *faces.entry(*f).or_default() |= t.is_finite();
        }
        (faces.len(), faces.values().filter(|measured| **measured).count())
    }

    /// Why points were left unmeasured, in words, when some were for a reason other than having
    /// no normal or no hit there.
    #[must_use]
    pub fn not_measured(&self) -> Option<String> {
        if self.stopped {
            return Some("stopped before it was done; run Thickness Analysis again to measure the rest".to_string());
        }
        let (all, measured) = self.faces_measured();
        // Whatever the reason a face has none, a thin wall there is not in the result.
        let missed = if measured > 0 && measured < all {
            format!("; no point was measured on {} of the {all} faces, so a thin wall there can be missed", all - measured)
        } else {
            String::new()
        };
        if self.over_budget > 0 && self.unsettled > 0 {
            return Some(format!(
                "{} points were not measured to keep the analysis to about a second, and {} rolling-ball points did not settle within the iteration cap{missed}",
                self.over_budget, self.unsettled
            ));
        }
        if self.unsettled > 0 {
            return Some(format!("{} rolling-ball points did not settle within the iteration cap{missed}", self.unsettled));
        }
        (self.over_budget > 0).then(|| {
            let spread = if measured == 0 {
                ": no points were measured"
            } else if missed.is_empty() {
                ": the points measured are spread over every face, and each face is coloured from its own"
            } else {
                missed.as_str()
            };
            format!("{} points were not measured, to keep the analysis to about a second{spread}", self.over_budget)
        })
    }
}

thread_local! {
    /// Set on the window's thread of the desktop app ([`mark_window_thread`]).
    static WINDOW_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Mark the calling thread as the window's: long work asked for on it (a Thickness analysis's
/// measuring) is left to a worker, and only what is done is answered. The browser has no worker
/// threads: there the work stays where it is asked for (bounded as everywhere).
pub fn mark_window_thread() {
    if cfg!(not(target_arch = "wasm32")) {
        WINDOW_THREAD.with(|w| w.set(true));
    }
}

/// Whether the calling thread is the window's ([`mark_window_thread`]).
#[must_use]
pub fn on_window_thread() -> bool {
    WINDOW_THREAD.with(std::cell::Cell::get)
}

/// A face Isocurve Analysis shows: the body, the picked point on the face (its face is found
/// from it again whenever the body changes) and how many curves each way. View state only.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct IsoPick {
    pub body: String,
    pub at: Vec3,
    pub count: usize,
}

/// A face Control Net Analysis shows: the body, the picked point on the face (its face is found
/// from it again whenever the body changes) and what of its net is drawn. View state only.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct NetPick {
    pub body: String,
    pub at: Vec3,
    /// A marker at each control point.
    pub points: bool,
    /// The lines joining neighbouring control points.
    pub polygon: bool,
}

/// The picks and options for Curvature Comb Analysis. The sampled teeth belong to the
/// world state they were computed from, even when this view is saved and restored.
#[derive(Debug, serde::Serialize)]
pub struct CombView {
    pub picks: Vec<CombPick>,
    /// Teeth per curve.
    pub density: usize,
    /// The multiplier on the automatic scale.
    pub length: f64,
    /// A fixed comb length per unit curvature, in place of the automatic one.
    pub fixed_scale: Option<f64>,
    #[serde(skip)]
    sampled: std::sync::Mutex<Option<CombCache>>,
}

impl PartialEq for CombView {
    fn eq(&self, other: &Self) -> bool {
        self.picks == other.picks && self.density == other.density && self.length == other.length && self.fixed_scale == other.fixed_scale
    }
}

#[derive(Debug)]
struct CombCache {
    world: Option<Weak<solidcraft_doc::ModelState>>,
    // Face visibility can change while the placed model stays the same.
    face_visibility: Vec<(String, bool)>,
    reading: Arc<CombReading>,
}

/// The current curvature combs and any picks that could not be drawn.
#[derive(Debug)]
pub struct CombReading {
    /// The comb length per unit curvature the teeth are drawn at, shared by every comb.
    pub scale: f64,
    /// Each comb's teeth as (foot, tip), in world coordinates.
    pub teeth: Vec<Vec<[Vec3; 2]>>,
    curves: Vec<(String, f64)>,
    /// Where two of the curves meet end to end.
    joins: Vec<schema::sketch_inspect::CurveJoin>,
    pub issues: Vec<CombIssue>,
    notice: std::sync::atomic::AtomicBool,
}

/// A pick that could not be drawn and the reason, ready to format in the reader's language.
#[derive(Debug, PartialEq, Eq)]
pub struct CombIssue {
    message: &'static str,
    pick: String,
    reason: String,
}

/// A body by its definition name and occurrence path, and an edge or face on it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct CombBodyPick {
    body: String,
    /// Empty for a root body.
    path: Vec<u64>,
    name: Option<String>,
    /// Where it was picked, in the world, and the point of the edge or face there in the
    /// body's own frame.
    at: Vec3,
    local_at: Option<Vec3>,
}

/// A curve Curvature Comb Analysis shows, as it was picked (found again whenever it is drawn).
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CombPick {
    /// A sketch curve.
    Curve { sketch: u64, curve: String },
    /// A body edge.
    Edge { target: CombBodyPick },
    /// A face, combed along `count` iso curves each way.
    Face { target: CombBodyPick, count: usize },
}

impl CombPick {
    fn body_target_mut(&mut self) -> Option<&mut CombBodyPick> {
        match self {
            Self::Edge { target } | Self::Face { target, .. } => Some(target),
            Self::Curve { .. } => None,
        }
    }

    fn body_target(&self) -> Option<&CombBodyPick> {
        match self {
            Self::Edge { target } | Self::Face { target, .. } => Some(target),
            Self::Curve { .. } => None,
        }
    }
}

/// What a view shows of its design besides the camera: the section cut and the analyses. View
/// state only (not saved, not an undo step), so each view of a design keeps its own and they differ
/// while the design stays one. [`Session::inspect`] reads it and [`Session::set_inspect`] shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectState {
    // Retaining the snapshot makes document mutation change its copy-on-write identity.
    source: Arc<Document>,
    // The moves on show when the attached cuts were placed: they change without the document.
    moves: std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    pub colored_components: Option<()>,
    pub surface_types: bool,
    pub section: SectionState,
    pub analysis: Option<SurfaceAnalysis>,
    pub continuity: Vec<ContinuitySeam>,
    pub isocurves: Vec<IsoPick>,
    pub control_nets: Vec<NetPick>,
    pub comb: Option<Arc<CombView>>,
}

impl Session {
    /// What the session shows now: the section and the analyses.
    pub fn inspect(&self) -> InspectState {
        InspectState {
            source: self.doc.clone(),
            moves: self.pending_moves.clone(),
            colored_components: self.colored_components,
            surface_types: self.surface_types,
            section: self.section_state(),
            analysis: self.analysis,
            continuity: self.continuity.clone(),
            isocurves: self.isocurves.clone(),
            control_nets: self.control_nets.clone(),
            comb: self.comb.clone(),
        }
    }

    /// Show `state` in place of what is shown now.
    pub fn set_inspect(&mut self, state: InspectState) {
        let current = Arc::ptr_eq(&state.source, &self.doc);
        self.colored_components = state.colored_components;
        self.surface_types = state.surface_types;
        // Passive view swaps restore the complete cut without publishing a display edit or
        // changing the shared window's status ordering on every tile paint.
        let SectionState { planes, hidden, hatch, folder, slices, sources } = state.section;
        self.section_sources = sources;
        (self.section, self.section_hidden, self.section_hatch, self.section_folder, self.section_slices) = (planes, hidden, hatch, folder, slices);
        if !current || state.moves != self.pending_moves {
            self.sync_section_sources();
        }
        self.analysis = state.analysis;
        // Requested analysis survives an edit; sampled world geometry does not.
        self.continuity = if current { state.continuity } else { Vec::new() };
        self.isocurves = state.isocurves;
        self.control_nets = state.control_nets;
        self.comb = state.comb;
    }
}

impl SurfaceAnalysis {
    /// How a picture shades the faces for this analysis.
    /// [`Session::analysis_mode`] also resolves the build plate for the active view.
    pub fn mode(self) -> solidcraft_viewport::AnalysisMode {
        use solidcraft_viewport::AnalysisMode as M;
        match self {
            // Bars standing upright around the viewer, half white: the picture as it always was.
            SurfaceAnalysis::Zebra { stripes, light: None } => M::Zebra { stripes, direction: Vec3::new(0.0, 0.0, 1.0), width: 0.5 },
            SurfaceAnalysis::Zebra { stripes, light: Some(light) } => M::Isophotes { stripes, light },
            SurfaceAnalysis::Draft { pull, angle } => M::Draft { pull, angle },
            SurfaceAnalysis::Overhang { direction, angle, angle_tolerance_deg } => {
                let settings = solidcraft_feature_fabrication::overhang::Settings { direction, angle_deg: angle, angle_tolerance_deg };
                M::Overhang { direction, angle: settings.effective_angle_deg(), plate_level: None }
            }
            SurfaceAnalysis::Curvature { radius } => M::Curvature { radius },
            SurfaceAnalysis::Environment => M::Environment,
            SurfaceAnalysis::Access { dir } => M::Access { dir },
            // The values are the thickness negated ([`Session::thickness_map`]), so the thinnest
            // reads as the ramp's tight end (yellow) and the thickest as its flat end (navy).
            SurfaceAnalysis::Thickness { min, max, focus, .. } => {
                M::Thickness { low: -thickness_far(min, max), high: -min, clip_low: max.is_some(), focus }
            }
        }
    }
}

/// Where a Thickness analysis's colour ramp ends on the thick side (mm): its `max`, else twice its
/// `min`.
pub fn thickness_far(min: f64, max: Option<f64>) -> f64 {
    max.unwrap_or(2.0 * min)
}

/// Why a [`Session::provisional`] design refuses a command that would change, save or export it.
/// Whether the command `id` waits for the rebuild of a [`Session::provisional`] design (it is
/// refused there with [`PROVISIONAL_REFUSAL`], and the app runs it once the rebuild is in): every
/// command but the view's, what the document says of itself, and those that put another design
/// in its place. A view command that changes the design waits too: the rebuilt design replaces the
/// one shown, and the change would be lost with it (#45421).
pub fn waits_for_rebuild(id: &str) -> bool {
    let kept_in_the_design =
        matches!(id, "view.save" | "view.rename" | "view.delete" | "view.set_home" | "view.reset_home" | "view.frame" | "view.plane_size");
    !((id.starts_with("view.") && !kept_in_the_design)
        || matches!(id, "doc.info" | "document.inspect" | "document.revision" | "engine.commands" | "file.new" | "doc.open" | "doc.recover"))
}

pub const PROVISIONAL_REFUSAL: &str = "this design is still being rebuilt by this version of SolidCraft: it shows the model saved in its file, view only (no edits, picks, measurements or exports), until the rebuild is done";

const MAX_UNDO: usize = 200;
/// Maximum bytes of superseded STEP text and `SharedRecords` payloads retained across `Session::undo`
/// (payloads no longer shared with `self.doc`, deduplicated by `Arc` pointer).
const MAX_UNDO_SUPERSEDED_BYTES: usize = 512 * 1024 * 1024;
/// Minimum number of newest undo steps always preserved even when their superseded payloads exceed
/// [`MAX_UNDO_SUPERSEDED_BYTES`].
const MIN_UNDO_STEPS: usize = 4;

/// The sketch feature `f` holds, if it is a sketch. Read from the feature itself: a loop over the
/// features that looked each one up by id again (`Document::sketch`) searched the whole list per
/// feature, which in a design of thousands of features cost every command a few percent.
fn feature_sketch(f: &solidcraft_doc::Feature) -> Option<&solidcraft_sketch::Sketch> {
    match &f.kind {
        solidcraft_doc::FeatureKind::Sketch { sketch, .. } => Some(sketch),
        _ => None,
    }
}

fn has_dropped_link(sketch: &solidcraft_sketch::Sketch) -> bool {
    sketch.links.iter().any(|l| l.name_dropped)
}

fn doc_has_import_payload(doc: &Document) -> bool {
    doc.features.iter().any(|f| matches!(&f.kind, solidcraft_doc::FeatureKind::Import { step, records, .. } if !step.is_empty() || records.is_some()))
}

/// The import payloads of `doc`, in its features' order, as [`collect_doc_import_payloads`]
/// keys them: each STEP text by address and length (none when empty), each records by address.
/// Two designs with the same keys add the same payloads.
fn import_payload_keys(doc: &Document, out: &mut Vec<(Option<(usize, usize)>, Option<usize>)>) {
    out.clear();
    for feature in &doc.features {
        if let solidcraft_doc::FeatureKind::Import { step, records, .. } = &feature.kind {
            let step = (!step.is_empty()).then(|| (step.as_ptr() as usize, step.len()));
            out.push((step, records.as_ref().map(|records| Arc::as_ptr(records.as_arc()) as usize)));
        }
    }
}

fn collect_doc_import_payloads(
    doc: &Document,
    seen_steps: &mut std::collections::HashSet<(usize, usize)>,
    seen_records: &mut std::collections::HashSet<usize>,
) -> usize {
    let mut added = 0usize;
    for feature in &doc.features {
        if let solidcraft_doc::FeatureKind::Import { step, records, .. } = &feature.kind {
            if !step.is_empty() && seen_steps.insert((step.as_ptr() as usize, step.len())) {
                added = added.saturating_add(step.len());
            }
            if let Some(records) = records
                && seen_records.insert(Arc::as_ptr(records.as_arc()) as usize)
            {
                let bytes = solidcraft_kernel::records_digest(records).map_or(0, |d| d.bytes);
                added = added.saturating_add(bytes);
            }
        }
    }
    added
}

/// Undo steps that keep the model's evaluation, and as many redo steps
/// ([`Session::trim_step_evaluations`]).
const STEP_EVALUATIONS: usize = 2;
/// Checkpoints kept (the oldest go first).
const MAX_CHECKPOINTS: usize = 16;
const MAX_LOG: usize = 2000;

/// The libraries a session reads before the app gives it the user's places: the built-in library
/// alone. Scanned once per process and shared, since every new session starts with it.
fn built_in_libraries() -> std::sync::Arc<io::library::Libraries> {
    use io::library::{Libraries, Place, scan};
    use std::sync::{Arc, OnceLock};
    static BUILT_IN: OnceLock<Arc<Libraries>> = OnceLock::new();
    Arc::clone(BUILT_IN.get_or_init(|| Arc::new(Libraries::new(Arc::new(scan(&Place::BuiltIn)), None, Vec::new(), &[], &[]))))
}

impl Default for Session {
    fn default() -> Self {
        Session::new(Document::new("Untitled"))
    }
}

impl Session {
    /// A new, empty design called `name`, on the kernel designs run on
    /// ([`solidcraft_doc::kernel_stamp::RunsOn::for_new_designs`]). [`Session::default`] is for work of
    /// the program's own, such as a conversion, and stays on the program's kernel.
    #[must_use]
    pub fn new_design(name: &str) -> Self {
        let runs_on = solidcraft_doc::kernel_stamp::RunsOn::for_new_designs();
        Session::new(Document { runs_on, ..Document::new(name) })
    }

    /// A session on an in-memory document. For a document read from a file, use
    /// [`Self::opened_at`] so relative component links are resolved against that file.
    pub fn new(doc: Document) -> Self {
        Self::opened(doc, None)
    }

    /// A session on `doc` whose evaluation is the model its file kept (`saved`), when that is
    /// `doc`'s evaluation ([`Model::adopt`]); otherwise the timeline is evaluated.
    /// Use [`Self::opened_at`] when the document's file location is known.
    /// `SOLIDCRAFT_NO_MODEL_CACHE` set always evaluates.
    pub fn opened(doc: Document, saved: Option<&solidcraft_doc::SavedModel>) -> Self {
        Self::opened_validating(doc, saved, solidcraft_kernel::Validation::default())
    }

    /// [`Self::opened`], its features evaluated under `validation` ([`Session::set_validation`]).
    pub fn opened_validating(doc: Document, saved: Option<&solidcraft_doc::SavedModel>, validation: solidcraft_kernel::Validation) -> Self {
        Self::opened_healing_mode(doc, saved, validation, None, false, None)
    }

    /// A design given as text, on the kernel it is to run on. No file it names is read: a linked
    /// design kept without its bodies has none here.
    pub fn opened_from_text(doc: Document, validation: solidcraft_kernel::Validation) -> Self {
        cmd::opened_from_text(doc, validation)
    }

    /// [`Self::opened_validating`] for read-only linked-design loads: adopts a thinned cache's
    /// kept final state without re-evaluating omitted intermediate states when all soundness
    /// checks pass ([`Model::adopt_final_only`]).
    pub(crate) fn opened_validating_final_only(
        doc: Document,
        saved: Option<&solidcraft_doc::SavedModel>,
        validation: solidcraft_kernel::Validation,
    ) -> Self {
        Self::opened_healing_mode(doc, saved, validation, None, true, None)
    }

    /// [`Self::opened_validating`] with no saved model, for a design made from the one `from`
    /// evaluates, whose features keep their ids (Extract to File's new design): its imports are
    /// evaluated as their checks healed them in `from` ([`Model::take_import_heals`]).
    pub(crate) fn opened_taking_heals(doc: Document, validation: solidcraft_kernel::Validation, from: &Model) -> Self {
        Self::opened_healing_mode(doc, None, validation, Some(from), false, None)
    }

    /// [`Self::opened_validating`] with no saved model, sharing `from`'s evaluation cache
    /// ([`solidcraft_doc::EvalCache`]): the features `doc` has in common with what was evaluated
    /// through that cache aren't built again (a plugin checking one trial design after another).
    pub(crate) fn opened_sharing_cache(doc: Document, validation: solidcraft_kernel::Validation, from: &Model) -> Self {
        Self::opened_healing_mode(doc, None, validation, None, false, Some(from))
    }

    fn opened_healing_mode(
        mut doc: Document,
        saved: Option<&solidcraft_doc::SavedModel>,
        validation: solidcraft_kernel::Validation,
        heals: Option<&Model>,
        final_only: bool,
        cache: Option<&Model>,
    ) -> Self {
        // A design's font files are checked like its other paths before it is evaluated.
        solidcraft_io::vfs::install_checks();
        // The session keeps what is hidden (an undo step of its own); the design file carries it.
        let visibility = doc.take_visibility();
        // Likewise the choice to save without linked bodies: the session keeps it.
        let linked_bodies = !std::mem::take(&mut doc.linked_bodies_left_out);
        let mut doc = Arc::new(doc);
        // On the design's own kernel, its imports' reads too.
        let runs_on = doc.runs_on.clone();
        // A model saved under another check mode holds that mode's results: evaluated again.
        let taken = Self::saved_model_with_mode(&doc, saved, final_only).filter(|model| model.validation() == validation);
        // (a linked design read for its bodies alone draws no beads)
        let beads = saved.filter(|_| taken.is_some() && !final_only);
        let model = runs_on.run(|| match taken {
            Some(model) => model,
            None => {
                // Stored body names follow the numbering of the STEP reader that inserted each
                // file; this version's reader may number the bodies otherwise (#13382). The
                // reads are held so the evaluation doesn't read the files again.
                let _reads = cmd::realign_imports(Arc::make_mut(&mut doc));
                let mut model = Model::new();
                model.set_validation(validation);
                if let Some(from) = cache {
                    model.cache = from.cache.clone();
                }
                if let Some(from) = heals {
                    model.take_import_heals(from);
                }
                model.evaluate_shared(&doc);
                if cmd::piece_names::drop_unfit_pieces(&mut doc, &model) {
                    model.evaluate_shared(&doc);
                }
                model
            }
        });
        let session = Session { linked_bodies, ..Self::with_model(doc, visibility, model) };
        if let Some(saved) = beads {
            session.take_saved_beads(saved, session.model.recomputed == 0);
        }
        session
    }

    /// A session on `doc` whose model is the one another build computed for exactly this
    /// document (`saved`: its file's cache, or one an earlier build kept), taken as it is, ready
    /// to edit ([`solidcraft_doc::Model::adopt_from_another_build`]): nothing is evaluated. The
    /// window rebuilds it beside itself later ([`Session::settle_recheck`]). Gives `doc` back
    /// when the model cannot be taken (other features, another check mode or heal preference,
    /// faces it has by other numbers, or `SOLIDCRAFT_NO_MODEL_CACHE`).
    pub(crate) fn opened_from_another_build(
        doc: Document,
        saved: &solidcraft_doc::SavedModel,
        validation: solidcraft_kernel::Validation,
    ) -> std::result::Result<Self, Box<Document>> {
        Self::from_other_build_cache(doc, saved, validation, solidcraft_doc::Model::adopt_from_another_build)
    }

    fn from_other_build_cache(
        mut doc: Document,
        saved: &solidcraft_doc::SavedModel,
        validation: solidcraft_kernel::Validation,
        adopt: fn(&Document, &solidcraft_doc::SavedModel) -> solidcraft_doc::Result<solidcraft_doc::Model>,
    ) -> std::result::Result<Self, Box<Document>> {
        if solidcraft_geom::env::var_os("NO_MODEL_CACHE").is_some() || doc.faces_renumbered {
            return Err(Box::new(doc));
        }
        solidcraft_io::vfs::install_checks();
        let visibility = doc.take_visibility();
        let linked_bodies = !std::mem::take(&mut doc.linked_bodies_left_out);
        let doc = Arc::new(doc);
        let model = adopt(&doc, saved)
            .map_err(|e| log::info!("another build's model is not taken: {e}"))
            .ok()
            .filter(|model| model.validation() == validation && model.heals() == solidcraft_kernel::heals_tolerance_defects());
        match model {
            Some(model) => {
                let session = Session { linked_bodies, ..Self::with_model(doc, visibility, model) };
                session.take_saved_beads(saved, false);
                Ok(session)
            }
            None => {
                let mut doc = Arc::try_unwrap(doc).unwrap_or_else(|doc| (*doc).clone());
                doc.set_visibility(visibility);
                doc.linked_bodies_left_out = !linked_bodies;
                Err(Box::new(doc))
            }
        }
    }

    /// `doc` as the model cache another build computed for it (`stale`) has it, without
    /// evaluating anything: a [`Session::provisional`] design, read only, to show while this
    /// build evaluates `doc`. Every feature's saved result when this build takes them (the same
    /// fingerprints), else only the model's final state ([`Model::showing`]: a version that
    /// fingerprints features otherwise). `None` when neither can be read, or showing it would
    /// need an evaluation first.
    pub fn provisional_from(doc: Document, stale: &solidcraft_doc::SavedModel) -> Option<Self> {
        let session = Self::provisional_with(doc, |doc| match Model::adopt(doc, stale) {
            Ok(model) => Some(model),
            Err(e) => {
                log::info!("the stale model's features are not taken ({e}); its final state is shown");
                Self::final_state_of(doc, stale)
            }
        })?;
        // (only a picture, never edited: its beads are shown as they were saved)
        session.take_saved_beads(stale, true);
        Some(session)
    }

    /// A view-only session showing only the final state of `saved`, a model nothing vouches for
    /// (a signed file's cache, which its signature does not cover): none of its features'
    /// results is taken, so nothing of it can reach the design's model.
    pub fn provisional_showing(doc: Document, saved: &solidcraft_doc::SavedModel) -> Option<Self> {
        let session = Self::provisional_with(doc, |doc| Self::final_state_of(doc, saved))?;
        session.take_saved_beads(saved, true);
        Some(session)
    }

    fn final_state_of(doc: &Document, saved: &solidcraft_doc::SavedModel) -> Option<Model> {
        Some(Model::showing(doc, saved.final_state().map_err(|e| log::info!("the saved model is not shown: {e}")).ok()?))
    }

    fn provisional_with(mut doc: Document, model: impl FnOnce(&Document) -> Option<Model>) -> Option<Self> {
        if solidcraft_geom::env::var_os("NO_MODEL_CACHE").is_some() {
            return None;
        }
        solidcraft_io::vfs::install_checks();
        let visibility = doc.take_visibility();
        let linked_bodies = !std::mem::take(&mut doc.linked_bodies_left_out);
        let doc = Arc::new(doc);
        let model = model(&doc)?;
        // Settling fold sides and extension edges, or naming a feature's sheet, evaluates: not for
        // a picture of the saved model.
        if doc.with_settled_sheet_picks(&model).is_some() || doc.with_sheet_bodies(&model).is_some_and(|(_, names)| names) {
            return None;
        }
        let mut session = Session { linked_bodies, ..Self::with_model(doc, visibility, model) };
        session.provisional = true;
        session.read_only = true;
        Some(session)
    }

    /// Why a command is refused in a [`Session::provisional`] design, or `None` when it may run.
    /// Only looking at it runs: the view's commands that change nothing in the design, what the
    /// document says of itself, and the commands that put another design in its place. Everything else (an edit, a save, an
    /// export, a pick, a measurement, a plugin) would act on bodies this build did not compute.
    pub(crate) fn provisional_refusal(&self, spec: &CommandSpec) -> Option<EngineError> {
        if !self.provisional {
            return None;
        }
        waits_for_rebuild(spec.id).then(|| EngineError::Refused { cmd: spec.id.to_string(), reason: PROVISIONAL_REFUSAL.into() })
    }

    /// The model `doc`'s file kept, when it is `doc`'s evaluation and the cache is not turned off.
    /// A model evaluated with the tolerance heal preference ([`solidcraft_kernel::heals_tolerance_defects`])
    /// set the other way holds other results (its imports healed or as read, Repair healing first
    /// or not): evaluated again.
    pub(crate) fn saved_model(doc: &Arc<Document>, saved: Option<&solidcraft_doc::SavedModel>) -> Option<Model> {
        Self::saved_model_with_mode(doc, saved, false)
    }

    fn saved_model_with_mode(doc: &Arc<Document>, saved: Option<&solidcraft_doc::SavedModel>, final_only: bool) -> Option<Model> {
        saved
            .filter(|_| solidcraft_geom::env::var_os("NO_MODEL_CACHE").is_none())
            .and_then(|saved| {
                let adopted = if final_only { Model::adopt_final_only(doc, saved) } else { Model::adopt(doc, saved) };
                adopted.map_err(|e| log::info!("the saved model is not used: {e}")).ok()
            })
            .filter(|model| model.heals() == solidcraft_kernel::heals_tolerance_defects())
    }

    /// `doc` with what an older design left its sheet metal features to decide settled, and `model`
    /// evaluated on it: each feature that took its sheet by the sheets' order names the body it
    /// took where its pick would not find it ([`Document::with_sheet_bodies`]), and each fold that
    /// keeps no side of its line that stays is given the side it folds now, which stays from then
    /// on, wherever the fold's line moves. A numbered pick of an extension gets the lasting name of
    /// the edge it is now ([`Document::with_settled_sheet_picks`]). As they are where there is none.
    fn with_sheet_choices(mut doc: Arc<Document>, mut model: Model) -> (Arc<Document>, Model) {
        if let Some((settled, names)) = doc.with_sheet_bodies(&model) {
            doc = Arc::new(settled);
            if names {
                model.evaluate_shared(&doc);
            }
        }
        if let Some(settled) = doc.with_settled_sheet_picks(&model) {
            doc = Arc::new(settled);
            model.evaluate_shared(&doc);
        }
        (doc, model)
    }

    /// A session on `doc` evaluated as `model`, with what it hides. A design opened from before
    /// folds kept which side stays and extensions their edge, or before a feature found its sheet
    /// by its pick, has those settled first ([`Self::with_sheet_choices`]), and one from before
    /// patterns kept their copies' places stores them, before a count changes ([`Self::keep_copy_places`]).
    pub(crate) fn with_model(doc: Arc<Document>, visibility: Visibility, model: Model) -> Self {
        let (mut doc, mut model) = Self::with_sheet_choices(doc, model);
        let places = pattern_names::places_to_keep(&doc, &model);
        if !places.is_empty() {
            let keep = model.pinned_prefix(&doc, &[]);
            pattern_names::store_places(&mut doc, places);
            model.refingerprint_shared(&doc, keep);
        }
        cmd::old_sections::keep_faces(&mut doc, &mut model);
        let document_id = solidcraft_doc::ids::new_document_id();
        let design_state = Arc::downgrade(&doc);
        let issued_ids = doc.next_id;
        let mut session = Session {
            stop: Default::default(),
            weld_on_held: None,
            is_copy: false,
            copied_at: StepId::next(),
            parameter_edits: Default::default(),
            stamp_as: None,
            background_checks: false,
            answers_import_checks: true,
            import_check_wait_limit: None,
            defer_edit_refresh: false,
            deferred_edits: Vec::new(),
            deferred_dirty: false,
            deferred_moves: false,
            saved: doc.clone(),
            forms_prototype: None,
            doc,
            model,
            undo: Vec::new(),
            redo: Vec::new(),
            redo_watch: None,
            redefining: None,
            construct_only: false,
            keep_failed_features: false,
            active_sketch: None,
            sketching_view: None,
            view_context: ViewContext::default(),
            sketch_finish_events: Default::default(),
            numbered_views: Vec::new(),
            sketch_finish_sequence: 0,
            sketch_finish_pending: false,
            leaves_evaluation: &[],
            sketch_by_person: None,
            edit_source_sketch: None,
            prepared_edit_source: None,
            edit_entry_depth: 0,
            editing: false,
            sheet_holds: Default::default(),
            edit_start_sequence: 0,
            prepared_edit_intent: None,
            active_sheet_sketch: None,
            open_drawing: None,
            drawing_files: std::collections::BTreeMap::new(),
            own_file_save: None,
            saved_to_another_file: false,
            save_extension: None,
            model_focus: false,
            sketch_entry: None,
            mode: None,
            feature_edit_sketch: None,
            selection: Vec::new(),
            selection_all_bodies: false,
            path: None,
            source_path: None,
            ids: solidcraft_doc::ids::IdSource::from_entropy(),
            issued_ids,
            uid: NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            checkpoint_list: NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            disk: None,
            read_only: false,
            read_only_on_disk: false,
            provenance_chain: None,
            provenance: None,
            signing_allowed: false,
            screen_pictures: Arc::default(),
            user_named: false,
            open_preview: None,
            open_stale: None,
            recheck: None,
            rebuilds_taken: Vec::new(),
            kept_watch: Default::default(),
            provisional: false,
            log: Vec::new(),
            revision: 1,
            visibility_revision: 0,
            browser_stamp: [0; 7],
            document_id,
            design_revision: solidcraft_doc::ids::new_design_revision(),
            design_state,
            followed: None,
            auto_project: true,
            project_construction: false,
            disabled_plugins: Default::default(),
            plugin_limits: plugin::default_host_limits(),
            plugin_state: plugin::AppState::for_process(),
            generators_dir: None,
            plugin_forms_interactive: false,
            libraries: built_in_libraries(),
            library_picks: Default::default(),
            param_check: schema::ParamCheck::Off,
            declared_overlaps: Vec::new(),
            easyprint_upload: None,
            keep_print_faces: true,
            keep_step_evaluations: true,
            appearance_library: None,
            linked_bodies: true,
            live_links: None,
            live_drag: false,
            active_component: 0,
            active_occurrence_path: None,
            pending_moves: Default::default(),
            pending_move_records: Vec::new(),
            pending_joint_bases: Default::default(),
            last_capture_state: None,
            exploded: Default::default(),
            exploded_view: None,
            pending_poses: None,
            config_baseline: None,
            study_model_baseline: None,
            row_models: Vec::new(),
            row_failures: std::collections::BTreeMap::new(),
            row_checks: std::collections::BTreeMap::new(),
            kept_sketches: Vec::new(),
            drag_preview: None,
            play_preview: None,
            world_cache: Default::default(),
            weld_beads: Default::default(),
            late_ties: Default::default(),
            overhang_plate: Default::default(),
            joints_settled: None,
            stood: None,
            cam_tables_settled: None,
            joint_issues: Default::default(),
            joint_param_cycle: None,
            joint_value_hold: None,
            joint_unsettled_now: false,
            joint_unsettled_start: false,
            joint_cycle_refused: false,
            joint_release_refused: false,
            joint_hold_pushed: false,
            joint_hold_superseded: Vec::new(),
            joint_issues_known: false,
            hold_after_body_move: std::collections::BTreeSet::new(),
            copies_made: Default::default(),
            names_pinned: None,
            names_in_file: None,
            noted_patterns: Default::default(),
            occurrence_visibility_cache: Default::default(),
            opacity_cache: Default::default(),
            opacity_base: Default::default(),
            disabled_cache: Default::default(),
            swap_memory: None,
            bodies_hidden_together: Default::default(),
            design_hidden_cache: Default::default(),
            visibility_index_cache: Default::default(),
            consumed_sketches_cache: Default::default(),
            hardware_holes_cache: Default::default(),
            made_bodies: MadeBodies::new(),
            piece_axes_asked: Default::default(),
            split_picks_asked: Default::default(),
            removed_later_cache: Default::default(),
            occurrence_bodies_cache: Default::default(),
            placement_index_cache: Default::default(),
            dirty_cache: Default::default(),
            clearance_cache: Default::default(),
            cut_faces: Default::default(),
            interference_cache: Default::default(),
            mesh_checks: Default::default(),
            measured_cache: Default::default(),
            body_renames: Vec::new(),
            body_name_change: None,
            contact_meshes: Default::default(),
            contact_clear: Default::default(),
            doc_generation: 0,
            carried_layout: None,
            history_traversals: 0,
            clipboard: Vec::new(),
            copied_profiles: Default::default(),
            clipboard_ups: Default::default(),
            clipboard_picks: Default::default(),
            clipboard_splits: Default::default(),
            clipboard_names: Default::default(),
            clipboard_splits_own: Default::default(),
            clipboard_doc: None,
            sketch_clipboard: None,
            appearance_clipboard: None,
            foreign_copy: None,
            section: Vec::new(),
            section_hidden: Vec::new(),
            section_folder: None,
            section_slices: Default::default(),
            section_sources: Default::default(),
            section_hatch: true,
            colored_components: None,
            surface_types: false,
            analysis: None,
            continuity: Vec::new(),
            isocurves: Vec::new(),
            control_nets: Vec::new(),
            comb: None,
            thickness: Default::default(),
            thickness_kept_count: Default::default(),
            thickness_request: 0,
            thickness_limits: [None, None, None],
            status_order: Vec::new(),
            status_activation: Vec::new(),
            single_surface_analysis: true,
            latest_analysis: None,
            checkpoints: Vec::new(),
            next_checkpoint: 1,
            replacements: 0,
            saved_visibility: visibility.clone(),
            scratch_visibility: None,
            scratch_doc: None,
            opened_import: None,
            visibility,
            camera: None,
            view_up_axis: Default::default(),
            render_camera: None,
            render_viewport: None,
            render_jobs: Default::default(),
            dimension_values: Default::default(),
            drawing_scenes: Default::default(),
            evaluations: 0,
            #[cfg(test)]
            body_name_passes: 0,
            refreshed_doc: None,
            motion_traces: Default::default(),
            last_link_stamps: Default::default(),
            command_check: None,
            crash_journal: false,
            crash_compute: None,
            #[cfg(feature = "usage-stats")]
            count_usage: false,
        };
        session.keep_uncaptured_drives_on_open();
        session.stood = session.placed_by_welds_and_joints();
        // A design saved with a joint driven away from its captured value opens with its parts
        // there. Put back, they are where the timeline starts from: evaluated again, the model is
        // the design's, and its cache can be saved (#32931).
        if session.sync_capture_position_state() {
            session.model.evaluate_shared(&session.doc);
            session.sync_capture_position_state();
        }
        // Opening solves nothing, but where that replayed a captured move of a part its joints put
        // back, they do so now: later on, where the parts welded to it belong is no longer known.
        if session.stood.as_ref().is_some_and(|stood| !same_placements(stood, &session.doc)) {
            session.solve_joints();
        }
        session.stood = None;
        session.refresh_section_attachments();
        session.saved = session.doc.clone();
        session.assume_rows_checked();
        session.note_body_origins();
        session
    }

    /// Become `fresh` (another design opened, recovered or started), keeping the settings that
    /// are the user's rather than the design's: `auto_project` is a preference (#680).
    /// Checkpoints survive too: a batch that failed after `file.new` or `doc.open` goes back
    /// from the checkpoint it took before its first step, and that checkpoint belongs to the
    /// design before the batch, which is what the batch promised (#3242). The design's file is
    /// kept with them, so a design gone back to saves there again (docs/mcp.md).
    pub fn replace_design(&mut self, fresh: Session) {
        drop(self.replace_design_keeping_old(fresh));
    }

    /// [`Session::replace_design`], handing back the design that left (stopped, as there), so a
    /// caller that must not wait for its memory to be freed can free it elsewhere.
    #[must_use = "the design that left is freed when this is dropped"]
    pub fn replace_design_keeping_old(&mut self, fresh: Session) -> Session {
        // Nothing still computing for the design that leaves has anywhere to go. A copy leaves
        // the design it came from going, and its token with it.
        if !self.is_copy {
            self.stop_computing();
        }
        if self.forms_prototype.is_some() || fresh.forms_prototype.is_some() {
            self.remember_form_at_checkpoints();
        }
        let auto_project = self.auto_project;
        let project_construction = self.project_construction;
        let validation = self.validation();
        let single_surface_analysis = self.single_surface_analysis;
        let disabled_plugins = self.disabled_plugins.clone();
        let plugin_limits = self.plugin_limits;
        let mut plugin_state = self.plugin_state.clone();
        // A file the design that comes in was opened from named for Update Links stays the user's
        // choice (a KiCad board opened with `doc.open`).
        plugin_state.linked_files.extend(fresh.plugin_state.linked_files.iter().cloned());
        for package in plugin_state.panels.values_mut() {
            for data in package.data.values_mut() {
                *data = Default::default();
            }
        }
        plugin_state.ui_caller = None;
        let libraries = std::sync::Arc::clone(&self.libraries);
        let library_picks = std::sync::Arc::clone(&self.library_picks);
        let param_check = self.param_check;
        let easyprint_upload = self.easyprint_upload.take();
        let keep_print_faces = self.keep_print_faces;
        let keep_step_evaluations = self.keep_step_evaluations;
        let appearance_library = self.appearance_library.take();
        let render_viewport = self.render_viewport.clone();
        let render_jobs = self.render_jobs.scratch();
        self.remember_file_at_checkpoints();
        let mut checkpoints = std::mem::take(&mut self.checkpoints);
        let checkpoint_list = self.checkpoint_list;
        for checkpoint in &mut checkpoints {
            checkpoint.strip_evaluations();
        }
        let next_checkpoint = self.next_checkpoint;
        let ids = self.ids.clone();
        // The design on screen stays journaled for crash reports at once, not from the app's
        // next frame, so commands sent right after `doc.open` or `file.new` are kept.
        let crash_journal = self.crash_journal;
        let crash_compute = self.crash_compute.take();
        #[cfg(feature = "usage-stats")]
        let count_usage = self.count_usage;
        let replacements = self.replacements.wrapping_add(1);
        let command_check = self.command_check.take();
        let previous_doc = self.doc.clone();
        let hidden = self.visibility != fresh.visibility;
        let redo_watch = self.redo_watch.take();
        let old = std::mem::replace(self, fresh);
        self.crash_journal = crash_journal;
        self.crash_compute = crash_compute;
        #[cfg(feature = "usage-stats")]
        {
            self.count_usage = count_usage;
        }
        self.command_check = command_check;
        self.auto_project = auto_project;
        self.project_construction = project_construction;
        // The user's, like `auto_project`: the commands that open a design evaluate it under it
        // already (`Session::opened_validating`).
        self.set_validation(validation);
        self.set_single_surface_analysis(single_surface_analysis);
        self.disabled_plugins = disabled_plugins;
        self.plugin_limits = plugin_limits;
        self.plugin_state = plugin_state;
        self.plugin_state.link_changes = Default::default();
        self.plugin_state.link_reads = Default::default();
        self.plugin_state.link_read_source = Default::default();
        self.libraries = libraries;
        self.library_picks = library_picks;
        self.param_check = param_check;
        self.easyprint_upload = easyprint_upload;
        self.keep_print_faces = keep_print_faces;
        self.keep_step_evaluations = keep_step_evaluations;
        self.appearance_library = appearance_library;
        self.render_viewport = render_viewport;
        self.render_jobs = render_jobs;
        self.checkpoints = checkpoints;
        self.checkpoint_list = checkpoint_list;
        self.next_checkpoint = next_checkpoint;
        self.replacements = replacements;
        self.ids = ids;
        self.redo_watch = redo_watch;
        self.note_redo_changes(&previous_doc, hidden, false);
        old
    }

    /// Object ids from `seed` from here on, as a replay of a session whose ids stood there
    /// (`replay.json`'s `ids`) gives.
    pub fn seed_ids(&mut self, seed: u64) {
        self.ids = solidcraft_doc::ids::IdSource::seeded(seed);
    }

    /// The token over the work running off the window thread for this design, on any of its
    /// copies: a job started from a copy runs [`solidcraft_kernel::Stop::within`] it.
    pub fn stop_token(&self) -> solidcraft_kernel::Stop {
        self.stop.clone()
    }

    /// This design is going away: the work still computing for it stops at the kernel's next
    /// check, and its results go nowhere (they are only ever for this design's evaluation cache).
    /// A kernel call that doesn't check runs to its end, on a kernel of its own, holding up nothing.
    pub fn stop_computing(&self) {
        self.stop.stop();
    }

    /// Everything this design does when it is let go that must not wait: its work stops, its
    /// renders are cancelled and its model rebuild is dropped. What is left is only memory, which
    /// may be freed later, on another thread.
    pub fn release_for_close(&mut self) {
        self.stop_computing();
        drop(std::mem::take(&mut self.render_jobs));
        drop(self.recheck.take());
    }

    /// Install (or with `None` remove) the check [`Session::execute`] runs before every command,
    /// for an app that embeds the engine and decides which commands may run. A refusal comes back
    /// as [`EngineError::Refused`] and leaves the session as it was.
    pub fn set_command_check(&mut self, check: Option<CommandCheck>) {
        self.command_check = check;
    }

    /// The check installed with [`Session::set_command_check`], to hand on to another session.
    pub fn command_check(&self) -> Option<CommandCheck> {
        self.command_check.clone()
    }

    /// Ask the host's check, if any, whether `spec` may run with `params`. A check that panics
    /// refuses the command as an internal error instead of taking the session down.
    pub fn check_command(&self, spec: &CommandSpec, params: &Value) -> Result<()> {
        let Some(check) = &self.command_check else { return Ok(()) };
        // The check sees the parameters as the command will (no parameters: an empty object).
        let empty = Value::Object(Default::default());
        let params = if params.is_null() { &empty } else { params };
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(spec.id, params, self))) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(reason)) => Err(EngineError::Refused { cmd: spec.id.to_string(), reason }),
            Err(_) => Err(EngineError::Internal(spec.id.to_string(), "the host's command check failed".into())),
        }
    }

    /// The viewport cue participates in undo and swap snapshots but has no file contents.
    fn visibility_differs(&self) -> bool {
        let saved = &self.saved_visibility;
        if self.visibility.swapped == saved.swapped {
            return self.visibility != *saved;
        }
        // A swap normally changed the bodies or placements. Compare those before copying
        // a potentially large saved view just to disregard the cue.
        self.visibility.hidden_bodies != saved.hidden_bodies
            || self.visibility.hidden_occurrences != saved.hidden_occurrences
            || self.visibility != Visibility { swapped: self.visibility.swapped, ..saved.clone() }
    }

    /// The design has changes not in its file: in the document, in what is hidden, or a
    /// component moved and not captured yet (#9736).
    pub fn is_dirty(&self) -> bool {
        self.forms_prototype.is_some() || self.document_differs() || self.visibility_differs() || self.moved_uncaptured()
    }

    /// A replay also needs pending Form tool commands. Autosave describes
    /// the accepted draft, while the current editor includes the tool preview.
    fn form_replay_revision(&self) -> Option<((u64, u64), [u64; 3], bool)> {
        self.forms_prototype.as_ref().map(|form| (form.source_revision(), forms_prototype::draft::revision(form), form.has_tool_preview()))
    }

    /// The design is a STEP, IGES or mesh file just opened (`doc.open`) and not changed since:
    /// not saved as a design yet, so [`Session::is_dirty`], but closing it loses nothing the file
    /// doesn't hold, and its tab closes without asking (#15111).
    pub fn unchanged_import(&self) -> bool {
        self.path.is_none()
            && self.opened_import.as_ref().is_some_and(|opened| Arc::ptr_eq(opened, &self.doc) || **opened == *self.doc)
            && !self.visibility_differs()
            && !self.moved_uncaptured()
            && self.forms_prototype.is_none()
    }

    /// Remember the design as `doc.open` just made it from another kind of file.
    pub(crate) fn opened_from_import(&mut self) {
        self.opened_import = Some(self.doc.clone());
    }

    /// A component was moved and its position not captured yet (#9736). The placements of an
    /// exploded view shown are not such a move: they last only while it is shown.
    pub fn moved_uncaptured(&self) -> bool {
        !self.uncaptured_moves().is_empty() && !cmd::motion::shows_exploded_view(self)
    }

    /// Number of non-rigid joints whose current pose/expressions differ from their captured (or
    /// pre-drive baseline) pose and are not yet captured into the timeline.
    pub fn uncaptured_joint_count(&self) -> usize {
        let has_non_rigid = self.doc.assembly.joints.iter().any(|j| j.kind != solidcraft_doc::joints::JointKind::Rigid);
        if !has_non_rigid && self.pending_joint_bases.is_empty() {
            return 0;
        }
        let current_joints = solidcraft_doc::joints::joint_values(&self.doc.assembly);
        let resolved_joints = self.doc.has_capture_position_timeline().then(|| self.model.resolved_joints());
        let mut count = 0usize;
        for j in self.doc.assembly.joints.iter().filter(|j| j.kind != solidcraft_doc::joints::JointKind::Rigid) {
            if self.pending_joint_bases.contains_key(&j.id) {
                count += 1;
                continue;
            }
            let Some(captured) = &j.captured else { continue };
            let dofs = j.kind.dofs().len();
            let mut q = current_joints.get(&j.id).cloned().unwrap_or_else(|| j.values.clone());
            q.resize(dofs, 0.0);
            let mut e = normalize_joint_exprs(&j.exprs.values, dofs);
            for (i, slot) in e.iter_mut().enumerate() {
                if self.doc.assembly.links.iter().any(|l| (l.b, l.ib) == (j.id, i)) {
                    *slot = None;
                }
            }
            let exprs = normalize_joint_exprs(&e, dofs);
            let prev_exprs: Vec<Option<String>> = if let Some(cj) = resolved_joints.and_then(|m| m.get(&j.id)) {
                normalize_joint_exprs(&cj.exprs, dofs)
            } else if j.base_values.is_none() {
                exprs.clone()
            } else {
                Vec::new()
            };
            if captured != &q || exprs != prev_exprs {
                count += 1;
            }
        }
        count
    }

    /// Count of uncaptured component moves (excluding an active exploded view) plus uncaptured
    /// driven joints.
    pub fn uncaptured_position_count(&self) -> usize {
        let moves = if self.moved_uncaptured() { self.uncaptured_moves().len() } else { 0 };
        moves + self.uncaptured_joint_count()
    }

    /// Whether any component move or driven joint has not been captured yet (excluding an active
    /// exploded view).
    pub fn has_uncaptured_positions(&self) -> bool {
        self.moved_uncaptured() || self.uncaptured_joint_count() > 0
    }

    /// The document is not the one its file holds: compared once per pair of documents and
    /// revision ([`DirtyAnswer`]).
    fn document_differs(&self) -> bool {
        if Arc::ptr_eq(&self.doc, &self.saved) {
            return false;
        }
        let Ok(mut answer) = self.dirty_cache.lock() else { return *self.doc != *self.saved };
        let same = |a: &DirtyAnswer| a.revision == self.revision && Arc::ptr_eq(&a.doc, &self.doc) && Arc::ptr_eq(&a.saved, &self.saved);
        if let Some(a) = answer.as_ref().filter(|a| same(a)) {
            return a.differs;
        }
        let differs = *self.doc != *self.saved;
        *answer = Some(DirtyAnswer { revision: self.revision, doc: self.doc.clone(), saved: self.saved.clone(), differs });
        differs
    }

    /// Let the unsaved-changes answer go, with the documents it holds.
    pub(crate) fn forget_dirty_answer(&self) {
        if let Ok(mut answer) = self.dirty_cache.lock() {
            *answer = None;
        }
    }

    pub fn mark_saved(&mut self) {
        self.forget_dirty_answer();
        self.saved = self.doc.clone();
        self.saved_visibility = self.visibility.clone();
    }

    /// The user chose to discard this design's unsaved changes as the app quits: those in the
    /// document, component moves not captured yet and an active Form. Nothing is left to keep
    /// for recovery.
    pub fn discard_unsaved(&mut self) {
        self.clear_pending_moves();
        self.forms_prototype = None;
        self.mark_saved();
    }

    /// The drawing `id` was just written to a drawing file of its own (`drawing.save_file`): whether
    /// the design's file holds it too, until the design is saved again. When it doesn't (a drawing
    /// made since), it is no change to save: its file holds it.
    pub(crate) fn drawing_kept_in_its_file(&mut self, id: u64) -> bool {
        if self.saved.drawing(id).is_some() {
            return true;
        }
        if let Some(drawing) = self.doc.drawing(id).cloned() {
            self.forget_dirty_answer();
            Arc::make_mut(&mut self.saved).put_drawing(drawing);
        }
        false
    }

    /// Put `drawing`, read from a drawing file of its own, in the design without making it a
    /// change to save: the file holds it already (`drawing.open_file`).
    pub(crate) fn join_saved_drawing(&mut self, drawing: Arc<solidcraft_doc::drawing::Drawing>) {
        let unchanged = !self.document_differs();
        self.doc_mut().put_drawing(drawing.clone());
        self.forget_dirty_answer();
        if unchanged {
            self.saved = self.doc.clone();
        } else {
            Arc::make_mut(&mut self.saved).put_drawing(drawing);
        }
    }

    /// The name Save As offers for the design's file, without its extension: the name of the
    /// file it was opened from or last saved to, unless the design has been renamed since, and
    /// the design's own name otherwise. The name stored in a file need not be the file's: a
    /// design named `Plate` saved as `Plate-a.sc` and copied to `Plate-b.sc` is `Plate` in both,
    /// and offering `Plate.sc` for each invites replacing one file with the other (#8329).
    pub fn save_as_name(&self) -> String {
        let stem = self.path.as_deref().and_then(|p| std::path::Path::new(p).file_stem()).map(|s| s.to_string_lossy().trim().to_string());
        match stem {
            Some(stem) if !stem.is_empty() && self.doc.name == self.saved.name => stem,
            _ => self.doc.name.clone(),
        }
    }

    pub fn render_backend(&self) -> render::BackendDescriptor {
        let mut backend = render::builtin_backend();
        if let Some(viewport) = &self.render_viewport {
            backend.executors.push((**viewport).clone());
        }
        if let Some(executor) = &self.render_jobs.descriptor {
            let mut executor = executor.clone();
            executor.availability = image_host_availability(self.render_jobs.host.as_ref(), &executor.id);
            backend.executors.push(executor);
        }
        if let Some(raytrace) = render_jobs::cpu_raytrace_descriptor(self.render_jobs.host.as_ref()) {
            backend.executors.push(raytrace);
        }
        for (host, descriptor) in &self.render_jobs.additional {
            let mut descriptor = descriptor.clone();
            descriptor.availability = image_host_availability(Some(host), &descriptor.id);
            backend.executors.push(descriptor);
        }
        backend
    }

    pub fn render_viewport(&self) -> Option<&render::ExecutorDescriptor> {
        self.render_viewport.as_deref()
    }

    /// Installed hosts supply pure metadata; document commands cannot invent a device.
    pub fn set_render_viewport(&mut self, viewport: Option<render::ExecutorDescriptor>) -> Result<()> {
        if self.render_viewport.as_deref() == viewport.as_ref() {
            return Ok(());
        }
        if let Some(executor) = &viewport {
            if executor.id.as_str() == "cpu-raytrace" {
                return Err(EngineError::Other("cpu-raytrace is reserved for the native CPU raytrace integrator".into()));
            }
            if executor.profiles.is_empty() || executor.profiles.iter().any(|p| p.operation != render::RenderOperation::Viewport) {
                return Err(EngineError::Other("host viewport executor must contain only viewport profiles".into()));
            }
            let mut backend = render::builtin_backend();
            if let Some(executor) = &self.render_jobs.descriptor {
                backend.executors.push(executor.clone());
            }
            if let Some(raytrace) = render_jobs::cpu_raytrace_descriptor(self.render_jobs.host.as_ref()) {
                backend.executors.push(raytrace);
            }
            backend.executors.extend(self.render_jobs.additional.iter().map(|(_, d)| d.clone()));
            backend.executors.push(executor.clone());
            // Resolution validates the whole registry, including duplicate executor IDs.
            let request = render::RenderRequest {
                backend: None,
                mode: render::RenderMode::Preview,
                operation: render::RenderOperation::Image,
                width: 1,
                height: 1,
                format: Some(render::RenderFormat::Png),
                features: Vec::new(),
                policy: Default::default(),
            };
            render::resolve_request(&[backend], &request).map_err(|e| EngineError::Other(e.to_string()))?;
        }
        self.render_viewport = viewport.map(Arc::new);
        Ok(())
    }

    /// An undo or document replacement cannot leave an edit aimed at another owner.
    pub(crate) fn prune_sheet_sketch_edit(&mut self) {
        if self.active_sheet_sketch.as_ref().is_some_and(|entry| {
            (entry.view.is_none() && self.open_drawing != Some(entry.drawing))
                || self.checked_sheet_sketch_owner(&self.view_context, Some(entry), &self.doc).is_err()
                || self
                    .doc
                    .drawing(entry.drawing)
                    .and_then(|drawing| drawing.sheet_sketch(entry.sketch))
                    .is_none_or(|record| record.owner != entry.owner)
        }) {
            self.active_sheet_sketch = None;
        }
    }

    /// The design as its current file holds it: what is hidden, what its dimensions last read and
    /// its links relative to that file.
    pub fn design(&self) -> std::borrow::Cow<'_, Document> {
        self.design_at(self.path.as_deref())
    }
    /// The design has changes not in its file (a recovered design).
    pub fn mark_unsaved(&mut self) {
        self.saved = Arc::new(Document::new(""));
    }

    pub fn echo(&mut self, s: impl Into<String>) {
        self.log.push(s.into());
        if self.log.len() > MAX_LOG {
            let n = self.log.len() - MAX_LOG;
            self.log.drain(..n);
        }
    }

    /// Let the used sketches' set go before an edit in place: it holds the document weakly, and
    /// `Arc::make_mut` would move a weakly held document to a new address.
    fn forget_consumed_sketches(&self) {
        if let Ok(mut cache) = self.consumed_sketches_cache.lock() {
            *cache = None;
        }
    }

    /// Let the hardware holes' list go before an edit in place: it holds the document weakly too.
    fn forget_hardware_holes(&self) {
        if let Ok(mut cache) = self.hardware_holes_cache.lock() {
            *cache = None;
        }
    }

    /// The marker an active temporary sketch edit returns to. `Some(None)` means the end of
    /// the timeline; `None` means this sketch was opened without a temporary rollback.
    pub fn sketch_restore_marker(&self) -> Option<Option<usize>> {
        self.sketch_entry.as_ref().filter(|entry| Some(entry.sketch) == self.active_sketch).and_then(|entry| entry.restore_marker)
    }

    /// Live-model evaluations since this session started. For the engine's tests in tests/unit/.
    #[doc(hidden)]
    pub fn evaluations(&self) -> usize {
        self.evaluations
    }

    /// The document as last saved or opened ([`Session::mark_saved`]). For the engine's tests in
    /// tests/unit/.
    #[doc(hidden)]
    pub fn saved_doc(&self) -> &Arc<Document> {
        &self.saved
    }

    /// This session's render jobs. For the engine's tests in tests/unit/.
    #[doc(hidden)]
    pub fn render_jobs_mut(&mut self) -> &mut render_jobs::Jobs {
        &mut self.render_jobs
    }

    /// Mutable document (copy-on-write).
    pub fn doc_mut(&mut self) -> &mut Document {
        self.forget_document_caches();
        #[cfg(test)]
        if Arc::strong_count(&self.doc) > 1 {
            tests::doc_copies::record();
        }
        Arc::make_mut(&mut self.doc)
    }

    /// Make `doc` the design, as `*doc_mut() = doc` does, without first copying a shared
    /// document only to overwrite the copy: a command's undo step still holds the design it
    /// started from, so `doc_mut` would copy all of it (every feature and sketch) on each
    /// sketch drag frame. The design lands at a new address either way, and the command's end
    /// tells the crash journal that address (#7502).
    pub(crate) fn set_doc(&mut self, doc: Document) {
        self.forget_document_caches();
        self.doc = Arc::new(doc);
    }

    /// The design, its model and what is shown, for [`Session::put_back`] when a change made
    /// outside a command fails: a command's own failure is taken back by [`Session::execute`].
    pub(crate) fn before_change(&self) -> BeforeChange {
        BeforeChange {
            at: Snapshot::of(self, ""),
            model: self.model.clone(),
            joints_settled: self.joints_settled.clone(),
            cam_tables_settled: self.cam_tables_settled.clone(),
            joint_issues: self.joint_issues.clone(),
            joint_param_cycle: self.joint_param_cycle.clone(),
            joint_unsettled_now: self.joint_unsettled_now,
            browser_stamp: self.browser_stamp,
            token_current: self.design_token_is_current(),
        }
    }

    /// Put back what [`Session::before_change`] took, evaluating nothing. The undo steps and the
    /// design as saved were not touched, so an unchanged design is unchanged again.
    pub(crate) fn put_back(&mut self, before: BeforeChange) {
        let BeforeChange {
            at,
            model,
            joints_settled,
            cam_tables_settled,
            joint_issues,
            joint_param_cycle,
            joint_unsettled_now,
            browser_stamp,
            token_current,
        } = before;
        // Before the model is put back: the one that goes forgets its fingerprints, not that one.
        self.forget_document_caches();
        self.doc = at.doc;
        self.model = model;
        self.visibility = at.visibility;
        self.pending_moves = at.pending_moves;
        self.exploded = at.exploded;
        self.pending_move_records = at.pending_move_records;
        self.pending_joint_bases = at.pending_joint_bases;
        self.last_capture_state = at.last_capture_state;
        self.joints_settled = joints_settled;
        self.cam_tables_settled = cam_tables_settled;
        self.joint_issues = joint_issues;
        self.joint_param_cycle = joint_param_cycle;
        self.joint_unsettled_now = joint_unsettled_now;
        self.browser_stamp = browser_stamp;
        if token_current {
            self.follow_design_token();
        }
        self.revision += 1;
    }

    /// Before the document changes: the placement index keeps the document alive with its
    /// answers; let it go, so an in-place edit stays in place (a shared handle would clone the
    /// document to a new address behind the crash journal's back, #7502) and no stale lookup
    /// outlives it.
    fn forget_document_caches(&mut self) {
        self.doc_generation = self.doc_generation.wrapping_add(1);
        self.carried_layout = None;
        if let Ok(mut index) = self.placement_index_cache.lock() {
            *index = None;
        }
        if let Ok(mut world) = self.world_cache.lock()
            && let Some(world) = world.as_mut()
        {
            world.drawn = std::sync::Weak::new();
        }
        self.forget_consumed_sketches();
        self.forget_hardware_holes();
        self.forget_dirty_answer();
        self.model.forget_fingerprints();
        self.refreshed_doc = None;
    }

    /// Monotonic counter that changes whenever `self.doc` is mutated or replaced, without changing
    /// on view-only updates such as selection, visibility or active component changes (#24011).
    pub fn doc_revision(&self) -> u64 {
        self.doc_generation
    }

    /// Changes when Undo or Redo clears picks, even on a round trip to the same design.
    pub fn history_traversals(&self) -> u64 {
        self.history_traversals
    }

    /// Whose steps undo and redo go through: the open drawing's (by id), or the model's (`None`),
    /// with none open or when [`Session::model_focus`] is set.
    pub fn history_part(&self) -> Option<u64> {
        self.open_drawing.filter(|_| !self.model_focus)
    }

    /// A sheet sketch of the open drawing is being edited, and the host isn't showing the model
    /// ([`Session::model_focus`]): the shared sketch tools work on it, not on the model's sketch.
    pub fn sheet_sketching(&self) -> bool {
        !self.model_focus && self.active_sheet_sketch.as_ref().is_some_and(|entry| self.open_drawing == Some(entry.drawing))
    }

    /// The drawing open, for `cmd`.
    pub fn drawing(&self, cmd: &str) -> Result<&Arc<solidcraft_doc::drawing::Drawing>> {
        self.open_drawing.and_then(|id| self.doc.drawing(id)).ok_or_else(|| params::bad(cmd, "open a drawing first (drawing.open)"))
    }

    /// The design source `source` of drawing `d` names, to read from: this session for the design the
    /// drawing is in. The one answer to "which design does this source mean": every reader of a
    /// source's design (a view, a sheet's title block, a parts list) asks it here. Another design's
    /// file can't be read yet (#3890): refused, never answered with this design.
    pub(crate) fn drawn(&self, d: &solidcraft_doc::drawing::Drawing, source: u64) -> std::result::Result<&Session, Undrawn> {
        match d.sources.iter().find(|named| named.id == source) {
            None => Err(Undrawn::NoSource),
            Some(named) if named.path.is_none() => Ok(self),
            Some(_) => Err(Undrawn::Linked),
        }
    }

    /// [`Self::drawn`] as doc's readers of a source's design take it: that design and its model
    /// now, or why it can't be read, in words.
    pub(crate) fn source_design(&self, d: &solidcraft_doc::drawing::Drawing, source: u64) -> solidcraft_doc::drawing::balloon::Design<'_> {
        self.drawn(d, source).map(|on| (&*on.doc, on.model.state())).map_err(|why| why.to_string())
    }

    /// Whether `object` can be selected in `drawing`: an object of the drawing open.
    pub(crate) fn selectable_in_drawing(&self, drawing: u64, object: u64) -> bool {
        self.open_drawing == Some(drawing) && self.doc.drawing(drawing).is_some_and(|d| d.has_object(object))
    }

    /// Drops the selected drawing objects no longer there: an undo took them, or their drawing closed.
    fn prune_drawing_selection(&mut self) {
        let gone = |s: &Session, x: &Sel| matches!(x, Sel::Drawing { drawing, object } if !s.selectable_in_drawing(*drawing, *object));
        if self.selection.iter().any(|x| gone(self, x)) {
            let selection = std::mem::take(&mut self.selection);
            self.selection = selection.into_iter().filter(|x| !gone(self, x)).collect();
        }
    }

    /// Change the drawing open, for `cmd`: kept when it still keeps the record's rules, and only
    /// when it changed (one undo step of the drawing, through `execute`; the design's other
    /// drawings shared).
    pub fn edit_drawing<T>(&mut self, cmd: &str, change: impl FnOnce(&mut solidcraft_doc::drawing::Drawing) -> Result<T>) -> Result<T> {
        let open = self.drawing(cmd)?;
        let mut d = (**open).clone();
        let out = change(&mut d)?;
        if d.id != open.id {
            return Err(params::bad(cmd, "a drawing keeps its id"));
        }
        // Whatever changed its first sheet's paper: its size, the order or a template.
        d.keep_standard(open);
        // Preserve the last valid filled region immediately before a geometry
        // edit loses its identity. Only changed, filled sketches are solved;
        // changing names, sheets, patterns or other paper data does no such work.
        let affected: std::collections::BTreeSet<u64> = open
            .sketches
            .iter()
            .filter_map(|previous| d.sheet_sketch(previous.id).filter(|next| previous.sketch != next.sketch).map(|_| previous.id))
            .collect();
        if !affected.is_empty() && !d.fills.is_empty() {
            let mut previous = (**open).clone();
            previous.refresh_fill_regions(&self.doc, &affected).map_err(|error| params::bad(cmd, error.to_string()))?;
            for slot in &mut d.fills {
                if let Some(saved) = previous.sheet_fill(slot.id)
                    && saved.sketch == slot.sketch
                    && saved.boundary == slot.boundary
                    && saved.last_region != slot.last_region
                {
                    let mut fill = (**slot).clone();
                    fill.last_region = saved.last_region.clone();
                    *slot = Arc::new(fill);
                }
            }
            d.refresh_fill_regions(&self.doc, &affected).map_err(|error| params::bad(cmd, error.to_string()))?;
        }
        d.validate().map_err(|e| params::bad(cmd, e.to_string()))?;
        if d != **open {
            // The placed model stays the design's: without it the answer, and then the page, would place every
            // body and draw every view again for one dimension or note (#32755).
            let placed = self.world_cache.lock().is_ok_and(|world| world.as_ref().is_some_and(|world| world.places(&self.doc)));
            self.doc_mut().put_drawing(Arc::new(d));
            if placed
                && let Ok(mut world) = self.world_cache.lock()
                && let Some(world) = world.as_mut()
            {
                world.drawn = Arc::downgrade(&self.doc);
            }
        }
        Ok(out)
    }

    /// Source parameters can change a paper sketch without editing its record.
    /// Retention snapshots join that same model command, never a new Drawing
    /// undo step. Prepare every replacement before publishing any of them.
    fn refresh_sheet_fill_sources(&mut self, previous: &Arc<Document>, cmd: &str) -> Result<()> {
        let next = Self::refreshed_sheet_fill_source_document(previous, &self.doc, cmd)?;
        if !Arc::ptr_eq(&next, &self.doc) {
            self.doc_generation = self.doc_generation.wrapping_add(1);
            self.doc = next;
        }
        Ok(())
    }

    fn refreshed_sheet_fill_source_document(previous: &Arc<Document>, current: &Arc<Document>, cmd: &str) -> Result<Arc<Document>> {
        if current.drawings.iter().all(|drawing| drawing.fills.is_empty()) {
            return Ok(current.clone());
        }
        if Arc::ptr_eq(current, previous) {
            return Ok(current.clone());
        }
        if current.units == previous.units && current.param_defs() == previous.param_defs() {
            return Ok(current.clone());
        }
        let mut changed = Vec::new();
        let mut sketches = 0usize;
        for drawing in &current.drawings {
            if drawing.fills.is_empty() {
                continue;
            }
            let Some(before) = previous.drawing(drawing.id) else { continue };
            sketches = sketches
                .checked_add(drawing.fills.iter().map(|fill| fill.sketch).collect::<std::collections::BTreeSet<_>>().len())
                .filter(|count| *count <= solidcraft_doc::drawing::MAX_FILLED_SKETCHES)
                .ok_or_else(|| params::bad(cmd, "source update exceeds the filled-sketch refresh budget"))?;
            let mut candidate = (**drawing).clone();
            candidate.refresh_fill_regions_after_source_change(before, previous, current).map_err(|error| params::bad(cmd, error.to_string()))?;
            if candidate != **drawing {
                changed.push(Arc::new(candidate));
            }
        }
        let mut result = current.clone();
        if !changed.is_empty() {
            let doc = Arc::make_mut(&mut result);
            for drawing in changed {
                doc.put_drawing(drawing);
            }
        }
        Ok(result)
    }

    /// History adoption prepares retained geometry before either history stack
    /// changes. Drawing history keeps current retention only for matching fill
    /// identities; complete checkpoints retain their own complete snapshots.
    fn refreshed_sheet_fill_history_document(
        previous: &Arc<Document>,
        current: &Arc<Document>,
        part: Option<u64>,
        cmd: &str,
    ) -> Result<Arc<Document>> {
        let Some(id) = part else { return Self::refreshed_sheet_fill_source_document(previous, current, cmd) };
        let (Some(before), Some(after)) = (previous.drawing(id), current.drawing(id)) else { return Ok(current.clone()) };
        if after.fills.is_empty() {
            return Ok(current.clone());
        }
        let mut drawing = (**after).clone();
        drawing.refresh_fill_regions_after_source_change(before, previous, current).map_err(|error| params::bad(cmd, error.to_string()))?;
        if drawing == **after {
            return Ok(current.clone());
        }
        let mut result = current.clone();
        Arc::make_mut(&mut result).put_drawing(Arc::new(drawing));
        Ok(result)
    }

    /// Open-session identity and committed history state for plugin results.
    /// View changes and saves leave this token alone. Authored edits and history
    /// traversal receive fresh revisions without changing the document contents.
    pub fn design_token(&self) -> craft_plugin::DesignToken {
        craft_plugin::DesignToken { document_id: self.document_id.clone(), revision: self.design_revision.clone() }
    }

    pub(crate) fn design_token_is_current(&self) -> bool {
        std::ptr::eq(self.design_state.as_ptr(), Arc::as_ptr(&self.doc))
    }

    fn follow_design_token(&mut self) {
        self.design_state = Arc::downgrade(&self.doc);
    }

    /// The design just opened runs on `runs_on`: no change of it, so it stays saved and the revision
    /// it was.
    pub(crate) fn opened_on(&mut self, runs_on: solidcraft_doc::kernel_stamp::RunsOn) {
        let (current, was) = (self.design_token_is_current(), self.doc.clone());
        Arc::make_mut(&mut self.doc).runs_on = runs_on;
        if Arc::ptr_eq(&self.saved, &was) {
            self.saved = self.doc.clone();
        }
        if let Some((_, named)) = self.names_in_file.as_mut().filter(|(_, named)| Arc::ptr_eq(named, &was)) {
            *named = self.doc.clone();
        }
        if current {
            self.follow_design_token();
        }
    }

    fn commit_design_token(&mut self) {
        if !self.design_token_is_current() {
            self.design_revision = solidcraft_doc::ids::new_design_revision();
            self.follow_design_token();
        }
    }

    /// The open design's version, for an issued revision to name: nothing in the browser, for an
    /// unsaved design, and until version control gives versions (#2869), which fills this in.
    pub(crate) fn design_version(&self) -> Option<solidcraft_geom::revision::ModelVersion> {
        None
    }

    /// Prepared placements only: optional save caches must not compute a cold world, and a
    /// joint drag's frame drawn by moving its bodies checks it placed nothing. `None` when the design has
    /// components and nothing has placed them since it last changed.
    pub fn cached_world_state(&self) -> Option<Arc<solidcraft_doc::ModelState>> {
        let state = self.model.state();
        if self.doc.occurrences.is_empty() {
            return Some(state);
        }
        self.world_cache.lock().ok()?.as_ref().filter(|cache| cache.matches(self, &state)).and_then(|cache| cache.world.clone().ok())
    }

    /// The moves of the joint drag's frame shown ([`DragPreview`]); none once the design is not
    /// the one it was worked out for.
    pub fn drag_moves(&self) -> &std::collections::BTreeMap<u64, solidcraft_doc::Mat> {
        static NONE: std::collections::BTreeMap<u64, solidcraft_doc::Mat> = std::collections::BTreeMap::new();
        self.drag_preview.as_ref().filter(|p| Arc::ptr_eq(&p.design, &self.doc)).map_or(&NONE, |p| &p.moves)
    }

    /// Re-evaluate the model after a document change.
    /// Whether the whole-body scope is in force: Select All set it, no item has been named since
    /// and no sketch is open. Anything that names items or clears the selection ends it, so a
    /// stale flag never outlives the list it stood for.
    pub fn all_bodies_selected(&self) -> bool {
        self.selection_all_bodies && self.selection.is_empty() && self.active_sketch.is_none()
    }

    /// Clear the selection: the named items and the whole-body scope.
    pub fn clear_selection(&mut self) {
        self.selection.clear();
        self.selection_all_bodies = false;
    }

    /// `picks` without those naming a feature, placement, joint origin or body this design no
    /// longer has.
    pub fn surviving_picks(&self, picks: &[Sel]) -> Vec<Sel> {
        let world = picks.iter().any(|pick| pick.body_name().is_some()).then(|| self.world_state().ok()).flatten();
        let survives = |pick: &&Sel| match pick {
            Sel::Feature { id } => self.doc.feature(*id).is_some(),
            Sel::Occurrence { path } => self.occurrence_placement(path).is_ok(),
            Sel::JointOrigin { name } => self.doc.assembly.origins.iter().any(|origin| origin.name == *name),
            other => match (other.body_name(), &world) {
                (Some(name), Some(world)) => world.body(name).is_some(),
                _ => true,
            },
        };
        picks.iter().filter(survives).cloned().collect()
    }

    /// Whether anything is selected: a list of items or the whole-body scope.
    pub fn has_selection(&self) -> bool {
        !self.selection.is_empty() || self.all_bodies_selected()
    }

    /// The selection as the items an operation works on: the whole-body scope resolves to the
    /// name of every shown body, in the world's order.
    pub fn selected_items(&self) -> Result<Vec<Sel>> {
        if !self.all_bodies_selected() {
            return Ok(self.selection.clone());
        }
        Ok(self.shown_body_names()?.into_iter().map(|name| Sel::Body { name }).collect())
    }

    /// How many things are selected, resolving the whole-body scope against the world.
    pub fn selected_count(&self) -> Result<usize> {
        if !self.all_bodies_selected() {
            return Ok(self.selection.len());
        }
        Ok(self.world_state()?.bodies.iter().filter(|b| self.body_visible(&b.name)).count())
    }

    /// The bodies the whole-body scope covers: every body the view shows (not hidden itself, nor
    /// through its occurrence or folder), in the world's order.
    pub(crate) fn shown_body_names(&self) -> Result<Vec<String>> {
        Ok(self.world_state()?.bodies.iter().filter(|b| self.body_visible(&b.name)).map(|b| b.name.clone()).collect())
    }

    /// The shown welds' beads, display only: not bodies of the model, so they are not in
    /// [`Session::world_state`], mass properties or exports.
    pub fn weld_beads(&self) -> Vec<solidcraft_doc::ModelBody> {
        let Ok(world) = self.world_state() else { return Vec::new() };
        let bodies = world.bodies.len();
        self.with_weld_beads(world).bodies.iter().skip(bodies).cloned().collect()
    }

    /// What a picture of the design draws: [`Session::world_state`] with the shown welds' beads
    /// after its bodies ([`Session::with_weld_beads`]), for drawing only.
    pub fn drawn_world_state(&self) -> Result<Arc<solidcraft_doc::ModelState>> {
        Ok(self.with_weld_beads(self.world_state()?))
    }

    /// The model placed in the world through component occurrences (and uncaptured moves): what
    /// to display, measure, pick and export. The same as `model.state()` without components.
    /// An error when the model cannot be placed (see [`solidcraft_doc::world_state`]).
    pub fn world_state(&self) -> Result<Arc<solidcraft_doc::ModelState>> {
        let st = self.model.state();
        if self.doc.occurrences.is_empty() {
            return Ok(st);
        }
        if let Ok(c) = self.world_cache.lock()
            && let Some(cached) = c.as_ref()
            && cached.matches(self, &st)
        {
            return cached.world.clone().map_err(EngineError::Other);
        }
        #[cfg(test)]
        tests::WORLDS_PLACED.set(tests::WORLDS_PLACED.get() + 1);
        // The bodies the last world state placed: unchanged ones are not transformed and meshed
        // again (a design built command by command changed one body at a time).
        let placed = self.world_cache.lock().ok().and_then(|c| c.as_ref().map(|c| c.placed.clone())).unwrap_or_default();
        // Taken out while placing, so a scratch copy of the session sharing it never waits.
        let mut reuse = placed.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
        let drag = self.drag_moves();
        // The design as it is shown: the poses a previewed motion shows (`pending_poses`) in
        // place of the design's own (`placed_document`), and the occurrence positions not
        // captured yet, with a drag's frame over them.
        let dragged;
        let moves = if drag.is_empty() {
            &self.pending_moves
        } else {
            dragged = self.pending_moves.iter().chain(drag).map(|(o, m)| (*o, *m)).collect();
            &dragged
        };
        let shown = self.pending_poses.is_some().then(|| self.placed_document());
        let source = match &shown {
            Some(shown) => shown.as_ref(),
            None => self.doc.as_ref(),
        };
        let w = if self.is_copy {
            solidcraft_doc::world_state_moved_reusing_keeping_forms(source, &st, moves, &mut reuse)
        } else {
            solidcraft_doc::world_state_moved_reusing(source, &st, moves, &mut reuse)
        };
        if let Ok(mut p) = placed.lock() {
            *p = reuse;
        }
        let w = w.map_err(EngineError::from).and_then(|w| self.authored_sketches(w)).map(|w| self.sketch_copies(source, w, moves)).map(Arc::new);
        let prev = if let Ok(mut c) = self.world_cache.lock() {
            c.replace(WorldCache {
                doc: self.doc.clone(),
                drawn: std::sync::Weak::new(),
                model: st.clone(),
                pending_moves: self.pending_moves.clone(),
                pending_poses: self.pending_poses.clone(),
                drag_moves: drag.clone(),
                active_component: self.active_component,
                active_occurrence_path: self.active_occurrence_path.clone(),
                world: w.as_ref().map(Arc::clone).map_err(ToString::to_string),
                placed,
                frames: Arc::default(),
            })
        } else {
            None
        };
        if !self.is_copy
            && let Some(prev) = prev
            && let Ok(old_world) = prev.world
        {
            let mut keep_ids: std::collections::HashSet<usize> = st.bodies.iter().map(|b| b.body.solid_id()).collect();
            if let Ok(new_world) = &w {
                for b in &new_world.bodies {
                    keep_ids.insert(b.body.solid_id());
                }
            }
            for b in &old_world.bodies {
                if !keep_ids.contains(&b.body.solid_id()) {
                    b.body.release_kernel_form();
                }
            }
        }
        w
    }

    /// `sketches`, built for this design's model (failed sketches shown with their last geometry,
    /// [`solidcraft_doc::Model::failed_sketch_shown`]), placed where [`Session::world_state`]
    /// places sketches. Display only: no state a command reads has them.
    pub fn sketches_placed(&self, sketches: Vec<Arc<solidcraft_doc::SolvedSketch>>) -> Result<Vec<Arc<solidcraft_doc::SolvedSketch>>> {
        if sketches.is_empty() || self.doc.occurrences.is_empty() {
            return Ok(sketches);
        }
        let mut only = solidcraft_doc::ModelState::default();
        only.sketches = sketches;
        let placed = solidcraft_doc::world_state_reusing(&self.placed_document(), &only, &mut Default::default())?;
        Ok(self.authored_sketches(placed)?.sketches)
    }

    /// `w` with the active component's sketches shown at the placement being authored.
    fn authored_sketches(&self, w: solidcraft_doc::ModelState) -> Result<solidcraft_doc::ModelState> {
        // Sketch definitions are displayed once, at the placement currently being authored.
        if self.active_occurrence_path.is_none() || self.active_component == 0 {
            return Ok(w);
        }
        // Where the world state drew them: the component's first placement placed now.
        let drawn = self.doc.first_placed_path(self.active_component);
        let first = self.occurrence_placement(&drawn).map(|p| p.world).unwrap_or(solidcraft_doc::IDENTITY);
        self.sketches_moved(w, &first, &self.active_component_frame())
    }

    /// [`Session::authored_sketches`] for a `w` placed with `moves` alone, such as
    /// [`Session::uncaptured_moves`], which leaves out what only the view shows.
    pub(crate) fn authored_sketches_with(
        &self,
        w: solidcraft_doc::ModelState,
        moves: &std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    ) -> Result<solidcraft_doc::ModelState> {
        let Some(path) = self.active_occurrence_path.as_ref().filter(|_| self.active_component != 0) else { return Ok(w) };
        let placed = |path: &[u64]| self.occurrence_placement_with(path, moves).ok().filter(|p| p.component == self.active_component);
        match (placed(&self.doc.first_placed_path(self.active_component)), placed(path)) {
            (Some(first), Some(active)) => self.sketches_moved(w, &first.world, &active.world),
            _ => Ok(w),
        }
    }

    /// `w` with the active component's sketches, placed by `first`, placed by `active` instead.
    fn sketches_moved(
        &self,
        mut w: solidcraft_doc::ModelState,
        first: &solidcraft_doc::Mat,
        active: &solidcraft_doc::Mat,
    ) -> Result<solidcraft_doc::ModelState> {
        let inverse = solidcraft_doc::mat_inverse(first)
            .ok_or_else(|| EngineError::Other(format!("the placement of component {} cannot be inverted", self.active_component)))?;
        let delta = solidcraft_doc::mat_mul(active, &inverse);
        for sketch in w.sketches.iter_mut().filter(|sk| self.doc.feature(sk.feature).is_some_and(|f| f.component == self.active_component)) {
            let sketch = Arc::make_mut(sketch);
            let plane = sketch.plane;
            sketch.plane = cad_values::Plane::new(
                solidcraft_doc::apply_point(&delta, plane.origin),
                solidcraft_doc::apply_vector(&delta, plane.x),
                solidcraft_doc::apply_vector(&delta, plane.y),
            )
            .ok_or_else(|| EngineError::Other("a sketch plane cannot be placed at the authored placement".into()))?;
            for wire in &mut sketch.sketch.wires {
                if wire.space == solidcraft_doc::sketch::WireSpace::Component {
                    solidcraft_doc::map_wire(wire, &delta);
                }
            }
        }
        Ok(w)
    }

    /// `w` with the other placements of each component sketch ([`solidcraft_doc::SketchCopy`]):
    /// each placement of its component under `moves`, but the one it is drawn at
    /// ([`Session::feature_path`]), as a move from there.
    fn sketch_copies(
        &self,
        doc: &solidcraft_doc::Document,
        mut w: solidcraft_doc::ModelState,
        moves: &std::collections::BTreeMap<u64, solidcraft_doc::Mat>,
    ) -> solidcraft_doc::ModelState {
        let mut owners: std::collections::BTreeMap<u64, Vec<u64>> = std::collections::BTreeMap::new();
        for sketch in &w.sketches {
            if let Some(f) = doc.feature(sketch.feature)
                && f.component != 0
            {
                owners.entry(f.component).or_default().push(sketch.feature);
            }
        }
        if owners.is_empty() {
            return w;
        }
        let mut of: std::collections::BTreeMap<u64, Vec<(Vec<u64>, solidcraft_doc::Mat)>> = std::collections::BTreeMap::new();
        for (component, path, m) in doc.placements_moved(moves) {
            if owners.contains_key(&component) {
                of.entry(component).or_default().push((path, m));
            }
        }
        for (component, sketches) in owners {
            let placements = of.remove(&component).unwrap_or_default();
            if placements.len() < 2 {
                continue;
            }
            // Where the sketch is drawn: the placement being authored, at its frame as
            // `authored_sketches` put it there, else the first, where the world state placed it.
            let shown = self.feature_path(component);
            let drawn = if self.active_occurrence_path.is_some() && self.active_component == component {
                Some(self.active_component_frame())
            } else {
                placements.iter().find(|(path, _)| *path == shown).map(|(_, m)| *m)
            };
            let Some(inverse) = drawn.and_then(|m| solidcraft_doc::mat_inverse(&m)) else { continue };
            let copies: Arc<[solidcraft_doc::SketchCopy]> = placements
                .into_iter()
                .filter(|(path, _)| *path != shown)
                .map(|(path, m)| solidcraft_doc::SketchCopy { path, delta: solidcraft_doc::mat_mul(&m, &inverse) })
                .collect();
            for sketch in sketches {
                w.sketch_copies.insert(sketch, copies.clone());
            }
        }
        w
    }

    /// Every placed body's world name, own name and frame. Kept with the world state while it is
    /// current, so commands naming a body in a large assembly do not each name every body again.
    pub(crate) fn body_frames(&self) -> BodyFrames {
        let st = self.model.state();
        let compute = || -> BodyFrames {
            Arc::new(self.placed_document().body_frames_with_source(&st).into_iter().map(|(world, own, _, _, m)| (world, own, m)).collect())
        };
        let cell = self.world_cache.lock().ok().and_then(|c| c.as_ref().filter(|c| c.matches(self, &st)).map(|c| c.frames.clone()));
        match cell {
            Some(cell) => cell.get_or_init(compute).clone(),
            None => compute(),
        }
    }

    /// A body style belongs to the definition shown by every placement. Resolve the
    /// placed names once per selection. Unknown names remain for the command to reject.
    pub fn body_style_targets(&self, names: &[String]) -> Vec<String> {
        if self.doc.occurrences.is_empty() || names.is_empty() {
            return names.to_vec();
        }
        let frames = self.body_frames();
        let definitions: std::collections::HashMap<_, _> = frames.iter().map(|(seen, own, _)| (seen, own)).collect();
        names.iter().map(|name| definitions.get(name).copied().unwrap_or(name).clone()).collect()
    }

    /// When SMLib's check runs on the features evaluated: after every sweep, boolean and blend,
    /// once on the bodies each feature keeps (the default), or not at all. A user's setting,
    /// kept when another design is opened (`diagnostics.validation`, the app's preference).
    pub fn validation(&self) -> solidcraft_kernel::Validation {
        self.model.validation()
    }

    /// Evaluate the features computed from now on under `validation` ([`Session::validation`]);
    /// the results already there stand until their features are computed again
    /// (`timeline.compute_all` computes every one).
    pub fn set_validation(&mut self, validation: solidcraft_kernel::Validation) {
        self.model.set_validation(validation);
    }

    /// The model body a name means: one of the model's own bodies as it is named, else the body
    /// a placed copy shows (`KB (K:2)`, the name `inspect.measure` lists), as `appearance.assign`
    /// takes it (#9740). `None` when neither names it.
    pub(crate) fn own_body_name(&self, name: &str) -> Option<String> {
        if self.model.state().body(name).is_some() {
            return Some(name.to_string());
        }
        self.body_frames().iter().find(|(world, ..)| world == name).map(|(_, own, _)| own.clone())
    }

    /// The model's own body ([`Self::own_body_name`]) each of `names` that is only a placed copy's
    /// name means. The others, a body's own name or no body's, are not in the map.
    pub(crate) fn own_bodies_of_copies<'a>(&self, names: impl IntoIterator<Item = &'a str>) -> std::collections::HashMap<String, String> {
        let st = self.model.state();
        let own: std::collections::HashSet<&str> = st.bodies.iter().map(|b| b.name.as_str()).collect();
        let copies: std::collections::HashSet<&str> = names.into_iter().filter(|name| !own.contains(name)).collect();
        let mut out: std::collections::HashMap<String, Option<String>> = std::collections::HashMap::new();
        if copies.is_empty() {
            return Default::default();
        }
        for (world, own, _) in self.body_frames().iter().filter(|(world, ..)| copies.contains(world.as_str())) {
            // Two placements can show different bodies under one name: it means neither of them.
            out.entry(world.clone())
                .and_modify(|had| {
                    if had.as_ref() != Some(own) {
                        *had = None;
                    }
                })
                .or_insert_with(|| Some(own.clone()));
        }
        out.into_iter().filter_map(|(world, own)| Some((world, own?))).collect()
    }

    /// Those of `names` whose body is locked, on the placement that shows it so or on another one:
    /// a delete takes a body from all of them.
    pub fn locked_on_any_placement<'a>(&self, names: impl IntoIterator<Item = &'a str>) -> std::collections::HashSet<String> {
        let locked = &self.visibility.locked_bodies;
        if locked.is_empty() {
            return Default::default();
        }
        let names: Vec<&str> = names.into_iter().collect();
        let copies = self.own_bodies_of_copies(names.iter().copied().chain(locked.iter().map(String::as_str)));
        let own = |name: &str| copies.get(name).cloned().unwrap_or_else(|| name.to_string());
        let locked: std::collections::HashSet<String> = locked.iter().map(|name| own(name)).collect();
        names.into_iter().filter(|name| locked.contains(&own(name))).map(str::to_string).collect()
    }

    /// Each of `names` as the model's own body it means, each body once: two placements of a part
    /// show one body. A name that means no body stays as it is given.
    pub(crate) fn own_body_names(&self, names: Vec<String>) -> Vec<String> {
        let copies = self.own_bodies_of_copies(names.iter().map(String::as_str));
        let mut seen = std::collections::HashSet::new();
        names.into_iter().map(|name| copies.get(&name).cloned().unwrap_or(name)).filter(|name| seen.insert(name.clone())).collect()
    }

    /// Trims the spaces around each body name in `params` that names no body as it is given and
    /// does without them: a body is made without them (`body_name: " Lid "` makes `Lid`), so a
    /// script that names it as it wrote it keeps working, and the features it adds store the name
    /// that builds. A body whose name really has spaces (a 0.62 design's) is found as given.
    /// Returns whether anything changed.
    fn trim_body_names(&self, id: &str, params: &mut Value) -> bool {
        match params {
            Value::Array(items) => items.iter_mut().fold(false, |changed, v| self.trim_body_names(id, v) | changed),
            Value::Object(map) => {
                // A selection (`{"type": "body", "name": ..}`) names its body with `name`.
                let selected = map.get("type").and_then(Value::as_str) == Some("body");
                map.iter_mut().fold(false, |changed, (key, v)| {
                    let names_bodies = frames::BODY_NAME_KEYS.contains(&key.as_str())
                        || (selected && key == "name")
                        || (id == "inspect.compare" && matches!(key.as_str(), "a" | "b"))
                        || (id == "inspect.clearance" && key == "pairs")
                        || (id == "surface.morph" && matches!(key.as_str(), "base" | "control"))
                        || (id.starts_with("config.") && matches!(key.as_str(), "material" | "materials" | "appearance" | "appearances"));
                    let trimmed = if names_bodies { self.trim_named(id, v) } else { self.trim_body_names(id, v) };
                    trimmed | changed
                })
            }
            _ => false,
        }
    }

    /// The value of a key that names bodies: a name, or a list of names, of `[a, b]` pairs or of
    /// `{body, near}` plates.
    fn trim_named(&self, id: &str, value: &mut Value) -> bool {
        match value {
            Value::String(name) => self.trim_body_name(name),
            Value::Array(items) => items.iter_mut().fold(false, |changed, v| self.trim_named(id, v) | changed),
            other => self.trim_body_names(id, other),
        }
    }

    fn trim_body_name(&self, name: &mut String) -> bool {
        let trimmed = name.trim();
        if trimmed.len() == name.len() || self.own_body_name(name).is_some() || self.own_body_name(trimmed).is_none() {
            return false;
        }
        *name = trimmed.to_string();
        true
    }

    /// A component by its id or name, or by the name of one of its placements (`K:2`); never the
    /// root.
    pub(crate) fn component_or_placement(&self, key: &str) -> solidcraft_doc::Result<Option<u64>> {
        Ok(self
            .doc
            .resolve_component(key)?
            .or_else(|| self.doc.occurrences.iter().find(|o| o.name == key).map(|o| o.component))
            .filter(|id| *id != 0))
    }

    /// Number of live-model evaluations after this session's initialization.
    /// Construction, other sessions and trial evaluations of cloned models are
    /// excluded. This is not a count of all geometry work. Reading the counter
    /// never evaluates geometry or warms display meshes.
    pub fn evaluation_count(&self) -> usize {
        self.evaluations
    }

    /// The open sketch was entered by a person from the UI, not by a command: finishing it with
    /// nothing drawn deletes it, where a sketch a script or an agent made stays.
    pub fn mark_sketch_entered_by_person(&mut self) {
        self.sketch_by_person = self.active_sketch;
    }

    /// Evaluates the model for the placements the design holds now, without solving its joints:
    /// what a motion study needs after each drive to rebuild the features that read where a part
    /// is placed (a cable's), where a solve would move floating chains the drive kept in place.
    pub(crate) fn evaluate_in_place(&mut self) {
        let evaluated = match self.held_design() {
            Some(held) => self.model.evaluate_shared(&held),
            None => self.model.evaluate_shared(&self.doc),
        };
        if evaluated {
            self.evaluations = self.evaluations.saturating_add(1);
        }
    }

    /// Builds the design again from its first feature, every result made anew and none reused:
    /// after the kernel the router asks first changed (Preferences' Kernel,
    /// `solidcraft_kernel::held_kernel::switch`), so its bodies are the new kernel's. A result
    /// reused by its fingerprint would stay the old kernel's: the fingerprint does not name a
    /// kernel.
    pub fn rebuild_on_kernel(&mut self) {
        // A rebuild beside the window ran on the kernel before: it is started again on this one
        // once the design is rebuilt, so it never brings that kernel's model back.
        let rechecking = self.recheck.take().map(|recheck| recheck.names());
        self.rebuild_from_nothing(None);
        if let Some(names) = rechecking {
            self.recheck = cmd::open_saved_model::Recheck::start_named(self.doc.clone(), names, self.model.state(), self.validation());
        }
    }

    /// Stops the rebuild running beside the window ([`Session::settle_recheck`]) without taking
    /// it: after the kernel the router asks first changed, its model would be the old kernel's,
    /// and the design is built from nothing on the new one (`timeline.compute_all`), off the
    /// window thread, where a recheck would only build it all again.
    pub fn drop_recheck(&mut self) {
        drop(self.recheck.take());
    }

    /// The design built again from nothing (`timeline.compute_all`): a fresh model under the same
    /// validation, and nothing taken from the configuration rows built before (`config.activate`)
    /// or the clearance, interference and mesh checks and kept measurements. The fresh model keeps its results in `kept`, if
    /// given ([`Model::keep`]): a rebuild evaluated ahead on a copy keeps there what it builds,
    /// and the run that follows here takes it rather than building it all again on the window.
    pub(crate) fn rebuild_from_nothing(&mut self, kept: Option<Arc<solidcraft_doc::KeptResults>>) {
        let validation = self.validation();
        let last = std::mem::replace(&mut self.model, Model::new());
        self.model.take_last_imports(&last);
        drop(last);
        self.model.keep(kept);
        self.row_models.clear();
        if let Ok(mut cache) = self.clearance_cache.lock() {
            cache.clear();
        }
        if let Ok(mut cache) = self.interference_cache.lock() {
            cache.clear();
        }
        if let Ok(mut cache) = self.mesh_checks.lock() {
            cache.clear();
        }
        if let Ok(mut cache) = self.measured_cache.lock() {
            cache.clear();
        }
        self.set_validation(validation);
        self.refresh();
    }

    pub fn refresh(&mut self) {
        let token_current = self.design_token_is_current();
        // Edits left to be evaluated later may be evaluated by a command that edits nothing.
        if (self.editing && !token_current) || self.deferred_dirty {
            self.hold_sheet_sketches();
        }
        self.refresh_as_designed();
        if token_current {
            self.follow_design_token();
        }
    }

    /// Before an edit is evaluated: the sketches an older design keeps on sheet metal panels are
    /// held to their bends, as the design had them when the model last had them
    /// ([`Document::with_sheet_holds`]).
    fn hold_sheet_sketches(&mut self) {
        self.doc.find_sheet_holds(&self.model, &mut self.sheet_holds);
        if let Some(next) = self.doc.with_sheet_holds(&self.sheet_holds) {
            self.doc_generation = self.doc_generation.wrapping_add(1);
            self.doc = Arc::new(next);
        }
    }

    /// [`Session::hold_sheet_sketches`] for a command that edits the design and leaves the
    /// evaluation to its end, as a dimension or a drag in a sketch does: its change is committed
    /// by then. Finish Sketch, which evaluates what stands on the sketch, is no edit itself.
    fn hold_sheet_sketches_for_edit(&mut self) {
        if self.editing {
            let token_current = self.design_token_is_current();
            self.hold_sheet_sketches();
            if token_current {
                self.follow_design_token();
            }
        }
    }

    /// [`Session::refresh`] of the design exactly as it is, as undo and redo bring it back.
    fn refresh_as_designed(&mut self) {
        self.sketch_finish_pending = false;
        self.deferred_dirty = false;
        let token_current = self.design_token_is_current();
        let _ = self.refresh_with_joint_report(false);
        if token_current {
            self.follow_design_token();
        }
    }

    /// Let this design's refreshes show their results without waiting for the SMLib checks of
    /// the bodies their last features keep ([`solidcraft_doc::Model::set_background_checks`]):
    /// for a window, which settles them as they end ([`Session::settle_feature_checks`]). Off
    /// (the default: scripts, the CLI, agents' commands and tests), a refresh waits for them.
    pub fn set_background_checks(&mut self, on: bool) {
        self.background_checks = on;
    }

    /// Keep a new feature, or a feature edit, whose build fails (#34504): the command adds or
    /// changes the feature in its failed state, as a feature that fails on rebuild is kept, and
    /// its reply gives the failure in `error`, instead of refusing it and leaving the design as
    /// it was. Its scratch copies keep it. Off (the default) everywhere; a window sets it only
    /// on the copy a feature dialog's OK computes on, with Preferences › General › Crash reports
    /// › Allow acceptance of failed features on.
    pub fn set_keep_failed_features(&mut self, on: bool) {
        self.keep_failed_features = on;
    }

    /// Let `timeline.edit` change the design without evaluating it, for a run of edits a batch
    /// evaluates once: the last edit of the run, sent with this off, evaluates the design and
    /// fails if any edit of the run left its feature failing. An edit whose picks read the model
    /// (or of a feature that reads it throughout) evaluates the edits before it first, and so
    /// does any other command. A run of `sketch.move_point` and `sketch.move_points` steps is left
    /// to its last step the same way; a move fails for no feature, as one sent alone does. Off by
    /// default.
    pub fn set_defer_edit_refreshes(&mut self, on: bool) {
        self.defer_edit_refresh = on;
    }

    /// Whether `timeline.edit` leaves the design to be evaluated later ([`Session::set_defer_edit_refreshes`]).
    /// Never with weld-on parts: they go along with their plate from one evaluated design to the next.
    pub fn defers_edit_refresh(&self) -> bool {
        self.defer_edit_refresh && self.doc.weld_parts.is_empty()
    }

    /// Whether `parameters.change` and `timeline.delete` do. Not in a design with welds: those on the
    /// copies of a pattern come and go with each evaluated step.
    pub(crate) fn defers_change_refresh(&self) -> bool {
        self.defers_edit_refresh() && self.doc.welds.is_empty()
    }

    /// An edit changed feature `id` and left the design to be evaluated later.
    pub(crate) fn defer_edit(&mut self, id: u64) {
        if !self.deferred_edits.contains(&id) {
            self.deferred_edits.push(id);
        }
        self.deferred_dirty = true;
        self.deferred_moves = false;
    }

    /// A plain `parameters.change` changed parameters (with nothing to settle) and left
    /// evaluation to a later step in the run.
    pub(crate) fn defer_param_edit(&mut self) {
        self.deferred_dirty = true;
        self.deferred_moves = false;
    }

    /// A `timeline.delete` removed features and left evaluation to a later step in the run. Only
    /// where no body it removed has a shown state of its own to forget
    /// ([`Session::has_display_of`]).
    pub(crate) fn defer_delete(&mut self) {
        self.deferred_dirty = true;
        self.deferred_moves = false;
    }

    /// Whether any deferred edit in the current run has not been evaluated yet.
    pub(crate) fn deferred_dirty(&self) -> bool {
        self.deferred_dirty
    }

    /// Forget all deferred edit bookkeeping (used after restoring a checkpoint or flushing).
    pub(crate) fn clear_deferred_edits(&mut self) {
        self.deferred_edits.clear();
        self.deferred_dirty = false;
    }

    /// A move of sketch points changed the design and left it to be evaluated later. A move keeps
    /// the design whatever fails after it, so it leaves no feature to check
    /// ([`Session::take_deferred_edit_error`]).
    pub(crate) fn defer_sketch_move(&mut self) {
        self.deferred_dirty = true;
        self.deferred_moves = true;
    }

    /// Evaluate the design deferred edits left, before something reads the model.
    pub(crate) fn flush_deferred_edits(&mut self) {
        if self.deferred_dirty {
            self.refresh();
        }
    }

    /// Evaluate deferred edits before a model-reading step and surface any deferred sketch or
    /// feature failure, or a joint value the edits made circular, so a batch can restore its run
    /// checkpoint and replay step by step.
    pub(crate) fn flush_deferred_edits_checked(&mut self) -> Result<()> {
        if self.deferred_dirty {
            let was_unsettled = self.joint_unsettled_now;
            self.joint_param_cycle = None;
            self.refresh();
            if !was_unsettled && let Some(why) = self.joint_param_cycle.take() {
                self.clear_deferred_edits();
                return Err(EngineError::Other(why));
            }
            if let Some(e) = self.take_deferred_edit_error() {
                return Err(EngineError::Other(e));
            }
        }
        Ok(())
    }

    /// Finish a deferred run (or evaluate a standalone non-deferred edit): settles a
    /// `parameters.change` edit (or refreshes the model) and checks any deferred feature edits
    /// for errors.
    pub(crate) fn finish_deferred_edits(&mut self, value_edit: Option<&SketchValues>) -> Result<()> {
        match value_edit {
            Some(before) => self.settle_value_edit(before)?,
            None => self.refresh(),
        }
        if let Some(e) = self.take_deferred_edit_error() {
            return Err(EngineError::Other(e));
        }
        Ok(())
    }

    /// After the design was evaluated: the first feature a deferred edit changed that now fails,
    /// with its error. Forgets the deferred edits.
    pub(crate) fn take_deferred_edit_error(&mut self) -> Option<String> {
        let edited = std::mem::take(&mut self.deferred_edits);
        edited.into_iter().find_map(|id| {
            let r = self.model.result(id)?;
            let e = r.error.clone()?;
            let name = self.doc.feature(id).map_or_else(|| format!("feature {id}"), |f| f.name.clone());
            Some(format!("{name}: {e}"))
        })
    }

    /// Whether refreshes leave their last features' checks running ([`Session::set_background_checks`]).
    pub fn background_checks(&self) -> bool {
        self.background_checks
    }

    /// Let `file.insert_step` and `doc.open` wait for SMLib's check of the parts they read, which
    /// runs on after the read (#17697), so the next command works on the parts the check healed,
    /// and name in the warnings of a file's import each part the check finds needs repair. On by
    /// default for a design's own session (scripts, the CLI, agents' commands and tests), off for
    /// a copy ([`Session::scratch`]): a window's file loader turns it on for an agent's insert or
    /// open. An open replaces the session's design, and with it this choice by the default.
    pub fn set_answers_import_checks(&mut self, on: bool) {
        self.answers_import_checks = on;
    }

    /// Bound how long an insert or open may wait for SMLib's import check before returning while the
    /// check continues in the background. `None` (the default) waits until finished or stopped.
    pub fn set_import_check_wait_limit(&mut self, limit: Option<std::time::Duration>) {
        self.import_check_wait_limit = limit;
    }

    /// Maximum wait configured by [`Session::set_import_check_wait_limit`], or `None` when unlimited.
    pub fn import_check_wait_limit(&self) -> Option<std::time::Duration> {
        self.import_check_wait_limit
    }

    /// Whether an insert or an open answers with what SMLib's check of its parts found
    /// ([`Session::set_answers_import_checks`]). Never while refreshes leave checks running
    /// ([`Session::set_background_checks`]): a window's own insert or open shows at the speed of the read.
    pub fn answers_import_checks(&self) -> bool {
        self.answers_import_checks && !self.background_checks
    }

    /// Settle the SMLib checks of features the last refresh left running, once they have ended
    /// (or after waiting for them, with `wait`), and when one refused a feature's bodies,
    /// evaluate the design again, which fails that feature with the check's error: except during
    /// a live edit, which a refresh would end (a later call does it). Returns whether it
    /// refreshed. Without `wait`, an evaluation that would build the refused feature a second time
    /// is made beside the caller first, and a later call takes what it made
    /// ([`solidcraft_doc::Model::retry_beside`]).
    pub fn settle_feature_checks(&mut self, wait: bool) -> bool {
        if self.model.settle_feature_checks(wait) && self.live_links.is_none() {
            // The model's own switch is on only while a refresh evaluates: the session's says it.
            if !wait && self.background_checks && !self.is_copy && self.model.retry_beside(&self.doc) {
                return false;
            }
            self.refresh();
            return true;
        }
        false
    }

    /// Settle what the imports' background checks found ([`solidcraft_doc::Model::settle_import_checks`]),
    /// and when they healed parts the design does not show yet, evaluate it again: except during
    /// a live edit, which a refresh would end (a later call does it). Returns whether it refreshed.
    pub fn settle_import_checks(&mut self) -> bool {
        if self.model.settle_import_checks() {
            self.refreshed_doc = None;
            if self.live_links.is_none() {
                self.refresh();
                return true;
            }
        }
        false
    }

    /// The bodies that left this session's model let go of their kernel forms
    /// ([`solidcraft_doc::Model::release_left`], #19629): after a refresh, when an edit computed
    /// on a copy is adopted, and at the end of every command, which is when a copy a command
    /// only read through (a trial of parameter values) is done with. A front end that runs a
    /// command on a copy of this session calls it when the copy's answer is back. A copy lets
    /// go of nothing: its session still holds the bodies it started from.
    pub fn release_left(&mut self) {
        if !self.is_copy {
            self.model.release_left();
            self.release_superseded_world_cache();
        }
    }

    /// Release kernel forms of superseded `WorldCache` placed bodies when the cached world no
    /// longer matches the active session state, while keeping active placed bodies intact.
    fn release_superseded_world_cache(&self) {
        let st = self.model.state();
        let stale = self.world_cache.lock().ok().and_then(|cache| {
            let entry = cache.as_ref()?;
            if entry.matches(self, &st) {
                return None;
            }
            Some((entry.world.as_ref().ok().cloned(), entry.placed.clone()))
        });
        let Some((old_world, placed)) = stale else { return };
        let held_sources = self.model.held_solid_ids();
        let mut keep_ids = held_sources.clone();
        if let Ok(placed_guard) = placed.lock() {
            placed_guard.retain_reusable_ids(&held_sources, &mut keep_ids);
            placed_guard.release_superseded(&keep_ids);
        }
        if let Some(world) = old_world {
            for b in &world.bodies {
                if !keep_ids.contains(&b.body.solid_id()) {
                    b.body.release_kernel_form();
                }
            }
        }
    }

    /// Release all kernel forms (`smlib`, `ops`) held by this session's model and `WorldCache`,
    /// while preserving all B-rep records and display meshes. Intended for an idle tab moving to
    /// the background; copies do nothing because their source session still owns those forms.
    /// Returns the forms let go: freeing those of a large design takes a good part of a second,
    /// and happens where the caller drops them.
    pub fn release_background_forms(&mut self) -> Vec<kernel::LetGoForm> {
        if self.is_copy {
            return Vec::new();
        }
        let mut forms = self.model.release_background_forms();
        let cached =
            self.world_cache.lock().ok().and_then(|cache| cache.as_ref().map(|entry| (entry.world.as_ref().ok().cloned(), entry.placed.clone())));
        if let Some((world, placed)) = cached {
            if let Some(world) = world {
                for b in &world.bodies {
                    b.body.take_kernel_form(&mut forms);
                }
            }
            if let Ok(placed) = placed.lock() {
                placed.take_kernel_forms(&mut forms);
            }
        }
        // the welds' beads are drawn but are not in the model's state
        if let Ok(held) = self.weld_beads.lock() {
            held.take_kernel_forms(&mut forms);
        }
        forms
    }

    /// A design saved with a joint driven after a Capture Position opens with the joint and its
    /// parts where they were saved, as the open session had them (#44017). That is so only where the
    /// timeline comes to the values the joints were captured at. One that comes to others places the
    /// joints itself; only the values are compared, not where the timeline puts the parts.
    fn keep_uncaptured_drives_on_open(&mut self) {
        if !self.doc.has_capture_position_timeline() {
            return;
        }
        let same = |a: f64, b: f64| (a - b).abs() <= 1e-9;
        let resolved = self.model.resolved_joints();
        let values = solidcraft_doc::joints::joint_values(&self.doc.assembly);
        let mut driven = false;
        // Values that stand where they were captured with an expression that isn't the captured one:
        // files of older versions keep a typed value there, which holds the joint still.
        let mut stale = Vec::new();
        for j in self.doc.assembly.joints.iter().filter(|j| j.kind != solidcraft_doc::joints::JointKind::Rigid) {
            let (was, now) = match (&j.captured, resolved.get(&j.id)) {
                (Some(was), Some(now)) => (was, now),
                (None, None) => continue,
                // Captured by a version before the timeline had a step for it: no step places it.
                (Some(_), None) if j.base_values.is_none() => continue,
                _ => return,
            };
            let dofs = j.kind.dofs().len();
            let sized = |values: &[f64]| {
                let mut q = values.to_vec();
                q.resize(dofs, 0.0);
                q
            };
            let mut at = sized(was);
            if !at.iter().zip(sized(&now.values)).all(|(a, b)| same(*a, b)) {
                return;
            }
            solidcraft_doc::joints::clamp(j, &mut at);
            let value = sized(values.get(&j.id).unwrap_or(&j.values));
            for (i, (value, at)) in value.iter().zip(&at).enumerate() {
                let captured = now.exprs.get(i).and_then(Option::as_deref);
                if !same(*value, *at) {
                    driven = true;
                } else if j.exprs.value(i) != captured {
                    stale.push((j.id, i, captured.map(str::to_string)));
                }
            }
        }
        if !driven {
            return;
        }
        let state = (self.model.resolved_occurrences().clone(), resolved.clone());
        if !stale.is_empty() {
            let doc = self.doc_mut();
            for (id, i, expr) in stale {
                if let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == id) {
                    j.exprs.set_value(i, expr);
                }
            }
        }
        self.last_capture_state = Some(state);
    }

    /// Synchronizes occurrence transforms and joint snapshots from `Model::resolved_occurrences()`
    /// and `Model::resolved_joints()` when timeline `CapturePosition` features are active. Whether
    /// it moved an occurrence that keeps no start of its own (`base_transform`): the timeline
    /// then starts from another place than the one the model was evaluated from.
    pub(crate) fn sync_capture_position_state(&mut self) -> bool {
        if !self.doc.has_capture_position_timeline() {
            self.last_capture_state = None;
            return false;
        }
        let resolved_occs = self.model.resolved_occurrences().clone();
        let resolved_joints = self.model.resolved_joints().clone();
        let capture_changed = self.last_capture_state.as_ref().is_none_or(|(o, j)| *o != resolved_occs || *j != resolved_joints);
        if !capture_changed {
            return false;
        }
        let mut start_moved = false;
        let need_occ_sync =
            self.doc.occurrences.iter().any(|o| resolved_occs.get(&o.id).is_some_and(|t| solidcraft_doc::joints::placement_moved(&o.transform, t)));
        let prev_joints = self.last_capture_state.take().map(|(_, j)| j);
        let need_joint_sync = self.doc.assembly.joints.iter().any(|j| {
            if j.kind == solidcraft_doc::joints::JointKind::Rigid {
                return false;
            }
            let prev = prev_joints.as_ref().and_then(|m| m.get(&j.id));
            let next = resolved_joints.get(&j.id);
            prev != next || (prev.is_none() && next.is_none() && j.base_values.is_some() && j.captured.is_some())
        });
        if need_occ_sync || need_joint_sync {
            let mut pending_bases = std::mem::take(&mut self.pending_joint_bases);
            let doc = self.doc_mut();
            if need_occ_sync {
                let in_capture_moves: std::collections::BTreeSet<u64> = doc
                    .features
                    .iter()
                    .filter_map(|f| match &f.kind {
                        solidcraft_doc::FeatureKind::CapturePosition { moves, .. } => Some(moves.iter().map(|m| m.occurrence)),
                        _ => None,
                    })
                    .flatten()
                    .collect();
                // A part the joints carry along with a captured one, in a group nothing fixed
                // holds, keeps where it started too: replayed from where the captures left it, it
                // took the parts it is joined to further on each evaluation (#32931).
                let carried = doc.carried_by_captures();
                for o in &mut doc.occurrences {
                    if let Some(&t) = resolved_occs.get(&o.id)
                        && solidcraft_doc::joints::placement_moved(&o.transform, &t)
                    {
                        if in_capture_moves.contains(&o.id) || carried.contains(&o.id) {
                            o.base_transform.get_or_insert(o.transform);
                        }
                        start_moved |= o.base_transform.is_none();
                        o.transform = t;
                    }
                }
            }
            if need_joint_sync {
                for j in &mut doc.assembly.joints {
                    if j.kind == solidcraft_doc::joints::JointKind::Rigid {
                        continue;
                    }
                    let prev_joint = prev_joints.as_ref().and_then(|m| m.get(&j.id));
                    let next_joint = resolved_joints.get(&j.id);
                    if prev_joint == next_joint && !(prev_joint.is_none() && next_joint.is_none() && j.base_values.is_some() && j.captured.is_some())
                    {
                        continue;
                    }
                    let dofs = j.kind.dofs().len();
                    match next_joint {
                        Some(cj) => {
                            let mut q = cj.values.clone();
                            q.resize(dofs, 0.0);
                            solidcraft_doc::joints::clamp(j, &mut q);
                            let exprs_match = (0..dofs).all(|i| j.exprs.value(i) == cj.exprs.get(i).and_then(Option::as_deref));
                            if prev_joint.is_none() && j.captured.as_ref() == Some(&cj.values) && exprs_match && j.values == q {
                                continue;
                            }
                            if j.base_values.is_none() {
                                let (base_vals, base_exprs) =
                                    pending_bases.remove(&j.id).unwrap_or_else(|| (j.values.clone(), normalize_joint_exprs(&j.exprs.values, dofs)));
                                j.base_values = Some(base_vals);
                                j.base_exprs = base_exprs;
                            } else {
                                pending_bases.remove(&j.id);
                            }
                            j.captured = Some(cj.values.clone());
                            if j.values.len() < dofs {
                                j.values.resize(dofs, 0.0);
                            }
                            for (i, val) in q.into_iter().enumerate() {
                                if let Some(slot) = j.values.get_mut(i) {
                                    *slot = val;
                                }
                                j.exprs.set_value(i, cj.exprs.get(i).and_then(|e| e.clone()));
                            }
                        }
                        None => {
                            if prev_joint.is_some() || j.base_values.is_some() {
                                j.captured = None;
                                if let Some(base) = &j.base_values {
                                    let mut q = base.clone();
                                    q.resize(dofs, 0.0);
                                    solidcraft_doc::joints::clamp(j, &mut q);
                                    j.values = q;
                                    for i in 0..dofs {
                                        j.exprs.set_value(i, j.base_exprs.get(i).and_then(|e| e.clone()));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            self.pending_joint_bases = pending_bases;
        }
        self.last_capture_state = Some((resolved_occs, resolved_joints));
        start_moved
    }

    /// A removed occurrence can take its named origins with it. Their names may be reused.
    fn prune_joint_origin_state(&mut self) {
        if self.visibility.hidden_joint_origins.is_empty() && !self.selection.iter().any(|item| matches!(item, Sel::JointOrigin { .. })) {
            return;
        }
        let names: std::collections::HashSet<&str> = self.doc.assembly.origins.iter().map(|origin| origin.name.as_str()).collect();
        self.visibility.hidden_joint_origins.retain(|name| names.contains(name.as_str()));
        self.selection.retain(|item| !matches!(item, Sel::JointOrigin { name } if !names.contains(name.as_str())));
    }

    /// Refresh normally, retaining the last joint solve for commands that report its outcome.
    fn refresh_with_joint_report(&mut self, want_joint_report: bool) -> Option<solidcraft_doc::joints::Solution> {
        self.deferred_dirty = false;
        let mut solved = None;
        // An unsettled design is looked at again at each refresh: its readers show the reason
        // for as long as it is so, and the first refresh after it is put right sees that.
        if self.joint_unsettled_now {
            self.joints_settled = None;
        }
        // Outside a command the design is as its joints left it, until its captured moves are replayed.
        let outside = self.stood.is_none();
        if outside {
            self.stood = self.placed_by_welds_and_joints();
        }
        // A part whose joint was deleted, or that was grounded, stays where it is shown.
        let done = self.doc.starts_no_longer_needed();
        if !done.is_empty() {
            for o in self.doc_mut().occurrences.iter_mut().filter(|o| done.contains(&o.id)) {
                o.base_transform = None;
            }
        }
        // The sketches this evaluation may leave out (rolled back, suppressed) are looked at first.
        self.doc.find_sheet_holds(&self.model, &mut self.sheet_holds);
        // Welds sized by expressions take the parameters' values before their beads are laid.
        self.follow_weld_expressions();
        self.model.set_background_checks(self.background_checks && !self.is_copy);
        // With a named joint value held by a drag, the design as it was held.
        let evaluated = match self.held_design() {
            Some(held) => self.model.evaluate_shared(&held),
            None => self.evaluate_with_drag(),
        };
        self.model.set_background_checks(false);
        // What the first evaluation read of the joints' values, for the settle rule below.
        let named_values = self.doc.has_joint_value_params() && self.joint_value_hold.is_none();
        let mut evaluated_for = named_values.then(|| self.doc.clone());
        if evaluated {
            self.evaluations = self.evaluations.saturating_add(1);
        }
        self.sync_capture_position_state();
        // Component Pattern features keep their count/spacing expressions; place their copies
        // after the model rebuild so a parameter change updates the placements (#12116).
        // Only a design with such a Pattern is touched, and only when the placements change: the
        // live document stays the same document otherwise (undo, checkpoints and Save rely on it).
        let patterns_components = has_component_pattern(&self.doc);
        let no_keep = std::collections::BTreeSet::new();
        if patterns_components {
            self.reconcile_component_patterns_if_changed(&no_keep);
        }
        self.revision += 1;
        self.prune_occurrence_state();
        self.prune_joint_origin_state();
        // A Thickness analysis's limits given as expressions follow the parameters they name.
        self.follow_thickness_limits();
        // Looked at only when what the groups can name has changed, not on every refresh.
        let stamp = self.doc.browser_stamp();
        if stamp != self.browser_stamp {
            if let Some((groups, order)) = self.doc.browser_pruned() {
                let d = self.doc_mut();
                (d.browser_groups, d.browser_order) = (groups, order);
            }
            self.browser_stamp = self.doc.browser_stamp();
        }

        // Occurrences moved by expressions follow the parameters they name (#8192); features that
        // read where a part is placed are evaluated again for where it now is.
        if cmd::follow_expressed_moves(self) {
            self.evaluate_after_occurrence_move(patterns_components, &no_keep);
            if named_values {
                evaluated_for = Some(self.doc.clone());
            }
        }
        self.prune_sheet_sketch_edit();
        let held = std::mem::take(&mut self.hold_after_body_move);
        let mut jointed_copies = std::collections::BTreeSet::new();
        // Joints follow the geometry their origins snap to.
        if !self.doc.assembly.joints.is_empty() {
            if !held.is_empty() {
                cmd::joints::hold_after_body_move(self, &held);
            }
            // A solve that moves parts changes what features reading where a part is placed
            // (a mirror of a placed body, or a component pattern whose seed moved) make: the
            // model is evaluated again for the placements the design now holds, and the joints
            // solved for that model, a few times at most.
            let mut evaluated_after_solve = false;
            // A joint's named value may change the model once: the model is evaluated again for
            // the values the solve came to, and those joints are solved again; the values may not
            // change then (a feature that moves what a joint sits on would never settle). One
            // solve more than the evaluations, to see that.
            let mut value_evaluated = false;
            // The values and placements the solves begin with, for a design that never settles.
            // Taken after the component patterns placed their copies: a count that changed has
            // changed the Pattern's own list too, which the way back leaves as it is.
            let started = named_values.then(|| self.doc.clone());
            let rounds = if named_values { 4 } else { 3 };
            for round in 0..rounds {
                let before = self.doc.clone();
                if let Some(solution) = self.solve_joints() {
                    jointed_copies = solution.jointed_copies.clone();
                    solved = Some(solution);
                }
                // Values that move matter when a feature reads one.
                let moved_values = evaluated_for.as_ref().is_some_and(|read| self.doc.moved_joint_values_with_readers(read));
                if moved_values && value_evaluated {
                    if let (Some(read), Some(start)) = (evaluated_for.clone(), started.clone()) {
                        self.fail_unsettled_readers(&read, &start);
                    }
                    evaluated_after_solve = false;
                    break;
                }
                let moved = !Arc::ptr_eq(&before, &self.doc) && joint_solve_moved(&before.occurrences, &self.doc.occurrences);
                drop(before);
                if !moved_values && !moved {
                    evaluated_after_solve = false;
                    break;
                }
                // Parts still move after three evaluations: this solve's placements are kept and the
                // model is not evaluated for them again.
                if round == 3 {
                    break;
                }
                self.evaluate_after_occurrence_move(patterns_components, &jointed_copies);
                evaluated_after_solve = true;
                if moved_values {
                    value_evaluated = true;
                }
                if named_values {
                    evaluated_for = Some(self.doc.clone());
                }
            }
            // Welds sized by a joint's named value take the one the solves ended with.
            if named_values {
                self.follow_weld_expressions();
            }
            if want_joint_report && evaluated_after_solve {
                solved = Some(solidcraft_doc::joints::solve(&self.doc, &self.model.state()));
            }
        } else {
            // No joints: nothing is in error, and a later solve (an undo that brings a joint back
            // to the same design and model) is not skipped as settled (#27039).
            self.joints_settled = None;
            self.cam_tables_settled = None;
            if !self.joint_issues.is_empty() {
                self.joint_issues = Default::default();
            }
        }
        // Mirrored occurrences follow their sources, where the joints left them.
        let gen_before_mirrors = self.doc_generation;
        cmd::follow_mirrors(self);
        if patterns_components && self.doc_generation != gen_before_mirrors {
            if solved.is_none() && !self.doc.assembly.joints.is_empty() {
                jointed_copies = solidcraft_doc::joints::solve(&self.doc, &self.model.state()).jointed_copies;
            }
            if self.reconcile_component_patterns_if_changed(&jointed_copies) {
                self.evaluate_design();
                self.evaluations = self.evaluations.saturating_add(1);
            }
        }
        cmd::motion::associative::refresh(self);
        self.refresh_section_attachments();
        if let Some(id) = self.active_sketch
            && self.doc.feature(id).is_none()
        {
            self.active_sketch = None;
            self.sketching_view = None;
        }
        self.release_left();
        self.note_body_origins();
        self.refreshed_doc = (!self.model.is_stale()
            && !self.model.no_cache
            && self.model.primed_count() == 0
            && !self.model.checking_features()
            && !self.model.has_pending_import_checks()
            && self.pending_moves.is_empty()
            && self.pending_move_records.is_empty()
            && self.active_sketch.is_none()
            && self.model.fingerprinted_for(&self.doc))
        .then(|| {
            (
                Arc::as_ptr(&self.doc) as usize,
                Arc::downgrade(&self.model.state()),
                self.model.validation(),
                solidcraft_doc::kernel::heals_tolerance_defects(),
            )
        });
        self.joint_unsettled_now = self.joint_param_cycle.is_some();
        if outside {
            self.stood = None;
        }
        solved
    }

    /// [`solidcraft_doc::Model::evaluate`] of the design, held as [`Session::held_design`] says.
    fn evaluate_design(&mut self) {
        match self.held_design() {
            Some(held) => self.model.evaluate(&held),
            None => self.model.evaluate(&self.doc),
        };
    }

    /// While per-frame commands run ([`Session::joint_value_hold`]): the design with each named
    /// joint value as it was before the first frame, for the model to read. Its motion links and
    /// limits are left out of the copy, so the value reads as it was held. `None` otherwise.
    fn held_design(&self) -> Option<Arc<Document>> {
        let hold = self.joint_value_hold.as_ref()?;
        if !self.doc.has_joint_value_params() {
            return None;
        }
        let mut held = (*self.doc).clone();
        let named: Vec<(u64, usize)> = held
            .assembly
            .joints
            .iter()
            .flat_map(|j| j.value_params.iter().enumerate().filter(|(_, n)| n.is_some()).map(|(i, _)| (j.id, i)))
            .collect();
        for j in &mut held.assembly.joints {
            let named_here: Vec<usize> = (0..j.value_params.len()).filter(|i| j.value_param(*i).is_some()).collect();
            for i in named_here {
                if let Some(&v) = hold.values.get(&(j.id, i)) {
                    if j.values.len() <= i {
                        j.values.resize(i + 1, 0.0);
                    }
                    if let Some(slot) = j.values.get_mut(i) {
                        *slot = v;
                    }
                    if let Some(limit) = j.limits.get_mut(i) {
                        *limit = None;
                    }
                }
            }
        }
        held.assembly.links.retain(|l| !named.contains(&(l.b, l.ib)));
        Some(Arc::new(held))
    }

    /// After the design stored what its results have already (the names of bodies, say): give the
    /// results its fingerprints, so none is evaluated again. The first `keep` stand
    /// ([`solidcraft_doc::Model::pinned_prefix`]). While a drag holds named joint values the
    /// results are those of the held design and get its fingerprints: with the design's own, what
    /// reads a value the drag changed would be taken as built when the drag ends.
    pub(crate) fn keep_results(&mut self, keep: usize) {
        match self.held_design() {
            Some(held) => {
                self.model.refingerprint_shared(&held, 0);
                // The held design is dropped here, and another may get its address.
                self.model.forget_fingerprints();
            }
            None => self.model.refingerprint_shared(&self.doc, keep),
        }
    }

    /// The release of a held drag built what reads the named joint values: as after a command, welds
    /// go to the new copies of their parts, and weld-on parts go along with the face they stand on,
    /// in the drag's one undo step. `before` is the design with the values held, `was` its model,
    /// `copies` the copies it had.
    fn follow_released_values(&mut self, before: &Arc<Document>, was: &Arc<ModelState>, copies: &cmd::weld_along::CopiesBefore) {
        if !self.doc.welds.is_empty() {
            let patterned = has_component_pattern(before) || has_component_pattern(&self.doc);
            cmd::weld_along::follow_copies(self, before, copies, patterned);
        }
        if !self.doc.weld_parts.is_empty()
            && let Err(why) = cmd::weld_on::keep::trim(self, before)
        {
            log::warn!("weld-on parts after a joint drag: {why}");
        }
        if let Some((doc, was)) = cmd::weld_on::keep::since(self, before, Some(was))
            && !Arc::ptr_eq(&was, &self.model.state())
            && let Err(why) = cmd::weld_on::keep::follow(self, &doc, &was)
        {
            log::warn!("weld-on parts after a joint drag: {why}");
        }
    }

    /// Start or end the hold of [`Session::joint_value_hold`] for command `id` with `params`: a
    /// `joint.drive` or `joint.reach` with `frame: true` is a frame of a drag on the design, which
    /// takes the named values as they are now unless they are held already. Any command without
    /// it, the release included, ends the hold with one refresh that builds what reads the values
    /// the drag came to. If that finds a feature changing a value it reads, the command fails and
    /// the design goes back to where the drag started.
    fn hold_joint_values(&mut self, id: &str, params: &Value) -> Result<()> {
        let frame = matches!(id, "joint.drive" | "joint.reach") && params.get("frame").and_then(Value::as_bool) == Some(true);
        if frame {
            if self.joint_value_hold.is_none() && self.doc.has_joint_value_params() {
                self.joint_hold_pushed = false;
                self.joint_hold_superseded.clear();
                self.joint_value_hold = Some(Arc::new(JointHold {
                    values: self.doc.joint_value_params().into_iter().map(|p| ((p.joint, p.index), p.value.v)).collect(),
                    start: self.doc.clone(),
                    unsettled: self.joint_unsettled_now,
                    undo_len: self.undo.len(),
                    ids: self.ids.clone(),
                    design_revision: self.design_revision.clone(),
                    pending_joint_bases: self.pending_joint_bases.clone(),
                }));
            }
            return Ok(());
        }
        if self.joint_value_hold.is_none() {
            return Ok(());
        }
        // The copies and the pieces of joined Patterns as the frames left them, of the design as it
        // is still held: what the build below adds is new.
        self.note_pattern_pieces();
        let copies = self.snapshot_copy_bodies();
        // The design and model of the last frame, its values still held: what welds and weld-on parts
        // are followed from.
        cmd::weld_along::look_at_copies(self);
        let welded = !self.doc.welds.is_empty() || !self.doc.weld_parts.is_empty();
        let held = welded.then(|| (self.held_design().unwrap_or_else(|| self.doc.clone()), self.model.state()));
        let Some(hold) = self.joint_value_hold.take() else { return Ok(()) };
        self.joint_hold_pushed = false;
        let superseded = std::mem::take(&mut self.joint_hold_superseded);
        self.joint_param_cycle = None;
        // A cycle found now fails the release and puts the start design back.
        self.joint_release_refused = !hold.unsettled;
        self.refresh();
        self.joint_release_refused = false;
        match self.joint_param_cycle.take() {
            Some(why) if !hold.unsettled => {
                self.undo.truncate(hold.undo_len);
                for (at, dropped) in superseded {
                    self.redo.insert(at.min(self.redo.len()), dropped);
                }
                self.ids = hold.ids.clone();
                self.design_revision = hold.design_revision.clone();
                self.pending_joint_bases = hold.pending_joint_bases.clone();
                self.doc_generation = self.doc_generation.wrapping_add(1);
                self.doc = hold.start.clone();
                // Brought back as it was, not moved from where the refused solve left it.
                self.stood = None;
                self.refresh();
                Err(EngineError::Other(why))
            }
            _ => {
                // As after a command: joined Patterns' pieces keep their names, new copies look
                // like their source and new rows get their item numbers.
                let built = self.doc.clone();
                self.settle_pattern_names();
                let numbered = self.doc.clone();
                if cmd::record_item_numbers(self) {
                    self.refresh_render(&numbered);
                }
                self.inherit_new_copy_appearances(&copies);
                self.pin_body_names();
                self.pin_dropped_link_names();
                self.settle_cap_names();
                if let Some((before, was)) = held {
                    self.follow_released_values(&before, &was, &copies);
                    // (an undo right after gives none of their ids to something else, #28014)
                    self.issued_ids = self.issued_ids.max(self.doc.next_id);
                }
                if !Arc::ptr_eq(&built, &self.doc) && *built != *self.doc {
                    self.commit_design_token();
                }
                // The frames kept every step they pushed: the history is trimmed once, now.
                self.trim_undo_history();
                Ok(())
            }
        }
    }

    /// End the hold of a drag whose frames ran on the design with `frame` ([`Session::joint_value_hold`])
    /// without another command: its release, which builds once what reads the values the drag
    /// came to. Nothing when no hold is on; an error, with the design back where the drag began,
    /// when a feature changes a value it reads.
    pub fn end_joint_value_hold(&mut self) -> Result<()> {
        if frames::depth() > 0 {
            return Ok(());
        }
        self.hold_joint_values("", &Value::Null)
    }

    /// Take `before` as the newest undo step, and end what could be redone in its part (the other
    /// parts' redo steps still hold, as undo puts back only the part a step changed). With `keep`
    /// the history is not trimmed yet and the redo steps dropped are returned with their places,
    /// for a command that is then refused; without it they are gone.
    fn push_step(&mut self, before: Snapshot, keep: bool) -> Vec<(usize, Snapshot)> {
        let part = before.part;
        self.undo.push(before);
        if !keep {
            self.trim_undo_history();
            self.redo.retain(|step| step.part != part);
            return Vec::new();
        }
        let mut dropped = Vec::new();
        let mut kept = Vec::with_capacity(self.redo.len());
        for (at, step) in std::mem::take(&mut self.redo).into_iter().enumerate() {
            if step.part == part {
                dropped.push((at, step));
            } else {
                kept.push(step);
            }
        }
        self.redo = kept;
        dropped
    }

    /// [`Session::push_step`] for a command that may be a frame of a held drag: the first frame
    /// pushes the step (its `before` is the design the drag began with), the frames after it
    /// push none, and `None` says so.
    fn push_drag_step(&mut self, before: Snapshot, keep: bool) -> Option<Vec<(usize, Snapshot)>> {
        if self.joint_value_hold.is_some() {
            if self.joint_hold_pushed {
                return None;
            }
            self.joint_hold_pushed = true;
            let dropped = self.push_step(before, keep);
            self.joint_hold_superseded = dropped.clone();
            return Some(dropped);
        }
        Some(self.push_step(before, keep))
    }

    /// A refresh found a feature that changes a joint value it reads: the reason is kept for the
    /// command to fail with, and the readers show it as their error meanwhile.
    fn fail_unsettled_readers(&mut self, read: &Document, start: &Document) {
        let why = self.joint_param_cycle_message(read);
        let readers: Vec<u64> = self
            .doc
            .joint_values_moved_since(read)
            .into_iter()
            .flat_map(|p| self.doc.features_using_param(&p.name))
            .collect::<std::collections::BTreeSet<u64>>()
            .into_iter()
            .collect();
        // The design goes back to the values and placements the solves began with, and the
        // model is built for them: model and design agree, and a design that stays unsettled
        // does not creep one solve further with each refresh.
        // (Not when the command is refused and puts its design back anyway.)
        if !(self.joint_release_refused || self.joint_cycle_refused && frames::depth() > 0) {
            let doc = self.doc_mut();
            doc.assembly.joints.clone_from(&start.assembly.joints);
            doc.occurrences.clone_from(&start.occurrences);
            if self.stood.is_some() {
                self.stood = Some(self.doc.clone());
            }
            self.evaluate_design();
            self.evaluations = self.evaluations.saturating_add(1);
            self.joints_settled = None;
            self.model.mark_failed(&readers, &why);
        }
        self.joint_param_cycle = Some(why);
    }

    /// The reason a refresh refused to settle: `read` is the design the model was evaluated for;
    /// the named joint values are not what the model read, after the model was evaluated again
    /// for them.
    fn joint_param_cycle_message(&self, read: &Document) -> String {
        let moved = self.doc.joint_values_moved_since(read);
        let first = moved.iter().find(|p| !self.doc.features_using_param(&p.name).is_empty()).or(moved.first());
        let Some(first) = first else { return "a joint value changes the model that reads it".into() };
        let name = &first.name;
        let list = |names: Vec<String>| names.into_iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
        let readers: Vec<String> =
            self.doc.features_using_param(name).into_iter().filter_map(|id| self.doc.feature(id)).take(3).map(|f| f.name.clone()).collect();
        // The joints whose values moved with it: the loop the readers' geometry reaches.
        let was = solidcraft_doc::joints::joint_values(&read.assembly);
        let now = solidcraft_doc::joints::joint_values(&self.doc.assembly);
        let mut joints: Vec<String> = self
            .doc
            .assembly
            .joints
            .iter()
            .filter(|j| {
                let (a, b) = (was.get(&j.id), now.get(&j.id));
                a.zip(b).is_some_and(|(a, b)| {
                    a.iter().zip(b).enumerate().any(|(i, (x, y))| {
                        let tolerance = if j.kind.is_angle(i) {
                            solidcraft_doc::joints::SOLVED_PLACEMENT_RAD
                        } else {
                            solidcraft_doc::joints::SOLVED_PLACEMENT_MM
                        };
                        (x - y).abs() > tolerance
                    })
                })
            })
            .map(|j| j.name.clone())
            .collect();
        joints.truncate(4);
        if joints.is_empty() {
            joints.push(first.joint_name.clone());
        }
        let (readers_text, uses, changes) = match readers.len() {
            0 => ("the features that use it".to_string(), "use", "change"),
            1 => (list(readers), "uses", "changes"),
            _ => (list(readers), "use", "change"),
        };
        let (joint_word, sit) = if joints.len() == 1 { ("joint", "sits") } else { ("joints", "sit") };
        format!(
            "`{name}` is circular: {readers_text} {uses} it and {changes} geometry that {joint_word} {} {sit} on, which changes `{name}`. \
             Put the joint origin on geometry the feature does not change (an origin plane, an earlier sketch point).",
            list(joints)
        )
    }

    /// Reconcile component pattern copies against the current model and occurrence poses,
    /// returning `true` when the document changed. Preserves the existing transform of every
    /// occurrence in `keep` (copies placed by an explicit joint) before comparing against
    /// `self.doc`, so unchanged refreshes keep the exact same `Arc<Document>`.
    fn reconcile_component_patterns_if_changed(&mut self, keep: &std::collections::BTreeSet<u64>) -> bool {
        let Some(doc) = reconciled_component_patterns(&self.doc, &self.model.state(), keep) else {
            return false;
        };
        self.set_doc(doc);
        true
    }

    /// Re-evaluate the model after occurrences moved (by expressed moves or a joint solve),
    /// placing component pattern copies from any moved seed before the model rebuilds and again
    /// if that rebuild changes geometry a pattern reads.
    fn evaluate_after_occurrence_move(&mut self, patterns_components: bool, keep: &std::collections::BTreeSet<u64>) {
        if patterns_components {
            self.reconcile_component_patterns_if_changed(keep);
        }
        self.evaluate_design();
        self.evaluations = self.evaluations.saturating_add(1);
        self.sync_capture_position_state();
        if patterns_components && self.reconcile_component_patterns_if_changed(keep) {
            self.evaluate_design();
            self.evaluations = self.evaluations.saturating_add(1);
            self.sync_capture_position_state();
        }
    }

    /// Whether [`Session::refresh_with_joint_report`] just finished refreshing this exact
    /// document and model state during the current command, so `execute`'s post-command
    /// [`Session::refresh_from`] need not evaluate the timeline a second time.
    pub(crate) fn already_refreshed(&self) -> bool {
        self.refreshed_doc.as_ref().is_some_and(|(doc_ptr, state_weak, validation, heal)| {
            *doc_ptr == Arc::as_ptr(&self.doc) as usize
                && state_weak.strong_count() > 0
                && std::sync::Weak::as_ptr(state_weak) == Arc::as_ptr(&self.model.state())
                && !self.sketch_finish_pending
                && !self.model.is_stale()
                && !self.model.no_cache
                && self.model.primed_count() == 0
                && !self.model.checking_features()
                && !self.model.has_pending_import_checks()
                && self.pending_moves.is_empty()
                && self.pending_move_records.is_empty()
                && self.active_sketch.is_none()
                && self.model.validation() == *validation
                && solidcraft_doc::kernel::heals_tolerance_defects() == *heal
                && self.model.fingerprinted_for(&self.doc)
        })
    }

    /// After a command stores results the model already evaluated (solved sketch points adopted
    /// after a refresh, a copy's look), point the refresh record at the document that now holds
    /// them, so the command's end does not evaluate the timeline again.
    fn keep_refreshed_doc(&mut self, before: usize) {
        if let Some((doc_ptr, state_weak, validation, heal)) = self.refreshed_doc.clone()
            && doc_ptr == before
            && state_weak.strong_count() > 0
            && std::sync::Weak::as_ptr(&state_weak) == Arc::as_ptr(&self.model.state())
            && self.model.validation() == validation
            && solidcraft_doc::kernel::heals_tolerance_defects() == heal
        {
            self.refreshed_doc = Some((Arc::as_ptr(&self.doc) as usize, state_weak, validation, heal));
        }
    }

    /// The design as it is, for [`Session::stood`], when it has welds and joints; `None` in any
    /// other, where no solve needs it.
    fn placed_by_welds_and_joints(&self) -> Option<Arc<Document>> {
        (!self.doc.welds.is_empty() && !self.doc.assembly.joints.is_empty()).then(|| self.doc.clone())
    }

    /// Solve the joints, unless nothing they read changed since this session last solved them:
    /// the model is the one that solve read and the design is as the solve left it, including
    /// which component patterns are active. A command that refreshes on
    /// its own (a parameter change) is refreshed again after it, and that second solve would
    /// find every occurrence where it is.
    fn solve_joints(&mut self) -> Option<solidcraft_doc::joints::Solution> {
        let state = self.model.state();
        // A capture must have verified its geometry during evaluation. A subsequent
        // write (including capture sync) detaches the document and invalidates the proof.
        if let Some(placed) = &self.joints_settled
            && placed.drag == DragProof::Moved
            && Arc::ptr_eq(&placed.doc, &self.doc)
            && placed.model.as_ptr() == Arc::as_ptr(&state)
            && self.can_keep_drag_solution()
        {
            self.remember_placement(DragProof::Unchanged);
            return None;
        }
        let settled = self.joints_settled.as_ref().is_some_and(|SettledJoints { doc, model, drag }| {
            matches!(drag, DragProof::Unverified | DragProof::Unchanged)
                && std::sync::Weak::as_ptr(model) == Arc::as_ptr(&state)
                && (Arc::ptr_eq(doc, &self.doc)
                    || (same_but_features(doc, &self.doc) && doc.inactive_pattern_occurrences() == self.doc.inactive_pattern_occurrences()))
        });
        if settled {
            return None;
        }
        let generation = self.doc_generation;
        // Read only where a part moved since: most solves follow an edit that moves none.
        let stood = self.stood.as_ref().filter(|stood| !same_placements(stood, &self.doc)).map(|stood| solidcraft_doc::joints::worlds_by_id(stood));
        let solved = cmd::joints::place(self, stood);
        if self.stood.is_some() {
            self.stood = Some(self.doc.clone());
        }
        self.record_joints_placed(&solved);
        if self.doc_generation == generation
            && self.joint_issues.is_empty()
            && !self.stop.is_stopped()
            && let Some(placed) = &mut self.joints_settled
        {
            placed.drag = DragProof::Unchanged;
        }
        Some(solved)
    }

    /// The joints in error and in conflict as the last solve after a change to the design found
    /// them (#27039); a joint no longer in the design may still be named.
    pub fn joint_issues(&self) -> &JointIssues {
        &self.joint_issues
    }

    /// [`Session::joint_issues`] to compare a change with: of a design just opened, whose joints nothing
    /// has solved yet, they are read now, or a joint that was saved failing would pass for one the change
    /// broke (#43993). Solves at most once, and never without joints.
    pub(crate) fn joint_issues_before_a_change(&mut self) -> Arc<JointIssues> {
        if !self.joint_issues_known && !self.doc.assembly.joints.is_empty() {
            self.joint_issues = Arc::new(JointIssues::of(&solidcraft_doc::joints::solve(&self.doc, &self.model.state())));
            self.joint_issues_known = true;
        }
        self.joint_issues.clone()
    }

    /// The joints were just solved for this design and model and the design moved to the
    /// solution: the refresh after the command need not solve them again unless the model
    /// changes (see [`Session::solve_joints`]). `joint.reach` says so after its own solve, which
    /// every frame of a joint drag runs.
    pub(crate) fn joints_placed(&mut self) {
        self.remember_placement(DragProof::Unverified);
    }

    fn remember_placement(&mut self, drag: DragProof) {
        self.joints_settled = Some(SettledJoints { doc: self.doc.clone(), model: Arc::downgrade(&self.model.state()), drag });
    }

    /// Record that cam link tables are up to date for the current document and model state.
    pub(crate) fn cam_tables_recorded(&mut self) {
        self.cam_tables_settled = Some((self.doc.clone(), Arc::downgrade(&self.model.state())));
    }

    /// The document at which cam link tables were last refreshed for the current model state.
    pub(crate) fn settled_cam_doc(&self) -> Option<Arc<Document>> {
        let state = self.model.state();
        self.cam_tables_settled.as_ref().filter(|(_, model)| std::sync::Weak::as_ptr(model) == Arc::as_ptr(&state)).map(|(doc, _)| doc.clone())
    }

    /// Like [`Session::joints_placed`], and also records the solve's errors and conflicts so
    /// [`Session::joint_issues`] stays in step when [`Session::solve_joints`] skips re-solving.
    pub(crate) fn record_joints_placed(&mut self, solved: &solidcraft_doc::joints::Solution) {
        self.joints_placed();
        self.joint_issues_known = true;
        let mut issues = JointIssues::of(solved);
        if let Some(hint) = solidcraft_doc::joints::flip_that_fits(&self.doc, &self.model.state(), solved) {
            for why in issues.conflicts.values_mut() {
                why.push_str(&hint);
            }
        }
        if *self.joint_issues != issues {
            self.joint_issues = Arc::new(issues);
        }
    }

    /// [`Session::refresh`] after the design changed from `previous`; a change that only renamed
    /// a body, a feature or a parameter (or undid or redid such a rename) renames it in the model
    /// instead, which keeps every result and mesh (#3044, #611).
    fn refresh_from(&mut self, previous: &Arc<Document>, visibility_restored: bool) {
        let rename = self.follow_body_rename(previous, visibility_restored);
        if !self.already_refreshed()
            && let Some((old, new, true)) = &rename
            && self.rename_body_in_model(previous, old, new)
        {
            return;
        }
        // A feature's name labels it and builds nothing.
        if let Some(id) = self.doc.feature_rename_from(previous)
            && self.model.rename_feature(&self.doc, id)
        {
            self.revision += 1;
            return;
        }
        // A parameter's name changes no value (#611).
        if let Some((old, new)) = self.doc.param_rename_from(previous)
            && self.model.rename_param(previous, &self.doc, &old, &new)
        {
            self.revision += 1;
            return;
        }
        // A deferred edit leaves the design for the last edit of its run to evaluate.
        if !self.already_refreshed() && !self.deferred_dirty {
            if visibility_restored {
                // Brought back as it was, not moved from where this command found it.
                self.stood = None;
                self.refresh_as_designed();
            } else {
                self.hold_sheet_sketches_for_edit();
                self.refresh();
            }
        }
    }

    /// The body rename that turned `previous` into the design ([`Session::body_rename`]), after
    /// what is kept by name, not in the model, followed it.
    fn follow_body_rename(&mut self, previous: &Arc<Document>, visibility_restored: bool) -> Option<(String, String, bool)> {
        let rename = self.body_rename(previous);
        // Undo/redo restored visibility in the target document's names already. Remapping
        // those names again can transfer a deleted body's stale hide to the restored body.
        if !visibility_restored {
            self.follow_construction_renames(previous);
            let renames: std::collections::BTreeMap<String, String> =
                rename.as_ref().map(|(old, new, _)| (old.clone(), new.clone())).into_iter().collect();
            self.remap_hidden_bodies_map(previous, &self.model.state(), &renames);
        }
        rename
    }

    /// Rename body `old` to `new` in the model after the design changed from `previous` by that
    /// alone. False, leaving the model as it was, when the design must be evaluated.
    fn rename_body_in_model(&mut self, previous: &Arc<Document>, old: &str, new: &str) -> bool {
        let before_model = self.model.state();
        if !self.model.rename_body(&self.doc, old, new) {
            return false;
        }
        self.revision += 1;
        let renamed_doc = self.doc.clone();
        if !self.doc.assembly.joints.is_empty() {
            let _ = self.solve_joints();
        }
        if Arc::ptr_eq(&renamed_doc, &self.doc) {
            self.body_name_change = self.keep_body_rename(previous, &before_model, old.into(), new.into());
        }
        true
    }

    /// [`Session::refresh_from`] after one of the body renames of a command that has several
    /// (`body.rename` of `bodies`). Where the design must be evaluated, it is once, after the
    /// last of them ([`Session::finish_renames`]): until then the model has the bodies' new names
    /// and nothing else, and `owed` keeps the model to evaluate over. A rename that may give other
    /// bodies other names, which the next one reads, evaluates the design at once.
    pub(crate) fn refresh_renamed(&mut self, previous: &Arc<Document>, owed: &mut Option<Box<Model>>) {
        let rename = self.follow_body_rename(previous, false);
        if let Some((old, new, true)) = &rename {
            if owed.is_none() && self.rename_body_in_model(previous, old, new) {
                return;
            }
            let evaluated = owed.is_none().then(|| Box::new(self.model.clone()));
            if self.model.rename_body_until_evaluated(&self.doc, old, new) {
                if evaluated.is_some() {
                    *owed = evaluated;
                }
                return;
            }
        }
        self.finish_renames(owed);
        if !self.already_refreshed() && !self.deferred_dirty {
            self.refresh();
        }
    }

    /// Evaluate the design the renames of [`Session::refresh_renamed`] left to be evaluated.
    pub(crate) fn finish_renames(&mut self, owed: &mut Option<Box<Model>>) {
        if let Some(model) = owed.take() {
            self.model = *model;
            self.refresh();
        }
    }

    /// The most recent rename, while both snapshots it produced are still current.
    pub fn body_name_change(&self) -> Option<&BodyNameChange> {
        self.body_name_change
            .as_ref()
            .filter(|change| change.after_doc.as_ptr() == Arc::as_ptr(&self.doc) && change.after_model.as_ptr() == Arc::as_ptr(&self.model.state()))
    }

    fn keep_body_rename(
        &self,
        previous: &Arc<Document>,
        before: &Arc<solidcraft_doc::ModelState>,
        old: String,
        new: String,
    ) -> Option<BodyNameChange> {
        let after = self.model.state();
        let (before_body, after_body) = (before.body(&old)?, after.body(&new)?);
        let component = previous.model_body_component(before_body);
        if self.doc.model_body_component(after_body) != component || previous.model_body_offset(before_body) != self.doc.model_body_offset(after_body)
        {
            return None;
        }
        // A definition name that could also be another body's placement label or fallback key
        // can change that body's world name. Let the usual rebuild resolve those cases.
        let assembled = !self.doc.occurrences.is_empty();
        if assembled
            && ([&old, &new].into_iter().any(|name| name.contains(" (") || name.contains("@occ["))
                || self.doc.occurrences.iter().any(|occurrence| occurrence.component == 0))
        {
            return None;
        }
        let placed_names = if !assembled || component == 0 {
            std::collections::BTreeMap::from([(old.clone(), new.clone())])
        } else {
            let before_names = solidcraft_doc::WorldNames::new(previous, before);
            let after_names = solidcraft_doc::WorldNames::new(&self.doc, &after);
            self.doc
                .component_placement_paths(component)?
                .into_iter()
                .map(|path| (before_names.name(&old, component, &path), after_names.name(&new, component, &path)))
                .collect()
        };
        let world = if assembled {
            self.world_cache.lock().ok().and_then(|mut slot| {
                let cache = slot.as_mut()?;
                if !Arc::ptr_eq(&cache.doc, previous) || !Arc::ptr_eq(&cache.model, before) || !cache.same_placement(self) {
                    return None;
                }
                let world = cache.world.as_mut().ok()?;
                let previous = Arc::downgrade(world);
                Arc::make_mut(world).follow_body_rename(&placed_names, after_body);
                cache.doc = self.doc.clone();
                cache.model = after.clone();
                cache.frames = Arc::default();
                Some((previous, Arc::downgrade(world)))
            })
        } else {
            Some((Arc::downgrade(before), Arc::downgrade(&after)))
        };
        Some(BodyNameChange {
            before_doc: Arc::downgrade(previous),
            after_doc: Arc::downgrade(&self.doc),
            before_model: Arc::downgrade(before),
            after_model: Arc::downgrade(&after),
            world,
            old,
            new,
            component,
            feature: after_body.feature,
            placed_names,
        })
    }

    /// Pin the name of every body the features made, as if the body had been renamed to it, and
    /// reserve the `Body<N>` names, so that no later command renames a body or hands its number
    /// to another. It is part of the command that made the bodies. A design saved before names
    /// were pinned is pinned as it opens ([`Self::opened_at`]), with the names it was saved
    /// with; one made in memory ([`Self::new`]) by its first command that changes it, with the
    /// names it has after that command (a delete, reorder, suppress or rollback renumbers the
    /// later counted bodies once).
    ///
    /// Skipped when nothing the pass reads changed since the last one: the features (with the
    /// names they pin), the reserved names, configuration table and the model's results. A joint
    /// drag frame changes only where occurrences are and the joints' values; walking every feature's result for it
    /// took 40 ms a frame in a 5,484-feature assembly. The model is compared by allocation: the
    /// weak reference keeps the allocation, so a later model can't be mistaken for it.
    pub(crate) fn pin_body_names(&mut self) {
        if self.model.is_stale() {
            return;
        }
        let state = self.model.state();
        let unchanged = self.names_pinned.as_ref().is_some_and(|(doc, model)| {
            std::sync::Weak::as_ptr(model) == Arc::as_ptr(&state)
                && (Arc::ptr_eq(doc, &self.doc)
                    || (doc.features == self.doc.features
                        && doc.reserved_body_names == self.doc.reserved_body_names
                        && doc.configs == self.doc.configs))
        });
        if unchanged {
            return;
        }
        #[cfg(test)]
        {
            self.body_name_passes += 1;
        }
        self.pin_body_names_pass();
        if !self.model.state().origins_known() && self.doc.features.iter().any(|f| f.material.is_some()) {
            // A model from before origins were saved can't say which pieces this material is of.
            let kept = self.model.kept().map(|k| k.rebuilt());
            self.rebuild_from_nothing(kept);
        }
        self.note_body_origins();
        self.note_copied_bodies();
        self.names_pinned = Some((self.doc.clone(), Arc::downgrade(&self.model.state())));
    }

    /// Note in the design which Frame Member or Endplate Connector each body comes from, as the model
    /// has them ([`solidcraft_doc::Document::body_origins`]): a body's material is that step's by it.
    pub(crate) fn note_body_origins(&mut self) {
        if self.model.is_stale() {
            return;
        }
        let origins = self.model.state().body_origins(&self.doc);
        if origins == *self.doc.body_origins {
            return;
        }
        // No result reads it, so none is evaluated again.
        let keep = self.model.pinned_prefix(&self.doc, &[]);
        self.doc_mut().body_origins = Arc::new(origins);
        if !self.model.is_shown_only() {
            self.keep_results(keep);
        }
    }

    /// The Extrudes, Patches and Extract Faces that count their bodies (no `Feature::names_by_pick`)
    /// while each of their picks makes one of its own.
    pub(crate) fn counted_with_a_body_per_pick(&self) -> Vec<u64> {
        let own = |(i, f): &(usize, &solidcraft_doc::Feature)| {
            f.counts_bodies_of_picks()
                && self.model.results.get(*i).filter(|r| r.id == f.id).or_else(|| self.model.result(f.id)).is_some_and(|r| {
                    let made = || r.state.bodies.iter().filter(|b| b.feature == f.id && !b.kept_removed).count();
                    r.error.is_none()
                        && !r.skipped
                        && !r.stale
                        && !r.is_unkept()
                        && f.makes_a_body_per_pick(made())
                        && solidcraft_doc::each_pick_makes_a_body(&r.state, f)
                })
        };
        self.doc.features.iter().enumerate().filter(own).map(|(_, f)| f.id).collect()
    }

    /// The faces the pieces of each Unstitch of a whole body are made from (`Feature::pieces_by_face`,
    /// #46046), where the feature doesn't say so yet.
    fn pieces_of_faces(&self) -> Vec<(u64, Vec<solidcraft_doc::PieceOfFace>)> {
        let unstitched = |(_, f): &(usize, &solidcraft_doc::Feature)| {
            matches!(&f.kind, solidcraft_doc::FeatureKind::Unstitch { faces, edges, .. } if faces.is_empty() && edges.is_empty())
                && !self.doc.unstitch_names_unsettled.contains(&f.id)
        };
        let list = |(i, f): (usize, &solidcraft_doc::Feature)| {
            let r = self.model.results.get(i).filter(|r| r.id == f.id).or_else(|| self.model.result(f.id))?;
            if r.error.is_some() || r.skipped || r.stale || r.is_unkept() {
                return None;
            }
            Some((f.id, solidcraft_doc::pieces_by_face(&self.doc, &self.model.state_before(f.id), &r.state, f)?))
        };
        self.doc.features.iter().enumerate().filter(unstitched).filter_map(list).collect()
    }

    /// What can be stored now so that bodies keep their names ([`Session::mark_names`]).
    pub(crate) fn name_marks(&self) -> NameMarks {
        NameMarks { by_pick: self.counted_with_a_body_per_pick(), pieces: self.pieces_of_faces() }
    }

    /// What an edit about to run stores first ([`Session::mark_names`]): the bodies it
    /// drops are missing after it. While a sketch is open the features after it are not built, so
    /// those that could be marked when it was opened count too. None in a design with
    /// configurations: in another row the picks of a feature may have merged, with later features on
    /// the names it has there.
    fn to_mark_names(&self, outermost: bool) -> NameMarks {
        if !self.doc.configs.rows.is_empty() {
            return NameMarks::default();
        }
        // A command inside another may find the design changed and not evaluated yet.
        let evaluated = !self.model.is_stale()
            && !self.model.is_shown_only()
            && !self.deferred_dirty
            && !self.sketch_finish_pending
            && (outermost || self.model.fingerprinted_for(&self.doc));
        let mut marks = if evaluated { self.name_marks() } else { NameMarks::default() };
        if let Some(entry) = self.sketch_entry.as_ref().filter(|entry| Some(entry.sketch) == self.active_sketch) {
            let counts = |id: &u64| self.doc.feature(*id).is_some_and(|f| f.counts_bodies_of_picks());
            let opened: Vec<u64> = entry.name_marks.by_pick.iter().copied().filter(|id| counts(id) && !marks.by_pick.contains(id)).collect();
            marks.by_pick.extend(opened);
            let unsaid = |id: u64| {
                let is = self.doc.feature(id).zip(entry.doc.feature(id));
                is.is_some_and(|(f, was)| f.pieces_by_face == was.pieces_by_face && f.kind == was.kind && f.body_names == was.body_names)
            };
            let opened = entry.name_marks.pieces.iter().filter(|(id, _)| unsaid(*id) && !marks.pieces.iter().any(|(x, _)| x == id)).cloned();
            let opened: Vec<_> = opened.collect();
            marks.pieces.extend(opened);
        }
        marks
    }

    /// Store `marks`, so that the bodies of those features keep their names when one drops out: of a
    /// feature whose picks make a body each (`Feature::names_by_pick`, #42077), and of an Unstitch
    /// (`Feature::pieces_by_face`, #46046).
    fn mark_names(&mut self, marks: &NameMarks) {
        let doc = self.doc_mut();
        for id in &marks.by_pick {
            if let Some(f) = doc.feature_mut(*id) {
                f.names_by_pick = true;
            }
        }
        for (id, pieces) in &marks.pieces {
            if let Some(f) = doc.feature_mut(*id) {
                f.pieces_by_face.clone_from(pieces);
            }
        }
    }

    /// Put back `doc`, the design from before a command that changed nothing but `marked`
    /// ([`Session::mark_names`]).
    fn put_back_unmarked(&mut self, doc: Arc<Document>, marked: &NameMarks) {
        let keep = (!marked.is_empty() && self.model.fingerprinted_for(&self.doc)).then(|| self.model.pinned_prefix(&self.doc, &marked.features()));
        self.doc = doc;
        if let Some(keep) = keep {
            self.keep_results(keep);
        }
    }

    /// Mark each Extrude, Patch and Extract Faces whose picks make a body each, and each Unstitch, once their names are
    /// pinned. Part of a command that can be undone, never of opening a design. One with a body
    /// already missing, or picks that merged, is left as it is: its later features go by the names it
    /// has. So is one that was in the design `previous` with configurations and without a mark
    /// ([`Session::to_mark_names`]).
    fn store_name_marks(&mut self, previous: &Document) {
        if self.model.is_stale() {
            return;
        }
        let mut marked = self.name_marks();
        if !self.doc.configs.rows.is_empty() {
            marked.by_pick.retain(|id| previous.feature(*id).is_none_or(|f| f.names_by_pick));
            marked.pieces.retain(|(id, _)| previous.feature(*id).is_none_or(|f| !f.pieces_by_face.is_empty()));
        }
        if marked.is_empty() {
            return;
        }
        let keep = self.model.pinned_prefix(&self.doc, &marked.features());
        self.mark_names(&marked);
        // By pick or counted, the bodies have the same names: no result changes, so none is evaluated.
        self.keep_results(keep);
        self.names_pinned = Some((self.doc.clone(), Arc::downgrade(&self.model.state())));
    }

    /// Note in the design which bodies each Move with Copy, Pattern or Mirror of picked features copied, as
    /// its evaluation found them ([`solidcraft_doc::Document::copied_bodies`], #41327, #41598): the same list
    /// its copies take their colours by. One that is not built, or whose copies don't pair up with the
    /// list, has none.
    pub(crate) fn note_copied_bodies(&mut self) {
        if self.model.is_stale() || self.model.is_shown_only() {
            return;
        }
        let mut copied: std::collections::BTreeMap<u64, Vec<String>> = std::collections::BTreeMap::new();
        for f in self.doc.features.iter().filter(|f| f.copies_by_feature()) {
            let Some(r) = self.model.result(f.id).filter(|r| r.error.is_none() && !r.skipped && !r.stale && !r.is_unkept()) else { continue };
            let made = r.state.bodies.iter().filter(|b| b.feature == f.id).count();
            if let Some(sources) = cmd::copy_sources_of(self, Some(f.id), &f.kind).filter(|sources| sources.len() == made) {
                copied.insert(f.id, sources);
            }
        }
        let last = self.model.state();
        for f in self.doc.features.iter().filter(|f| f.repeats_features() && !f.body_names.is_empty()) {
            let Some(r) = self.model.result(f.id).filter(|r| r.error.is_none() && !r.skipped && !r.stale) else { continue };
            // A step whose own result the file left out: the bodies it made are in the last one.
            let state = if r.is_unkept() { &last } else { &r.state };
            let mut from: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
            for b in state.bodies.iter().filter(|b| b.feature == f.id && b.split_from.is_none()) {
                if let Some((source, _)) = &b.copied_from {
                    from.insert(b.name.as_str(), source.as_str());
                }
            }
            // A saved model of an earlier version does not tell: the timeline is asked then.
            if !from.is_empty() {
                copied.insert(f.id, f.body_names.iter().map(|name| from.get(name.as_str()).copied().unwrap_or_default().to_string()).collect());
            }
        }
        if copied == *self.doc.copied_bodies {
            return;
        }
        // No result reads it, so none is evaluated again.
        let keep = self.model.pinned_prefix(&self.doc, &[]);
        self.doc_mut().copied_bodies = Arc::new(copied);
        self.keep_results(keep);
    }

    // Only a table that proves mutual exclusion may keep a requested name through overlap.
    fn doc_configuration_alternatives(doc: &Document, first: u64, second: u64) -> bool {
        use solidcraft_doc::config::{Column, suppression_cell};

        let table = &doc.configs;
        if first == second || table.rows.is_empty() {
            return false;
        }
        let driven = doc.configuration_suppression_targets();
        if !driven.contains(&first) || !driven.contains(&second) {
            return false;
        }
        if table.rules.is_empty() && !table.columns.iter().any(|column| matches!(column, Column::SuppressFolder(_))) {
            let column = |id| table.columns.iter().position(|column| *column == Column::Suppress(id));
            let (Some(a), Some(b)) = (column(first), column(second)) else { return false };
            return table.rows.iter().all(|row| {
                let suppressed = |index: usize| row.cells.get(index).and_then(|cell| suppression_cell(cell.as_str()).ok());
                matches!((suppressed(a), suppressed(b)), (Some(a), Some(b)) if a || b)
            });
        }
        // Rules and folders can override feature cells; use the same effective suppression as activation.
        table.rows.iter().all(|row| {
            let mut trial = doc.clone();
            trial.apply_configuration(row.id).is_ok()
                && matches!((trial.feature(first), trial.feature(second)), (Some(a), Some(b)) if a.suppressed || b.suppressed)
        })
    }

    fn configuration_alternatives(&self, first: u64, second: u64) -> bool {
        Self::doc_configuration_alternatives(&self.doc, first, second)
    }

    /// Per feature whose requested names a configuration alternative holds: whether they are the
    /// names of the material its cut keeps (#29393), and the names with the requests restored.
    fn doc_configuration_body_name_restorations(doc: &Document) -> Vec<(u64, bool, Vec<String>)> {
        if doc.configs.rows.is_empty() {
            return Vec::new();
        }
        let mut restored = Vec::new();
        let active = doc.marker.unwrap_or(doc.features.len()).min(doc.features.len());
        let holds = |other: &solidcraft_doc::Feature, base: &str| other.body_names.iter().chain(&other.kept_names).any(|name| name == base);
        for feature in &doc.features {
            if matches!(feature.kind, solidcraft_doc::FeatureKind::Import { .. }) {
                continue;
            }
            for (kept, current, requested) in
                [(false, &feature.body_names, &feature.requested_body_names), (true, &feature.kept_names, &feature.requested_kept_names)]
            {
                if requested.is_empty() {
                    continue;
                }
                let mut names = current.clone();
                for (index, slot) in names.iter_mut().enumerate() {
                    let Some(base) = requested.get(index).filter(|name| !name.is_empty()) else { continue };
                    // An active body outside the alternatives keeps the name: evaluation would not
                    // give it to this feature, so restoring it would only rebuild for nothing.
                    let held_by_active = doc.features.iter().take(active).any(|other| {
                        other.id != feature.id
                            && !other.suppressed
                            && holds(other, base)
                            && !Self::doc_configuration_alternatives(doc, feature.id, other.id)
                    });
                    if !held_by_active
                        && doc.features.iter().any(|other| {
                            other.id != feature.id && holds(other, base) && Self::doc_configuration_alternatives(doc, feature.id, other.id)
                        })
                    {
                        *slot = base.to_string();
                    }
                }
                if names != *current {
                    restored.push((feature.id, kept, names));
                }
            }
        }
        restored
    }

    /// Whether opening `doc` would rewrite any feature's pinned body names via
    /// [`Self::restore_configuration_body_names`] and refresh the model.
    pub(crate) fn doc_needs_configuration_body_name_restoration(doc: &Document) -> bool {
        !Self::doc_configuration_body_name_restorations(doc).is_empty()
    }

    /// Whether `doc` has any sketch link saved with a dropped guessed name (`#17229`) that
    /// `pin_dropped_link_names` must re-pin against per-feature sketch results on open.
    pub(crate) fn doc_has_dropped_link_names(doc: &Document) -> bool {
        doc.features.iter().filter_map(feature_sketch).any(has_dropped_link)
    }

    /// Whether `doc` has a Move with Copy of picked features, whose copies have their materials by the
    /// bodies there were before it ([`Self::note_copied_bodies`]).
    pub(crate) fn doc_copies_by_feature(doc: &Document) -> bool {
        doc.features.iter().any(solidcraft_doc::Feature::copies_by_feature)
    }

    /// Whether opening `doc` may need per-feature results for body-name pinning (configuration
    /// restoration, legacy pre-#6403 files saved unpinned, `#12114` ordered patterns, or rolled-back
    /// designs with a timeline marker).
    pub(crate) fn doc_needs_body_name_pinning(doc: &Document) -> bool {
        Self::doc_needs_configuration_body_name_restoration(doc)
            || (doc.reserved_body_names.is_empty() && !doc.features.is_empty() && doc.features.iter().all(|f| f.body_names.is_empty()))
            || doc.features.iter().any(|f| !f.suppressed && f.pattern_names_in_order)
            || doc.marker.is_some_and(|m| m < doc.features.len())
    }

    /// Whether the final adopted model state shows any unpinned or unreserved body name that
    /// `pin_body_names` on the full validation path would rewrite.
    pub(crate) fn final_state_needs_body_name_pinning(&self) -> bool {
        let state = self.model.state();
        if !self.doc.reserved_body_names.is_empty()
            && state.bodies.is_empty()
            && self.doc.features.iter().all(|f| f.body_names.iter().all(|n| n.trim().is_empty()))
        {
            return true;
        }
        if self.doc.features.iter().any(|f| f.split_names_pinned(state.split_off(f.id)).is_some()) {
            return true;
        }
        // A piece a join split off is its target's feature's, and named on the join.
        let pieces: std::collections::HashSet<&String> = self.doc.features.iter().flat_map(|f| state.split_off(f.id)).collect();
        for b in &state.bodies {
            let Some(f) = self.doc.feature(b.feature) else { continue };
            if matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. }) {
                continue;
            }
            // The material a cut kept (#29393) is named in a list of its own.
            let stored = if b.kept_removed { &f.kept_names } else { &f.body_names };
            if !stored.contains(&b.name) && !pieces.contains(&b.name)
                || (solidcraft_doc::is_counted_body_name(&b.name) && !self.doc.reserved_body_names.contains(b.name.as_str()))
            {
                return true;
            }
        }
        false
    }

    /// Restore recorded requests pinned before configuration authoring proved mutual exclusion.
    /// Include suppressed features: their next activation must request the shared name too.
    fn restore_configuration_body_names(&mut self) {
        let restored = Self::doc_configuration_body_name_restorations(&self.doc);
        if restored.is_empty() {
            return;
        }
        let mut renamed = Vec::new();
        for (id, kept, names) in restored {
            if let Some(feature) = self.doc_mut().feature_mut(id) {
                let stored = if kept { &mut feature.kept_names } else { &mut feature.body_names };
                renamed.extend(solidcraft_doc::measurements::renamed_in_place(id, stored, &names));
                *stored = names;
            }
        }
        self.doc_mut().rename_measured_bodies(&renamed);
        // Unlike ordinary pins these change evaluated names. Rebuild, rather than blessing
        // the old fingerprints, so downstream features see the restored names immediately.
        self.refresh();
    }

    /// The pass of [`Session::pin_body_names`] over every feature's result, run when something
    /// it reads changed.
    fn pin_body_names_pass(&mut self) {
        self.restore_configuration_body_names();
        // With no body left and no feature holding a stored name, nothing the reserved numbers
        // guard is left, so the next body starts again at `Body1`.
        if !self.doc.reserved_body_names.is_empty()
            && self.model.state().bodies.is_empty()
            && self.doc.features.iter().all(|f| f.body_names.iter().all(|n| n.trim().is_empty()))
        {
            self.doc_mut().reserved_body_names.clear();
        }
        let mut pins: Vec<(u64, Vec<String>)> = Vec::new();
        let mut by_place: Vec<(u64, bool)> = Vec::new();
        let mut kept_pins: Vec<(u64, Vec<String>)> = Vec::new();
        let mut split_pins: Vec<(u64, Vec<String>)> = Vec::new();
        let mut piece_pins: Vec<(u64, Vec<(u64, String)>)> = Vec::new();
        let mut sheet_pins: Vec<(u64, Vec<solidcraft_doc::SheetWalls>)> = Vec::new();
        let mut reserve: Vec<String> = Vec::new();
        // The names of the bodies each feature made, kept with the state they were read from:
        // every command pins, and reading them again searched every result's bodies (features ×
        // bodies per command). A state is the same while it is the same allocation (the weak
        // reference keeps that address from being reused), and its bodies never change in place.
        let mut known = std::mem::take(&mut self.made_bodies);
        let mut made_bodies = MadeBodies::with_capacity(known.len());
        for (i, f) in self.doc.features.iter().enumerate() {
            if matches!(f.kind, solidcraft_doc::FeatureKind::FrameMember { .. }) {
                continue;
            }
            // Results are in timeline order: the feature's own index first, the search only when not.
            let r = self.model.results.get(i).filter(|r| r.id == f.id).or_else(|| self.model.result(f.id));
            let Some(r) = r.filter(|r| r.error.is_none() && !r.skipped && !r.stale && !r.is_unkept()) else { continue };
            let layout = r.state.pattern_body_layout(f.id);
            let made = match known.remove(&f.id).filter(|(state, _, _)| std::sync::Weak::as_ptr(state) == Arc::as_ptr(&r.state)) {
                Some(entry) => made_bodies.entry(f.id).or_insert(entry),
                None => made_bodies.entry(f.id).or_insert_with(|| {
                    let (kept, made): (Vec<&solidcraft_doc::ModelBody>, Vec<_>) =
                        r.state.bodies.iter().filter(|b| b.feature == f.id).partition(|b| b.kept_removed);
                    let names = |bodies: Vec<&solidcraft_doc::ModelBody>| bodies.into_iter().map(|b| b.name.clone()).collect();
                    (Arc::downgrade(&r.state), names(made), names(kept))
                }),
            };
            let kept: Vec<&str> = made.2.iter().map(String::as_str).collect();
            let made: Vec<&str> = made.1.iter().map(String::as_str).collect();
            reserve.extend(
                made.iter()
                    .chain(&kept)
                    .filter(|n| solidcraft_doc::is_counted_body_name(n) && !self.doc.reserved_body_names.contains(**n))
                    .map(|n| n.to_string()),
            );
            // Whether the names stored below are those of the copies' places (#36370). A mark stays
            // while the copies of its one source touch.
            let placed = f.stores_by_place(made.len(), layout);
            if placed != f.pattern_names_by_place && (placed || f.pins_every_body_name()) {
                by_place.push((f.id, placed));
            }
            // The material a cut kept keeps its names in a list of its own (#29393).
            if let Some(names) = f.kept_names_pinned(&kept) {
                kept_pins.push((f.id, names));
            }
            // So do the pieces a join split off its targets, which are not among the bodies it made
            // (#40993). Not before a design of an older build has settled which piece is which.
            if !self.doc.pieces_named_before
                && let Some(names) = f.split_names_pinned(r.state.split_off(f.id))
            {
                split_pins.push((f.id, names));
            }
            // What a cut decided the first time it split bodies, the piece that kept the name or
            // the face order: it holds from now on (#29302). So does the side of a split's piece (#45358, #45528).
            let side_told = || solidcraft_doc::split_side_unrecorded(f) && r.state.name_kept_by(f.id) != f.name_kept_by.as_deref();
            if (f.name_kept_by.as_ref().is_some_and(Vec::is_empty) || side_told())
                && let Some(kept_by) = r.state.name_kept_by(f.id)
            {
                piece_pins.push((f.id, kept_by.to_vec()));
            }
            // A sheet of a Midsurface picked in an older design keeps the walls it is between (#39192).
            if f.face_names.iter().any(|name| name.contains(":face:")) {
                let walls = solidcraft_doc::sheet_walls_in_use(&self.doc, &self.model.state_before(f.id), f);
                if !walls.is_empty() {
                    sheet_pins.push((f.id, walls));
                }
            }
            // A join of an older design that split no body when it opened stores it now.
            if let Some(record) = cmd::piece_names::first_record(&self.doc, f, &r.state) {
                piece_pins.push((f.id, record));
            }
            // A pattern of several bodies stores its names source by source, so after its count
            // changes they are stored again as the copies have them now (#12114). Filled in
            // slot by slot, a name of the old count would stay in a later source's place. One
            // saved before then reads its names in order; stored as its copies have them, they
            // mean the same copies read source by source. The copies of a source the pattern
            // left out keep the names stored for them, in their places.
            let left_out = r.state.pattern_left_out(f.id);
            // While some of a Join's copies touch, each copy's name waits in its place.
            if f.pieces_touch(made.len(), layout) {
                continue;
            }
            if layout.is_some() || f.pins_every_body_name() && (f.pattern_names_in_order || made.len() != f.body_names.len() || !left_out.is_empty())
            {
                let made: Vec<String> = made.iter().map(|n| n.to_string()).collect();
                let by_slot = f.pattern_pins(&made, left_out, layout).map(|(names, _)| names);
                // A saved model of an older build has no slots for the copies of a Pattern of
                // features (#31067): its names are read in order until this build's model has them.
                if by_slot.is_none() && f.pattern_names_in_order && !f.pins_every_body_name() {
                    continue;
                }
                let names = by_slot.unwrap_or(made);
                if f.pattern_names_in_order || names != f.body_names {
                    pins.push((f.id, names));
                }
                continue;
            }
            // Pin each built body's actual evaluated name in its slot (respecting skipped Import
            // indices), so disambiguated names like `VIS (3)` stay stable when an earlier
            // same-named body or component is deleted or suppressed.
            // An Endplate Connector keeps its names by end, past the ends it skipped, a Joint Plate by
            // joint, plate and packer, and a Mirror of
            // bodies by body, past the bodies it left out. So does a feature that names its bodies by pick.
            let has_skip = matches!(&f.kind, solidcraft_doc::FeatureKind::Import { skip, .. } if !skip.is_empty())
                || matches!(f.kind, solidcraft_doc::FeatureKind::FrameEndPlate { .. } | solidcraft_doc::FeatureKind::FrameJointPlate { .. })
                || ((matches!(f.kind, solidcraft_doc::FeatureKind::Mirror { .. }) || f.names_by_pick) && !left_out.is_empty());
            if !has_skip {
                if made.len() <= f.body_names.len() && f.body_names.iter().zip(&made).all(|(slot, &name)| slot == name) {
                    continue;
                }
                let mut names = f.body_names.clone();
                if names.len() < made.len() {
                    names.resize(made.len(), String::new());
                }
                for (slot, &name) in names.iter_mut().zip(&made) {
                    let requested_is_taken = !matches!(f.kind, solidcraft_doc::FeatureKind::Import { .. })
                        && !slot.trim().is_empty()
                        && r.state.body(slot).is_some_and(|holder| self.configuration_alternatives(f.id, holder.feature));
                    if *slot != name && !requested_is_taken {
                        *slot = name.to_string();
                    }
                }
                if names != f.body_names {
                    pins.push((f.id, names));
                }
                continue;
            }
            let slots = f.body_name_slots_left_out(made.len(), left_out);
            if slots.iter().zip(&made).all(|(&slot, &name)| f.body_names.get(slot).is_some_and(|s| s == name)) {
                continue;
            }
            let mut names = f.body_names.clone();
            if let Some(end) = slots.last().map(|s| s + 1)
                && names.len() < end
            {
                names.resize(end, String::new());
            }
            for (&slot, &name) in slots.iter().zip(&made) {
                if let Some(stored) = names.get_mut(slot)
                    && *stored != name
                {
                    *stored = name.to_string();
                }
            }
            if names != f.body_names {
                pins.push((f.id, names));
            }
        }
        let axis_pins = self.piece_axes_to_keep();
        self.made_bodies = made_bodies;
        let names_stand = pins.is_empty() && kept_pins.is_empty() && split_pins.is_empty() && axis_pins.is_empty();
        if names_stand && by_place.is_empty() && piece_pins.is_empty() && sheet_pins.is_empty() && reserve.is_empty() {
            return;
        }
        // The fingerprints that stand: taken before the pins change the design.
        let renamed: Vec<u64> = pins
            .iter()
            .chain(&kept_pins)
            .chain(&split_pins)
            .map(|(id, _)| *id)
            .chain(by_place.iter().map(|(id, _)| *id))
            .chain(piece_pins.iter().map(|(id, _)| *id))
            .chain(axis_pins.iter().map(|(id, _)| *id))
            .chain(sheet_pins.iter().map(|(id, _)| *id))
            .collect();
        let keep = self.model.pinned_prefix(&self.doc, &renamed);
        let doc = self.doc_mut();
        // A body back from a suppression whose name another one was given meanwhile has a new name.
        let mut taken = Vec::new();
        for (id, names) in pins {
            if let Some(f) = doc.feature_mut(id) {
                taken.extend(solidcraft_doc::measurements::renamed_in_place(id, &f.body_names, &names));
                f.body_names = names;
                // Stored as the copies have them now: read source by source from here on (#12114).
                f.pattern_names_in_order = false;
            }
        }
        for (id, placed) in by_place {
            if let Some(f) = doc.feature_mut(id) {
                f.pattern_names_by_place = placed;
            }
        }
        for (id, names) in kept_pins {
            if let Some(f) = doc.feature_mut(id) {
                taken.extend(solidcraft_doc::measurements::renamed_in_place(id, &f.kept_names, &names));
                f.kept_names = names;
            }
        }
        doc.rename_measured_bodies(&taken);
        for (id, names) in split_pins {
            if let Some(f) = doc.feature_mut(id) {
                f.split_names = names;
            }
        }
        for (id, kept_by) in piece_pins {
            if let Some(f) = doc.feature_mut(id) {
                // Nothing kept: the face order, as older cuts have it.
                f.name_kept_by = (!kept_by.is_empty()).then_some(kept_by);
            }
        }
        for (id, axis) in axis_pins {
            if let Some(f) = doc.feature_mut(id) {
                f.piece_axes.push(axis);
            }
        }
        for (id, walls) in sheet_pins {
            if let Some(f) = doc.feature_mut(id) {
                f.sheet_walls.extend(walls);
            }
        }
        doc.reserved_body_names.extend(reserve);
        // The pinned names are the ones the bodies have: no result changes, so none is evaluated.
        self.keep_results(keep);
    }

    /// Whether a link of a sketch still has the guessed name its design dropped as it opened.
    pub(crate) fn has_dropped_link_names(&self) -> bool {
        self.doc.features.iter().filter_map(feature_sketch).any(has_dropped_link)
    }

    /// The names `whole` (this design with its whole timeline evaluated, names pinned) found for
    /// the links this design still has marked `name_dropped`, as `(sketch, link, vertex, edge)`.
    pub(crate) fn dropped_link_pins(&self, whole: &Session) -> Vec<(u64, String, Option<String>, Option<String>)> {
        let mut pins = Vec::new();
        for f in &self.doc.features {
            let Some(mine) = feature_sketch(f).filter(|sk| has_dropped_link(sk)) else { continue };
            let Ok(theirs) = whole.doc.sketch(f.id) else { continue };
            for l in mine.links.iter().filter(|l| l.name_dropped) {
                let Some(found) = theirs.links.iter().find(|x| x.id == l.id && !x.name_dropped) else { continue };
                if found.vertex_name.is_some() || found.edge_name.is_some() {
                    pins.push((f.id, l.id.clone(), found.vertex_name.clone(), found.edge_name.clone()));
                }
            }
        }
        pins
    }

    /// Store the vertex and edge names of the links whose guessed names their design dropped as
    /// it opened (`Link::name_dropped`, #17229): each was found by its point, and keeps the name
    /// of what it was found on from now on, as an edit of its sketch stores it. The evaluated
    /// sketches already give the links those names, so nothing is evaluated again. A link not
    /// found (its sketch failed or is rolled back) stays marked.
    pub(crate) fn pin_dropped_link_names(&mut self) {
        if self.model.is_stale() {
            return;
        }
        let mut pins: Vec<(u64, String, Option<String>, Option<String>)> = Vec::new();
        for f in &self.doc.features {
            let Some(saved) = feature_sketch(f).filter(|sk| has_dropped_link(sk)) else { continue };
            let Some(r) = self.model.result(f.id).filter(|r| r.error.is_none() && !r.skipped && !r.stale && !r.is_unkept()) else { continue };
            let Some(solved) = r.state.sketch(f.id) else { continue };
            for l in saved.links.iter().filter(|l| l.name_dropped) {
                let Some(found) = solved.sketch.links.iter().find(|x| x.id == l.id && !x.lost) else { continue };
                if found.vertex_name.is_some() || found.edge_name.is_some() {
                    pins.push((f.id, l.id.clone(), found.vertex_name.clone(), found.edge_name.clone()));
                }
            }
        }
        if pins.is_empty() {
            return;
        }
        let ids: Vec<u64> = pins.iter().map(|(id, ..)| *id).collect();
        let keep = self.model.pinned_prefix(&self.doc, &ids);
        store_link_names(self.doc_mut(), pins);
        // The stored names are the ones the evaluation found: no result changes.
        self.keep_results(keep);
    }

    /// Give the names an older build gave the caps of two-sided extrudes, and that could not be
    /// settled as the design opened, as today once a command makes them clear ([`cmd::cap_names`]).
    fn settle_cap_names(&mut self) {
        let left = self.doc.features.iter().any(|f| !f.old_cap_names.is_empty());
        if left && self.active_sketch.is_none() && !self.model.is_stale() && !self.rechecking() {
            cmd::cap_names::settle(self);
        }
    }

    /// Hidden construction geometry stays hidden when the design renames it, or undo or redo
    /// gives it another name (#4353): the hidden list keeps it by name. A name another
    /// construction still has (one in another component) stays listed beside the new one. A
    /// deleted construction's name leaves the list: the next construction takes that name.
    fn follow_construction_renames(&mut self, previous: &Document) {
        if self.visibility.hidden_origin.is_empty() {
            return;
        }
        let names: std::collections::HashMap<u64, &str> =
            self.doc.features.iter().filter(|f| f.kind.is_construction()).map(|f| (f.id, f.name.as_str())).collect();
        let mut renamed: std::collections::HashMap<&str, Vec<&str>> = std::collections::HashMap::new();
        for f in previous.features.iter().filter(|f| f.kind.is_construction()) {
            if let Some(new) = names.get(&f.id).filter(|new| **new != f.name) {
                renamed.entry(f.name.as_str()).or_default().push(new);
            }
        }
        let held: std::collections::HashSet<&str> = names.values().copied().collect();
        // An origin item (a design's, or a placement's key such as `o:2/origin/X`) is listed under
        // its own name, which no delete frees, even when a construction was given the same name.
        let deleted: std::collections::HashSet<&str> = previous
            .features
            .iter()
            .filter(|f| f.kind.is_construction() && !names.contains_key(&f.id))
            .map(|f| f.name.as_str())
            .filter(|name| !held.contains(name) && !origins::ITEMS.contains(name) && origins::item(name).is_none())
            .collect();
        if !self.visibility.hidden_origin.iter().any(|h| renamed.contains_key(h.as_str()) || deleted.contains(h.as_str())) {
            return;
        }
        let mut seen = std::collections::HashSet::new();
        let mut hidden = Vec::new();
        for name in &self.visibility.hidden_origin {
            let new = renamed.get(name.as_str());
            let old = (held.contains(name.as_str()) || new.is_none() && !deleted.contains(name.as_str())).then_some(name.as_str());
            for n in old.into_iter().chain(new.into_iter().flatten().copied()) {
                if seen.insert(n) {
                    hidden.push(n.to_string());
                }
            }
        }
        self.visibility.hidden_origin = hidden;
    }

    /// The body rename that turned `previous` into the design (old name, new name, whether
    /// only names changed): one this session made (either way round), else one the designs show.
    fn body_rename(&mut self, previous: &Arc<Document>) -> Option<(String, String, bool)> {
        let holds = |w: &std::sync::Weak<Document>, d: &Arc<Document>| w.upgrade().is_some_and(|x| Arc::ptr_eq(&x, d));
        self.body_renames.retain(|r| r.before.strong_count() > 0 && r.after.strong_count() > 0);
        for r in &self.body_renames {
            if holds(&r.before, previous) && holds(&r.after, &self.doc) {
                return Some((r.old.clone(), r.new.clone(), r.names_only));
            }
            if holds(&r.after, previous) && holds(&r.before, &self.doc) {
                return Some((r.new.clone(), r.old.clone(), r.names_only));
            }
        }
        let (old, new) = self.inferred_body_rename(previous)?;
        self.record_body_rename(previous, &old, &new, true);
        Some((old, new, true))
    }

    fn inferred_body_rename(&self, previous: &Document) -> Option<(String, String)> {
        self.doc.body_rename_from(previous, |id| {
            self.model
                .result(id)
                .map(|r| (r.state.bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()).collect(), r.state.pattern_left_out(id).to_vec()))
                .unwrap_or_default()
        })
    }

    /// Remember explicit renames too: features that refer to the body also change their
    /// parameters, so the document-only fast-path proof may not recognize their undo/redo.
    fn remember_body_rename(&mut self, previous: &Arc<Document>, old: &str, new: &str) {
        let names_only = self.inferred_body_rename(previous).is_some();
        self.record_body_rename(previous, old, new, names_only);
    }

    fn record_body_rename(&mut self, previous: &Arc<Document>, old: &str, new: &str, names_only: bool) {
        self.body_renames.push(BodyRename {
            before: Arc::downgrade(previous),
            after: Arc::downgrade(&self.doc),
            old: old.into(),
            new: new.into(),
            names_only,
        });
        if self.body_renames.len() > MAX_UNDO {
            self.body_renames.remove(0);
        }
    }

    /// Only persistent render intent, part properties, appearances, the browser's groups, drawings
    /// sketches' own colours or cable routes changed. Never evaluate or clear a stale model here.
    fn render_only_change(&self, before: &Snapshot) -> bool {
        self.active_sketch == before.active_sketch
            && self.sketching_view == before.sketching_view
            && self.pending_moves == before.pending_moves
            && self.pending_move_records == before.pending_move_records
            && self.pending_joint_bases == before.pending_joint_bases
            && (self.doc.differs_only_in_render(&before.doc)
                || self.doc.differs_only_in_part_properties(&before.doc)
                || self.doc.differs_only_in_appearance(&before.doc)
                || self.doc.differs_only_in_browser(&before.doc)
                || self.doc.differs_only_in_user_parameter_groups(&before.doc)
                || self.doc.differs_only_in_drawings(&before.doc)
                || self.doc.differs_only_in_sketch_colors(&before.doc)
                || self.sections_only_change(&before.doc)
                || self.cable_routes_only_change(&before.doc))
    }

    /// Editing the inspection must never ask the joint solver to move the inspected parts.
    fn sections_only_change(&self, previous: &Document) -> bool {
        if self.doc.saved_sections == previous.saved_sections {
            return false;
        }
        let mut normalized = previous.clone();
        normalized.saved_sections.clone_from(&self.doc.saved_sections);
        normalized.next_id = self.doc.next_id;
        normalized == *self.doc
    }

    fn cable_routes_only_change(&self, previous: &Document) -> bool {
        if self.doc.cable_routes == previous.cable_routes || self.doc.cable_body_reads_changed_route(previous) {
            return false;
        }
        // Routes read placements but don't change them; only a cable's body reads a route. A route edit no longer moves the
        // shared ID counter (route ids come from the routes alone); designs saved before
        // that may still differ by it, so it is normalized away here too.
        let mut normalized = previous.clone();
        normalized.cable_routes.clone_from(&self.doc.cable_routes);
        normalized.next_id = self.doc.next_id;
        normalized == *self.doc
    }

    /// Only what is hidden or shown changed (`browser.visibility`): the document and the model
    /// are untouched, so the view refreshes without evaluating anything again.
    pub(crate) fn visibility_only_change(&self, before: &Snapshot) -> bool {
        Arc::ptr_eq(&self.doc, &before.doc) && self.visibility != before.visibility
    }

    fn refresh_render(&mut self, previous: &Arc<Document>) {
        self.revision += 1;
        // Geometry/placements have been proved identical. Retarget the cache's document key
        // instead of discarding prepared meshes merely because the document Arc changed.
        if let Ok(mut cache) = self.world_cache.lock()
            && let Some(cache) = cache.as_mut()
            && Arc::ptr_eq(&cache.doc, previous)
        {
            cache.doc = self.doc.clone();
        }
    }

    /// Only what is shown changed (hidden or shown items, a section or analysis, the selection):
    /// the design and model are untouched, so only the view revision moves and the viewport
    /// redraws. An open feature editor stays valid across it (#10687).
    pub(crate) fn refresh_display(&mut self) {
        self.revision += 1;
        self.visibility_revision += 1;
    }

    /// Whether a live sketch edit (a drag) is open: from its first live frame until
    /// `sketch.drag_end`, or until another command changes the design. A program that follows the
    /// design is told so (`in_progress` on `design.changed`, #25965).
    pub fn live_drag_open(&self) -> bool {
        self.live_drag
    }

    /// Revision of the document and its evaluated model within this session. Selecting or
    /// hiding an item redraws the view without changing either input.
    pub fn model_revision(&self) -> u64 {
        self.revision.wrapping_sub(self.visibility_revision)
    }

    /// Show the sketch a live frame changed, leaving the features after it as they were last
    /// evaluated (marked stale); a full `refresh` when the model cannot show it that way.
    fn refresh_live(&mut self, edit: LiveEdit) {
        // design-only: a live drag shows the design's sketch in the model.
        let sketch = self.doc.sketch(edit.sketch).ok().cloned();
        if sketch.is_some_and(|sketch| self.model.show_live_sketch(edit.sketch, sketch, edit.report)) {
            self.revision += 1;
        } else {
            self.refresh();
        }
    }

    /// The sketches whose last evaluation solved, each with its own parameter-driven values
    /// (taken before a value edit, for [`Session::settle_value_edit`]).
    pub(crate) fn solved_sketches(&self) -> SketchValues {
        self.model
            .results
            .iter()
            .filter_map(|r| r.state.sketch(r.id).filter(|k| k.report.keeps_orientation()).map(|k| (r.id, own_values(&k.sketch))))
            .collect()
    }

    /// After the document's values changed (parameters, a configuration, the units): evaluate,
    /// and refuse the edit when a sketch that solved before no longer does, or turns over,
    /// because its own parameter-driven values changed (the command fails, so `execute`
    /// restores the document's values and geometry). A sketch broken by a change upstream
    /// (a projected or linked edge moved) is not the edit's to refuse: it carries a warning,
    /// as before. Otherwise store each sketch whose values changed as solved, so the next edit
    /// continues from it (see `Model::adopt_solved_sketches`).
    pub(crate) fn settle_value_edit(&mut self, solved_before: &SketchValues) -> Result<()> {
        self.settle_value_edit_with_joints(solved_before).map(|_| ())
    }

    /// A fingerprint of what each configuration row's last rebuild left wrong (`config.table`'s
    /// `failures`, `warnings`, `sketches` and `unchecked`): it changes when they do, without the design's
    /// revision changing, as after `config.rebuild_all` (#28994). For a view that keeps the
    /// table until something it shows changes.
    pub fn config_problems_stamp(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.row_failures.hash(&mut hasher);
        for (id, check) in &self.row_checks {
            id.hash(&mut hasher);
            check.hash_into(&mut hasher);
        }
        hasher.finish()
    }

    /// Snapshot the current `(copy -> source)` pairs (when active) and pre-rebuild `body_names` of
    /// each existing body-copying feature before a rebuild, without bumping `self.doc`'s `Arc`
    /// reference count, so newly added copies (e.g. when a pattern count parameter increases) can
    /// inherit their source body's appearance, edge visibility, and collision shape without altering
    /// existing copies.
    fn snapshot_copy_bodies(&self) -> std::collections::HashMap<u64, (Option<std::collections::HashMap<String, String>>, Vec<String>)> {
        let mut out = std::collections::HashMap::new();
        if self.model.is_stale() {
            return out;
        }
        let limit = self.doc.marker.unwrap_or(self.doc.features.len()).min(self.doc.features.len());
        for (index, f) in self.doc.features.iter().enumerate() {
            let sources = cmd::copy_sources_of(self, Some(f.id), &f.kind);
            let is_feature_move_copy =
                matches!(&f.kind, solidcraft_doc::FeatureKind::Move { copy: true, body_features, .. } if !body_features.is_empty());
            if sources.is_none() && !is_feature_move_copy {
                continue;
            }
            let active_pairs = sources
                .as_deref()
                .filter(|_| index < limit && !f.suppressed && self.model.result(f.id).is_some_and(|r| r.error.is_none() && !r.skipped && !r.stale))
                .and_then(|sources| cmd::copy_pairs_for(self, f.id, sources).map(|pairs| pairs.into_iter().collect()));
            out.insert(f.id, (active_pairs, f.body_names.clone()));
        }
        out
    }

    /// Copy each seed body's appearance, visual style, edge visibility and collision shape onto any
    /// copy bodies newly emitted by existing body-copying features after a rebuild (such as raising
    /// a pattern's count parameter or switching configuration rows), leaving existing copies and
    /// explicit overrides untouched.
    fn inherit_new_copy_appearances(
        &mut self,
        previous_copies: &std::collections::HashMap<u64, (Option<std::collections::HashMap<String, String>>, Vec<String>)>,
    ) -> bool {
        if self.model.is_stale() || previous_copies.is_empty() {
            return false;
        }
        let limit = self.doc.marker.unwrap_or(self.doc.features.len()).min(self.doc.features.len());
        let candidates: Vec<(u64, Vec<String>)> = self
            .doc
            .features
            .iter()
            .take(limit)
            .filter(|f| !f.suppressed && previous_copies.contains_key(&f.id))
            .filter_map(|f| Some((f.id, cmd::copy_sources_of(self, Some(f.id), &f.kind)?)))
            .collect();
        if candidates.is_empty() {
            return false;
        }
        let before_ptr = Arc::as_ptr(&self.doc) as usize;
        let mut keep = self.model.pinned_prefix(&self.doc, &[]);
        let refreshed_before = self.refreshed_doc.clone();
        let mut changed = false;
        for (id, sources) in candidates {
            if !self.model.result(id).is_some_and(|r| r.error.is_none() && !r.skipped && !r.stale) {
                continue;
            }
            let Some(pairs) = cmd::copy_pairs_for(self, id, &sources) else {
                continue;
            };
            let Some((prev_map, prev_names)) = previous_copies.get(&id) else {
                continue;
            };
            for (copy, source) in pairs.into_iter().filter(|(_, source)| !source.is_empty()) {
                let existed = match prev_map {
                    Some(map) => map.get(&copy).is_some_and(|old| old == &source || old.is_empty()),
                    None => prev_names.iter().any(|name| name == &copy),
                };
                if existed {
                    continue;
                }
                let config_governs_appearance = self.doc.configs.active.is_some()
                    && self.doc.configs.columns.iter().any(|col| matches!(col, solidcraft_doc::config::Column::Appearance(name) if name == &copy));
                if !config_governs_appearance
                    && !self.doc.appearances.bodies.contains_key(&copy)
                    && let Some(look) = self.doc.appearances.bodies.get(&source).cloned()
                {
                    self.doc_mut().appearances.bodies.insert(copy.clone(), look);
                    changed = true;
                }
                if self.doc.identification_body(&copy).is_none()
                    && let Some(tint) = self.doc.identification_body(&source)
                {
                    self.doc_mut().identification.bodies.insert(copy.clone(), tint);
                    changed = true;
                }
                if !self.doc.body_visual_styles.contains_key(&copy)
                    && let Some(style) = self.doc.body_visual_styles.get(&source).copied()
                {
                    self.doc_mut().body_visual_styles.insert(copy.clone(), style);
                    changed = true;
                }
                if !self.doc.edgeless_bodies.contains(&copy) && self.doc.edgeless_bodies.contains(&source) {
                    self.doc_mut().edgeless_bodies.insert(copy.clone());
                    changed = true;
                }
                if !self.doc.triangle_edge_bodies.contains(&copy) && self.doc.triangle_edge_bodies.contains(&source) {
                    self.doc_mut().triangle_edge_bodies.insert(copy.clone());
                    changed = true;
                }
                // A copy whose name was stored is back, not new: its rule may have been taken off.
                if !prev_names.contains(&copy) && cmd::take_plastic_rule(self, &copy, &source) {
                    changed = true;
                    // The rules are in the fingerprints of the plastic features, though none stands on the copy.
                    keep = 0;
                }
                if self.doc.adds_mass(&copy) && !self.doc.adds_mass(&source) {
                    self.doc_mut().massless_bodies.insert(copy.clone());
                    changed = true;
                }
                if !self.doc.body_masses.contains_key(&copy)
                    && let Some(mass) = self.doc.body_masses.get(&source).copied()
                {
                    self.doc_mut().body_masses.insert(copy.clone(), mass);
                    changed = true;
                }
                if !self.doc.collision_shapes.contains_key(&copy)
                    && let Some(shape) = self.doc.collision_shapes.get(&source).copied()
                {
                    self.doc_mut().collision_shapes.insert(copy, shape);
                    changed = true;
                }
            }
        }
        if changed {
            self.keep_results(keep);
            if let Ok(mut cache) = self.world_cache.lock()
                && let Some(cache) = cache.as_mut()
                && Arc::as_ptr(&cache.doc) as usize == before_ptr
            {
                cache.doc = self.doc.clone();
            }
            if let Some(SettledJoints { doc, .. }) = self.joints_settled.as_mut()
                && Arc::as_ptr(doc) as usize == before_ptr
            {
                *doc = self.doc.clone();
            }
            if let Some((doc_ptr, state_weak, validation, heal)) = refreshed_before
                && doc_ptr == before_ptr
                && state_weak.strong_count() > 0
                && std::sync::Weak::as_ptr(&state_weak) == Arc::as_ptr(&self.model.state())
                && self.model.validation() == validation
                && solidcraft_doc::kernel::heals_tolerance_defects() == heal
            {
                self.refreshed_doc = Some((Arc::as_ptr(&self.doc) as usize, state_weak, validation, heal));
            }
        }
        changed
    }

    /// Variant of [`Session::settle_value_edit`] that returns the joint solver report from the refresh.
    pub(crate) fn settle_value_edit_with_joints(&mut self, solved_before: &SketchValues) -> Result<Option<solidcraft_doc::joints::Solution>> {
        self.settle_value_edit_as(solved_before, Unsolvable::Refuse)
    }

    /// Pre-check active sketches that do not depend on upstream 3D geometry or driven dimensions
    /// so a conflicting or collapsed value edit is refused before rebuilding downstream 3D features.
    /// Stops at the first non-self-contained sketch with value inputs so error order matches a full refresh.
    fn refuse_conflicting_sketches_before_refresh(
        &self,
        solved_before: &SketchValues,
        solved_geometry: &std::collections::BTreeMap<u64, solidcraft_sketch::Sketch>,
    ) -> Result<()> {
        if solved_before.is_empty() {
            return Ok(());
        }
        let marker = self.doc.marker.unwrap_or(self.doc.features.len()).min(self.doc.features.len());
        let driven_affected = driven_affected_params(&self.doc);
        let mut vals: Option<std::collections::BTreeMap<String, solidcraft_doc::expr::Value>> = None;
        for f in self.doc.features.iter().take(marker) {
            if f.suppressed {
                continue;
            }
            let solidcraft_doc::FeatureKind::Sketch { plane, sketch } = &f.kind else {
                continue;
            };
            let Some(before) = solved_before.get(&f.id) else {
                continue;
            };
            if !sketch_has_value_inputs(sketch) {
                continue;
            }
            let self_contained = plane_is_self_contained(plane)
                && sketch.links.is_empty()
                && sketch.wires.is_empty()
                && sketch.wire_constraints.is_empty()
                && !sketch.constraints.iter().any(|c| matches!(c.kind, solidcraft_sketch::ConstraintKind::Pierce { .. }))
                && (driven_affected.is_empty() || (sketch.equations.is_empty() && !sketch_touches_params(f, sketch, &driven_affected)));
            if !self_contained {
                break;
            }
            let vals = vals.get_or_insert_with(|| self.doc.evaluation_values());
            let has_offsets = !sketch.offsets.is_empty() || !sketch.freeform_offsets.is_empty() || !sketch.freeform_chain_offsets.is_empty();
            let Ok(resolved_plane) = self.doc.resolve_plane_in(vals, plane, 0, f.component, None) else {
                if has_offsets {
                    break;
                }
                continue;
            };
            let mut trial = sketch.clone();
            let applied = self.doc.apply_dimension_values(vals, &mut trial);
            if own_values(&trial) == *before {
                continue;
            }
            if let Err(e) = applied {
                if has_offsets {
                    let msg = e.to_string();
                    if msg.contains("offset dimension") {
                        return Err(EngineError::Other(format!("sketch `{}`: {msg}; the values were not changed", f.name)));
                    }
                }
                continue;
            }
            let mut sk = sketch.clone();
            sk.frame = solidcraft_sketch::SketchFrame(Some(resolved_plane));
            if sk.refresh_offsets().is_err() {
                if has_offsets {
                    break;
                }
                continue;
            }
            let stored = sk.driving_values();
            let report = match self.doc.solve_sketch(vals, &mut sk, &stored, Some(sketch)) {
                Ok(report) => report,
                Err(e) => {
                    if has_offsets {
                        return Err(EngineError::Other(format!("sketch `{}`: {e}; the values were not changed", f.name)));
                    }
                    continue;
                }
            };
            if sk.validate_periodic_splines().is_err() || own_values(&sk) == *before {
                continue;
            }
            if !report.keeps_orientation() {
                return Err(sketch_conflict_error(&self.doc, &f.name, before, solved_geometry.get(&f.id), &sk, &report));
            }
            if let Some(before_sketch) = solved_geometry.get(&f.id)
                && let Some(why) = cmd::collapse_reason(before_sketch, &sk)
            {
                return Err(EngineError::Other(format!("sketch `{}`: {why}; the values were not changed", f.name)));
            }
        }
        Ok(())
    }

    /// [`Session::settle_value_edit_with_joints`], with `unsolvable` saying what to do with a
    /// sketch whose constraints the new values make conflict.
    pub(crate) fn settle_value_edit_as(
        &mut self,
        solved_before: &SketchValues,
        unsolvable: Unsolvable,
    ) -> Result<Option<solidcraft_doc::joints::Solution>> {
        let before = self.active_sketch.zip(self.doc.marker).map(|_| self.model.state());
        let previous_copies = self.snapshot_copy_bodies();
        // The solved geometry each sketch had before the edit, for the shrink/fling checks
        // after the refresh below (the same checks `settle` runs on an edit's own solve).
        let solved_geometry: std::collections::BTreeMap<u64, solidcraft_sketch::Sketch> =
            self.model.results.iter().filter_map(|r| r.state.sketch(r.id).map(|k| (r.id, k.sketch.clone()))).collect();
        // Whose 3D constraints held before the edit: only those can it break (#10608).
        let wires_held: std::collections::BTreeSet<u64> =
            self.model.results.iter().filter(|r| r.state.sketch(r.id).is_some_and(|k| k.report.wires_ok())).map(|r| r.id).collect();
        // Quantity changes alter topology, so store the regenerated instances in the same
        // transaction as the parameter edit. Later picks and undo must see those same ids.
        let mut updated: Vec<_> = self
            .doc
            .features
            .iter()
            .filter_map(|feature| match &feature.kind {
                solidcraft_doc::FeatureKind::Sketch { sketch, .. }
                    if sketch.patterns.iter().any(solidcraft_sketch::SketchPattern::has_expressions) =>
                {
                    Some((feature.id, sketch.clone()))
                }
                _ => None,
            })
            .collect();
        if !updated.is_empty() {
            let (vals, _) = self.doc.param_values();
            for (_, sketch) in &mut updated {
                self.doc.apply_pattern_values(&vals, sketch)?;
            }
        }
        for (id, sketch) in updated {
            // A thin wall follows the copies the pattern makes now, as when the pattern itself is
            // edited (#30887).
            let followed = self
                .doc
                .features
                .iter()
                .any(|f| matches!(&f.kind, solidcraft_doc::FeatureKind::Extrude { sketch, thin: Some(_), .. } if sketch.0 == id));
            let before = if followed { self.doc.sketch(id).map(|old| old.patterns.clone()).unwrap_or_default() } else { Vec::new() };
            let after = followed.then(|| sketch.clone());
            // design-only: a parameter edit rewrites the design's pattern-quantity sketches.
            *self.doc_mut().sketch_mut(id)? = sketch;
            if let Some(after) = after {
                follow_thin_copies(&mut self.doc_mut().features, id, &before, &after);
            }
        }
        if unsolvable == Unsolvable::Refuse {
            self.refuse_conflicting_sketches_before_refresh(solved_before, &solved_geometry)?;
        }
        self.sketch_finish_pending = false;
        let token_current = self.design_token_is_current();
        self.hold_sheet_sketches();
        let solved = self.refresh_with_joint_report(true);
        if token_current {
            self.follow_design_token();
        }
        // The edit makes a feature change a joint value it reads: refused, the design is restored.
        if let Some(why) = self.joint_param_cycle.take()
            && !self.joint_unsettled_start
        {
            return Err(EngineError::Other(why));
        }
        // On a configuration switch (`Unsolvable::Keep`, #28994), the sketches a value edit would
        // refuse keep their stored shape and are reported instead: by id, and as `<name>: <why>`.
        let keep = unsolvable == Unsolvable::Keep;
        let mut kept = std::collections::BTreeSet::new();
        let mut kept_why = Vec::new();
        for r in &self.model.results {
            // A value a 3D dimension or point of this sketch cannot take (#10608) is refused like
            // one that conflicts; an error from upstream is not the edit's to refuse.
            if r.error.is_some()
                && solved_before.contains_key(&r.id)
                && let Ok(sk) = self.doc.sketch(r.id)
                && !sk.wire_constraints.is_empty()
                && let Err(e) = self.doc.apply_wire_values(&self.doc.evaluation_values(), &mut sk.clone())
            {
                // Kept: the sketch failed, so it is reported with its error and never stored.
                if keep {
                    continue;
                }
                return Err(EngineError::Other(format!("sketch `{}`: {e}; the values were not changed", r.name)));
            }
            if r.error.is_some()
                && let Some(before) = solved_before.get(&r.id)
                && let Ok(sk) = self.doc.sketch(r.id)
                && (!sk.offsets.is_empty() || !sk.freeform_offsets.is_empty() || !sk.freeform_chain_offsets.is_empty())
            {
                let vals = self.doc.evaluation_values();
                let mut trial = sk.clone();
                let applied = self.doc.apply_dimension_values(&vals, &mut trial);
                let offset_err = if own_values(&trial) == *before {
                    None
                } else {
                    match applied {
                        Ok(()) => {
                            let mut solved_trial = sk.clone();
                            self.doc
                                .solve_sketch_with_analysis(
                                    &vals,
                                    &mut solved_trial,
                                    &sk.driving_values(),
                                    Some(sk),
                                    solidcraft_sketch::Analysis::StatusOnly,
                                )
                                .err()
                                .map(|e| e.to_string())
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            msg.contains("offset dimension").then_some(msg)
                        }
                    }
                };
                if let Some(e) = offset_err {
                    if keep {
                        continue;
                    }
                    return Err(EngineError::Other(format!("sketch `{}`: {e}; the values were not changed", r.name)));
                }
            }
            let Some(before) = solved_before.get(&r.id) else { continue };
            // A sketch that failed keeps its last solved geometry, so its own values read as
            // before. What the edit asked of it is the design's sketch with the new values, and
            // the points placed by parameters are compared with where they were before the edit
            // (#23248: a rectangle's corner placed by `E`, its rounds turning over, left `E`
            // changed and the old solid standing). New values the sketch cannot even take (a
            // point placed out of range, a dimension it refuses) are that error: a check that
            // could not run lets nothing through.
            let asked = || -> std::result::Result<_, String> {
                let mut trial = self.doc.sketch(r.id).map_err(|e| e.to_string())?.clone();
                let vals = self.doc.evaluation_values();
                self.doc.apply_dimension_values(&vals, &mut trial).map_err(|e| e.to_string())?;
                self.doc.apply_point_values(&vals, &mut trial).map_err(|e| e.to_string())?;
                Ok((own_values(&trial), placed_points(&trial)))
            };
            // One whose new values could not be applied at all has no geometry in the model.
            let Some(k) = r.state.sketch(r.id) else {
                if !keep
                    && r.error.is_some()
                    && let Err(e) = asked()
                {
                    return Err(EngineError::Other(format!("sketch `{}`: {e}; the values were not changed", r.name)));
                }
                continue;
            };
            let failed = r.error.is_some() || !k.report.keeps_orientation();
            if own_values(&k.sketch) == *before {
                // A configuration is switched to anyway (#28994), as below.
                if keep || !failed {
                    continue;
                }
                match asked() {
                    Err(e) => return Err(EngineError::Other(format!("sketch `{}`: {e}; the values were not changed", r.name))),
                    Ok((v, p)) if v == *before && solved_geometry.get(&r.id).is_none_or(|was| p == placed_points(was)) => continue,
                    Ok(_) => {}
                }
                let why = r.error.clone().unwrap_or_else(|| k.report.failure(|f| format!("its constraints would conflict ({f})")));
                return Err(EngineError::Other(format!("sketch `{}`: {why}; the values were not changed", r.name)));
            }
            if !k.report.keeps_orientation() {
                // A configuration is switched to anyway (#28994): the sketch keeps the shape it
                // had, since a sketch that didn't solve is never stored as solved
                // (`Model::edited_sketches`), and is reported as not solved.
                if keep {
                    continue;
                }
                // The solve names the constraints it gave up on, which may take in ones the
                // conflict does not need: the dimensions the value changed, with the constraints
                // they conflict with (as a refused edit names them), when that set can be found.
                return Err(sketch_conflict_error(&self.doc, &r.name, before, solved_geometry.get(&r.id), &k.sketch, &k.report));
            }
            if let Some(w) = k.report.wires.as_ref().filter(|w| !w.ok && wires_held.contains(&r.id)) {
                let why = w.failure(|f| format!("its 3D constraints would conflict ({f})"));
                if keep {
                    kept.insert(r.id);
                    kept_why.push(format!("{}: {why}", r.name));
                    continue;
                }
                return Err(EngineError::Other(format!("sketch `{}`: {why}; the values were not changed", r.name)));
            }
            // The value changed this sketch and it still solves: refuse it the way `settle`
            // refuses an edit's solve when the curve was squeezed away or points thrown far,
            // so a zero (or wild) value is never stored as a sketch that can't be solved back.
            if let Some(before_sketch) = solved_geometry.get(&r.id)
                && let Some(why) = cmd::collapse_reason(before_sketch, &k.sketch)
            {
                if keep {
                    kept.insert(r.id);
                    kept_why.push(format!("{}: {why}", r.name));
                    continue;
                }
                return Err(EngineError::Other(format!("sketch `{}`: {why}; the values were not changed", r.name)));
            }
        }
        self.kept_sketches = kept_why;
        // Checked first: storing makes the document unique (a copy when the undo step shares it).
        let refreshed_before = Arc::as_ptr(&self.doc) as usize;
        let adopted = self.model.edited_sketches(&self.doc).any(|s| !kept.contains(&s.feature));
        if adopted {
            if let Ok(mut index) = self.placement_index_cache.lock() {
                *index = None;
            }
            self.forget_consumed_sketches();
            self.forget_hardware_holes();
            self.forget_dirty_answer();
            self.model.adopt_solved_sketches_shared_except(&mut self.doc, &kept);
        }
        if let Some(before) = before {
            self.keep_legacy_extrude_profiles(&before);
        }
        self.inherit_new_copy_appearances(&previous_copies);
        // The document now stores solved sketch points and copy looks the model already has:
        // the refresh is still current, so the command's end need not evaluate them again.
        self.keep_refreshed_doc(refreshed_before);
        Ok(solved)
    }

    /// A dimension edit can renumber the regions of the open sketch. Preserve old Extrude
    /// selections when the sides of their curves identify the same picks in both solves.
    /// Only update extrudes after the marker, which will evaluate when the sketch closes.
    fn keep_legacy_extrude_profiles(&mut self, before: &ModelState) {
        use solidcraft_doc::{FeatureKind, ProfileSel, capture_profile_selection, profile_selection_indices};

        let Some((sketch, marker)) = self.active_sketch.zip(self.doc.marker) else { return };
        let after = self.model.state();
        let (Some(before), Some(after)) = (before.sketch(sketch), after.sketch(sketch)) else { return };
        if !before.report.keeps_orientation() || !after.report.keeps_orientation() || own_values(&before.sketch) == own_values(&after.sketch) {
            return;
        }
        let picks: Vec<_> = self
            .doc
            .features
            .iter()
            .skip(marker)
            .filter_map(|feature| {
                let FeatureKind::Extrude { sketch: source, profiles: ProfileSel::Indices { indices }, .. } = &feature.kind else { return None };
                // The reported regression covers multiple picks. Single picks can also renumber and need separate coverage.
                if source.0 != sketch || indices.len() < 2 || feature.suppressed {
                    return None;
                }
                let selection = capture_profile_selection(before, indices).ok()?;
                if !matches!(selection, ProfileSel::SidedCurves { .. }) {
                    return None;
                }
                let new_indices = profile_selection_indices(after, &selection).ok()?;
                (new_indices.len() == indices.len() && new_indices.as_slice() != indices.as_slice()).then_some((feature.id, selection))
            })
            .collect();
        for (id, selection) in picks {
            if let Some(feature) = self.doc_mut().feature_mut(id)
                && let FeatureKind::Extrude { profiles, .. } = &mut feature.kind
            {
                *profiles = selection;
            }
        }
    }

    /// Install the host's validated live view registry without orphaning the current edit.
    pub fn set_view_context(&mut self, context: ViewContext) -> std::result::Result<(), String> {
        if self.active_sketch.is_some()
            && let Some(owner) = self.sketching_view
        {
            context.resolve_sketch_target(Some(owner))?;
        }
        self.checked_sheet_sketch_owner(&context, self.active_sheet_sketch.as_deref(), &self.doc).map_err(|error| error.to_string())?;
        self.view_context = context;
        Ok(())
    }

    /// Check a computed owner against today's open views, before adopting it.
    pub(crate) fn checked_sketch_owner(&self, active: Option<u64>, owner: Option<u64>) -> Result<Option<u64>> {
        if active.is_none() {
            return Ok(None);
        }
        self.view_context.resolve_sketch_target(owner).map(Some).map_err(EngineError::Other)
    }

    /// Geometry history remains usable after its former editing view closes. A closed owner
    /// never transfers sketch mode to another view; callers finalize any temporary marker.
    pub(crate) fn historical_sketch_owner(&self, active: Option<u64>, owner: Option<u64>) -> Option<u64> {
        active.and_then(|_| self.view_context.resolve_sketch_target(owner).ok())
    }

    pub(crate) fn requested_sketch_view(&self, params: &Value, cmd: &str) -> Result<u64> {
        let requested = match params.get("view") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                value
                    .as_u64()
                    .filter(|id| (1..=1 << 53).contains(id))
                    .ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: "view must be an open view ID from 1 to 2^53".into() })?,
            ),
        };
        self.view_context.resolve_sketch_target(requested).map_err(|msg| EngineError::BadParams { cmd: cmd.into(), msg })
    }

    /// Run a command with JSON parameters (no dialogs). Undoable commands record an undo step
    /// when they change the document; a failing or panicking command leaves it unchanged. The
    /// host's check ([`Session::set_command_check`]) is asked first, on every call (commands that
    /// a command runs through `execute` included).
    ///
    /// A command that takes `live` ([`CommandSpec::live`]) run with `live: true` is one frame of
    /// an interactive gesture: the model shows its sketch's new solution and keeps every later
    /// feature's last result (stale) instead of evaluating them. Any other command that reads
    /// the model ([`CommandSpec::reads_model`]) first evaluates a stale model in full, so the
    /// gesture's end (`sketch.drag_end`, or whatever runs next after an abandoned gesture) brings
    /// the model up to date before anything reads it.
    ///
    /// It runs on the design's own kernel ([`solidcraft_doc::kernel_stamp::RunsOn`]).
    pub fn execute(&mut self, id: &str, params: &Value) -> Result<Value> {
        let runs_on = self.doc.runs_on.clone();
        runs_on.run(|| self.execute_on_its_kernel(id, params))
    }

    fn execute_on_its_kernel(&mut self, id: &str, params: &Value) -> Result<Value> {
        if let Some(call) = plugin::resolve_call(self, id, params)? {
            return self.execute("plugin.run", &call);
        }
        let spec = find_command(id).ok_or_else(|| EngineError::UnknownCommand(id.into()))?;
        self.with_sketch_exit_receiver(spec.id, |session| session.execute_registered(spec, params))
    }

    fn execute_registered(&mut self, spec: &CommandSpec, params: &Value) -> Result<Value> {
        // Switching rows changes the design only to the row, and a save only what it writes down:
        // the rows checked before stay checked.
        let switches = spec.id == "config.activate";
        let keeps = switches || matches!(spec.id, "file.save" | "file.save_as");
        let run = |session: &mut Self| session.run_copy_command(spec.id, params, |session| session.execute_registered_inner(spec, params));
        // A command refused or cancelled applies nothing: not what it found in rows either.
        let found = (self.row_checks.clone(), self.row_failures.clone());
        let replacements = self.replacements;
        // Selected faces and edges are followed through whatever this command does to the model. Not on a
        // copy: a plugin's own commands run on one, and the live session follows its whole run.
        let shapes_picked = !self.is_copy && self.selection.iter().any(|x| matches!(x, Sel::Face { .. } | Sel::Edge { .. }));
        let picked_on = shapes_picked.then(|| self.world_state().ok()).flatten().map(|world| (world, cmd::shape_picks(self)));
        let mut out = if keeps { self.keeping_row_checks(switches, run) } else { run(self) };
        // Refused on bodies another build saved: tried once more on those this build makes (#33240).
        let refused = matches!(&out, Err(EngineError::Feature(_) | EngineError::RefusedFaces(_) | EngineError::Other(_)));
        let live = params.get("live").and_then(Value::as_bool) == Some(true);
        if refused && spec.undoable && !keeps && !live && frames::depth() == 0 {
            if self.take_matching_rebuild() {
                out = run(self);
            } else if solidcraft_doc::progress::cancelled() || self.stop.is_stopped() {
                // Cancelled while it waited for the rebuild: said as any other cancelled step.
                out = Err(EngineError::Cancelled(spec.id.to_string()));
            }
        }
        if out.is_err() && self.replacements == replacements {
            (self.row_checks, self.row_failures) = found;
        }
        if let Some((before, picked)) = picked_on.filter(|_| out.is_ok()) {
            cmd::follow_picks(self, &before, &picked);
        }
        out
    }

    fn execute_registered_inner(&mut self, spec: &CommandSpec, params: &Value) -> Result<Value> {
        if let Some(refusal) = self.provisional_refusal(spec) {
            return Err(refusal);
        }
        self.check_command(spec, params)?;
        // Before anything is evaluated or written.
        cmd::export_guard::refuse(self, spec.id, params)?;
        // Only edits run on a design deferred edits left unevaluated, and only on one left by
        // their own kind: moves of sketch points are a run of their own. Restoring a checkpoint
        // discards them without wasting a rebuild.
        let continues_run = match spec.id {
            "timeline.edit" | "parameters.change" | "timeline.delete" => !self.deferred_dirty || !self.deferred_moves,
            "sketch.move_point" | "sketch.move_points" => self.deferred_edits.is_empty() && (!self.deferred_dirty || self.deferred_moves),
            "edit.restore_checkpoint" => !params.get("forget").and_then(Value::as_bool).unwrap_or(false),
            _ => false,
        };
        if !continues_run {
            if self.deferred_dirty {
                self.flush_deferred_edits_checked()?;
                self.settle_pattern_names();
            }
            self.clear_deferred_edits();
        }
        // welded parts move as one: the parts each weld's beads touch are those of the model as it
        // is before a command moves or solves parts, also with no view to build the beads (the
        // CLI)
        if self.needs_weld_ties(spec) {
            // (on the design, not on the frame of a drag shown ahead of it)
            let shown = self.drag_preview.take();
            let can_wait = self.weld_ties_can_wait(spec);
            self.late_ties.from = if can_wait || self.late_ties.probe {
                let world = self.world_without_weld_ties();
                // (a command that itself reads what the beads touch: needed as soon as one is missing)
                if self.late_ties.probe && !can_wait && world.is_some() {
                    self.late_ties.want();
                }
                world
            } else {
                self.tie_welds_to_model();
                None
            };
            self.drag_preview = shown;
        }
        self.late_ties.running = self.late_ties.running.saturating_add(1);
        let result = self.execute_tied(spec, params);
        self.late_ties.running = self.late_ties.running.saturating_sub(1);
        // (a design left to be evaluated later solves its joints then)
        if self.late_ties.running == 0 && !self.deferred_dirty && !self.model.is_stale() {
            self.late_ties.from = None;
        }
        result
    }

    /// The rest of [`Session::execute_registered_inner`], the welds tied, or to be tied if a part moves.
    fn execute_tied(&mut self, spec: &CommandSpec, params: &Value) -> Result<Value> {
        // Before an open edit is finished for it: a refused sheet sketch leaves the model's open.
        cmd::refuse_outside_drawing(self, spec)?;
        cmd::refuse_step_placement(self, spec, params)?;
        self.note_edit_entry(spec, params);
        let event = self.prepare_command_edit(spec, params)?;
        let prepared = self.take_prepared_edit_source(spec, params);
        let event = event.or(prepared);
        let source = self.edit_source_sketch;
        let depth = self.edit_entry_depth;
        if let Some(event) = event.as_ref().filter(|event| event.domain == SketchDomain::Model) {
            self.edit_source_sketch = Some(event.sketch);
        }
        if self.command_starts_edit(spec, params) {
            self.edit_entry_depth = depth.saturating_add(1);
        }
        let outer = self.stood.take();
        self.stood = self.placed_by_welds_and_joints();
        let result = self.execute_command(spec.id, params);
        // A command that ran this one goes on from the design as it is now.
        self.stood = outer.map(|_| self.doc.clone());
        self.edit_source_sketch = source;
        self.edit_entry_depth = depth;
        result.map(|value| edit_start::finished_reply(value, event.as_ref()))
    }

    fn execute_command(&mut self, id: &str, params: &Value) -> Result<Value> {
        if let Some(call) = plugin::resolve_call(self, id, params)? {
            return self.execute("plugin.run", &call);
        }
        let spec = find_command(id).ok_or_else(|| EngineError::UnknownCommand(id.to_string()))?;
        self.execute_spec(spec, params)
    }

    fn execute_spec(&mut self, spec: &cmd::CommandSpec, params: &Value) -> Result<Value> {
        // A joint graph laid out by one reach serves only the next reach, with nothing in between.
        if spec.id != "joint.reach" {
            self.carried_layout = None;
        }
        // Plugin data is transient view state, so it stays out of undo snapshots.
        // Restore it for every command error, including failures after guest publication.
        let plugin_panels_before = (spec.id == "plugin.run").then(|| (self.plugin_state.panels.clone(), self.plugin_state.timers.clone()));
        let edits = spec.undoable
            && !matches!(
                spec.id,
                "edit.undo"
                    | "edit.redo"
                    | "edit.restore_checkpoint"
                    | "sketch.cancel"
                    | "timeline.rollback"
                    | "timeline.roll_to"
                    | "timeline.step_back"
                    | "timeline.step_forward"
                    | "timeline.roll_to_start"
                    | "timeline.roll_to_end"
            );
        let editing = std::mem::replace(&mut self.editing, edits);
        let result = self.run_copy_command(spec.id, params, |session| session.execute_spec_inner(spec, params));
        if result.is_err() {
            self.carried_layout = None;
        }
        self.editing = editing;
        if result.is_err()
            && let Some((panels, timers)) = plugin_panels_before
        {
            self.plugin_state.panels = panels;
            self.plugin_state.timers = timers;
        }
        result
    }

    fn execute_spec_inner(&mut self, spec: &cmd::CommandSpec, params: &Value) -> Result<Value> {
        if panels::commands::is_command(spec.id) {
            // Layout is application state. Even a missing capability must not
            // clear live links, map picks, snapshot, evaluate or refresh a design.
            panels::commands::parse_command(spec.id, params)?;
            return Err(EngineError::Panel(panels::error(panels::Rule::Capability, "application layout backend was not injected")));
        }
        // The command, the evaluation it causes and the refresh after it: one profiler span.
        let _span = solidcraft_profile::span("command", spec.id);
        let host_viewport = self.render_viewport.clone();
        let model_focus = self.model_focus;
        let host_jobs = self.render_jobs.host.clone();
        let additional_jobs = self.render_jobs.additional.clone();
        let live = spec.live.filter(|_| params.get("live").and_then(Value::as_bool) == Some(true));
        // A disabled command must not evaluate a stale model merely because it was tried from a
        // drawing. Shared sheet tools read only drawing data.
        if self.open_drawing.is_some() {
            spec.allowed_for(self, params).map_err(|why| EngineError::Disabled(spec.id.to_string(), why))?;
        }
        let reads_model = spec.reads_model
            && !(self.sheet_sketching() && spec.part == cmd::Part::Sketch)
            && !(spec.id == "selection.delete" && cmd::delete::in_drawing(self, params));
        let leaves_evaluation = self.leaves_evaluation.contains(&spec.id);
        let had_deferred = self.deferred_dirty;
        // What an import's SMLib check found since it was shown is in the model a command reads.
        self.model.settle_import_checks();
        if live.is_none() {
            self.live_links = None;
            // A command that reads the model reads it checked: the checks the window's last
            // refresh left running end first, and a refusal among them leaves the model stale,
            // evaluated just below ([`Session::set_background_checks`]).
            if reads_model {
                self.model.settle_feature_checks(true);
            }
            if reads_model && (self.model.is_stale() || (self.sketch_finish_pending && !leaves_evaluation)) {
                // Evaluated for the command to read: its checks end before it reads.
                let background = std::mem::replace(&mut self.background_checks, false);
                let finished = self.sketch_finish_pending && !self.model.is_stale();
                self.refresh();
                if finished {
                    self.settle_pattern_names();
                } else {
                    self.keep_copy_places();
                }
                self.hide_split_pieces();
                self.background_checks = background;
            }
        }
        // Before the first edit, while the model still is the one the design was saved with.
        if spec.undoable {
            cmd::old_sections::settle(self);
            cmd::split_picks::settle(self);
        }
        // Bodies are made with their names trimmed, so a command given one with its spaces finds it.
        let mut trimmed = params.clone();
        let params = if self.trim_body_names(spec.id, &mut trimmed) { &trimmed } else { params };
        spec.allowed_for(self, params).map_err(|why| EngineError::Disabled(spec.id.to_string(), why))?;
        // The normal refresh below evaluates both suppression and a restored sketch marker.
        // A sketch edit can rebuild later features in place, so compare to when the sketch opened.
        let working_before = match spec.id {
            "timeline.suppress" => Some(Arc::new(cmd::working_features(self))),
            "sketch.finish" if !self.sheet_sketching() => {
                self.sketch_entry.as_ref().filter(|entry| Some(entry.sketch) == self.active_sketch).map(|entry| entry.working_features.clone())
            }
            _ => None,
        };
        // The warnings to compare with, likewise: a wall can be left floating (#36378).
        let warned_before = match spec.id {
            "timeline.suppress" | "timeline.delete" | "timeline.reorder" | "timeline.reorder_many" | "timeline.move_many" => {
                Some(Arc::new(schema::parameters::WarnedFeature::before(&self.model.results)))
            }
            "sketch.finish" if !self.sheet_sketching() => {
                self.sketch_entry.as_ref().filter(|entry| Some(entry.sketch) == self.active_sketch).and_then(|entry| entry.warned.clone())
            }
            _ => None,
        };
        // The joints that fail now, to compare with: an edit can take away what one holds (#43993).
        let joints_before = matches!(
            spec.id,
            "timeline.edit"
                | "timeline.redefine"
                | "timeline.suppress"
                | "timeline.reorder"
                | "timeline.reorder_many"
                | "timeline.move_many"
                | "solid.convert_blend"
        )
        .then(|| self.joint_issues_before_a_change());
        // With the history rolled back the features after the marker are not built: a suppress
        // checks them on the whole history, as a delete does (#3471).
        let rolled_back_before = (spec.id == "timeline.suppress" && self.doc.marker.is_some()).then(|| (self.doc.clone(), self.model.clone()));
        // Before anything changes: a refusal leaves the session exactly as it was.
        // A parameter's rename, and a change of units, also rewrite the open Edit Face's moves.
        let rewrites_form = (spec.id.starts_with("parameters.") || spec.id == "document.units")
            && self.forms_prototype.as_ref().is_some_and(|form| form.keeps_expressions());
        let form_before = ((spec.id.starts_with("form.") || rewrites_form)
            && !matches!(spec.id, "form.prototype.inspect" | "form.prototype.validate" | "form.blend.export"))
        .then(|| self.forms_prototype.clone());
        if let Some(form) = &form_before {
            self.remember_form_at_checkpoints_from(form);
        }
        // The end of a drag builds what reads its values before the command's own step is taken.
        if frames::depth() == 0 {
            self.hold_joint_values(spec.id, params)?;
        }
        let open_drawing = self.open_drawing;
        let redo_watch_before = self.redo_watch.clone();
        let history_before = (spec.id == "plugin.run").then(|| (self.undo.clone(), self.redo.clone()));
        self.note_pattern_pieces();
        let mut before = Snapshot {
            part: open_drawing.filter(|_| match spec.part {
                cmd::Part::Drawing => true,
                // A shared sketch tool's step is the drawing's on a sheet sketch, else the model's;
                // a delete's is the drawing's when it deletes the drawing's objects.
                cmd::Part::Sketch => self.sheet_sketching(),
                cmd::Part::Open => cmd::delete::in_drawing(self, params),
                cmd::Part::Model | cmd::Part::Any => false,
            }),
            ..Snapshot::of(self, spec.label)
        };
        // The closed save writers rename history in place, without changing its steps.
        // Retain only their lengths: pinning every old document would force copies on Save As.
        let sketch_save_history_len =
            (before.sketch_entry.is_some() && matches!(spec.id, "file.save" | "file.save_as")).then_some((self.undo.len(), self.redo.len()));
        let link_read_before = (spec.id == "component.relink").then(|| before.doc.clone());
        let link_observations_before = self.plugin_state.link_changes.clone();
        let link_reads_before = self.plugin_state.link_reads.clone();
        let link_read_source_before = self.plugin_state.link_read_source.clone();
        // A file a command names for Update Links is allowed once the command has succeeded: one
        // refused after it ran (a check below, a cancel) allows nothing more than before it.
        let linked_files_before = self.plugin_state.linked_files.clone();
        let ids = self.ids.clone();
        let design_before = self.design_revision.clone();
        let identity_before = self.document_id.clone();
        // Going back to a checkpoint can bring another design, with its file and history. Cancelled,
        // it leaves the design that was open with its own, and the checkpoint to go back to again.
        let restore_before = (spec.id == "edit.restore_checkpoint").then(|| BeforeRestore::of(self));
        let section_before = self.section_state();
        // Where new geometry goes: not in the design, but a replay needs it (component.activate).
        let active_before = (self.active_component, self.active_occurrence_path.clone());
        let replacements = self.replacements;
        let null = Value::Object(Default::default());
        let params = if params.is_null() { &null } else { params };
        let given = params;
        // Picks in the world go into their component's frame (once: commands run by commands
        // already have them there).
        let (_nested, outermost) = frames::Nested::enter(spec.id);
        if outermost {
            self.plugin_state.step_owner = None;
            self.plugin_state.own_undo_applied = false;
        }
        // The model's evaluation goes with the step an undoable edit saves (not a drag's frames):
        // undoing the edit takes it back. Taken back below once undo or redo offered a step's own.
        if outermost
            && spec.undoable
            && live.is_none()
            && before.part.is_none()
            && self.keep_step_evaluations
            && solidcraft_doc::step_evaluation_bytes() > 0
        {
            before.evaluated = self.model.kept_evaluation();
        }
        let offered_before = self.model.primed_count();
        // The person's or an agent's action, for usage statistics: timed, and counted below.
        #[cfg(feature = "usage-stats")]
        let usage_clock = (outermost && live.is_none() && self.count_usage).then(web_time::Instant::now);
        #[cfg(feature = "usage-stats")]
        let mut usage_operation = false;
        if outermost {
            frames::reset_inner_undoable();
            self.numbered_views.clear();
        }
        if outermost && live.is_none() {
            self.watch_kept_bodies(false);
        }
        let world_picks = frames::take_host_world_picks() || outermost;
        let mut mapped = if world_picks { frames::prepare_world_picks(self, spec.id, params)? } else { None };
        let _copy_context = world_picks.then(|| frames::copy_context(spec.id, mapped.as_mut()));
        let params = mapped.as_ref().unwrap_or(params);
        let parameters_before = (outermost && spec.id.starts_with("parameters.")).then(|| (before.doc.clone(), self.revision));
        let journal_form = outermost && self.crash_journal && crash::enabled();
        let form_replay_before = journal_form.then(|| self.form_replay_revision()).flatten();
        if outermost {
            crash::command_begin(self, spec.id, given);
        }
        let scope = crash::Scope::enter();
        self.refreshed_doc = None;
        self.joint_param_cycle = None;
        self.joint_unsettled_start = self.joint_unsettled_now;
        self.joint_cycle_refused = outermost && spec.undoable && !self.joint_unsettled_start;
        // This execute's own undo step, when a joint value is in play: pushed without trimming the
        // history (trimming waits for the verdict below, as it would lose the oldest step to a
        // command that then fails), with the redo steps it drops and where they were.
        let mut pushed_step = false;
        let mut deferred_trim = false;
        let mut superseded: Vec<(usize, Snapshot)> = Vec::new();
        let before_inspection_picks = outermost.then(|| (self.control_nets.clone(), self.comb.clone()));
        let track_copy_appearances = outermost
            && live.is_none()
            && spec.effect == craft_plugin::Effect::Edit
            && !matches!(spec.id, "edit.undo" | "edit.redo" | "edit.restore_checkpoint" | "file.save" | "file.save_as");
        // Only hold a strong handle when tracking copy appearances on non-live edits: live drag
        // frames rely on `Arc::make_mut` updating `ModelState` in place (strong=1, weak=0).
        let before_state = track_copy_appearances.then(|| self.model.state());
        // The open sketch, and the design and model from before it was opened: what Finish Sketch
        // compares with, as the change was made in the commands before it.
        let opened = self.sketch_entry.as_ref().filter(|entry| Some(entry.sketch) == self.active_sketch);
        let opened = opened.and_then(|entry| Some((entry.sketch, entry.doc.clone(), entry.model.clone()?)));
        let unsplit = (outermost
            && live.is_none()
            && !matches!(spec.id, "edit.undo" | "edit.redo" | "edit.restore_checkpoint" | "file.save" | "file.save_as")
            && cmd::piece_names::may_split_first(&self.doc))
        .then(|| self.model.state());
        let previous_copies = if track_copy_appearances { self.snapshot_copy_bodies() } else { std::collections::HashMap::new() };
        if track_copy_appearances {
            cmd::weld_along::look_at_copies(self);
        }
        // Undo, redo, a rolled-back batch or a cancelled sketch may have put back a design with an
        // older id counter: an edit starts past every id the session gave out (#28014), as part of
        // the edit's own step, so a replay of the journal takes it the same way. A command that
        // then leaves the design as it found it gets the design back without the raise (below), so
        // it changes nothing and keeps what can be redone. A weak handle, so an edit is not made to
        // copy the design.
        // The same goes for the marks an older design gets with its first edit, set while every body is
        // there ([`Session::to_mark_names`]). Cancel Sketch puts back a design of its own.
        let edits = live.is_none() && spec.undoable && !matches!(spec.id, "edit.undo" | "edit.redo" | "edit.restore_checkpoint");
        let raise = edits && outermost && self.doc.next_id < self.issued_ids;
        let marked = if edits && before.part.is_none() && !matches!(spec.id, "sketch.cancel" | "file.save" | "file.save_as") {
            self.to_mark_names(outermost)
        } else {
            NameMarks::default()
        };
        let raised = if raise || !marked.is_empty() {
            // The raise is no change of the design: the copy shares the design's revision, given
            // here if it had none yet, and the design keeps it when it is put back (#35773).
            self.design_revision();
            let from = Arc::as_ptr(&self.doc);
            // The marks change no name of a body there is, so results known to be this design's stay.
            let keep =
                (!marked.is_empty() && self.model.fingerprinted_for(&self.doc)).then(|| self.model.pinned_prefix(&self.doc, &marked.features()));
            if raise {
                self.doc_mut().next_id = self.issued_ids;
            }
            if !marked.is_empty() {
                self.mark_names(&marked);
            }
            if let Some(keep) = keep {
                self.keep_results(keep);
            }
            self.share_design_revision(from);
            Some(Arc::downgrade(&self.doc))
        } else {
            None
        };
        let was_raised = raised.is_some();
        // The design a command that marked first started from: a rename shows against this one.
        let started = (!marked.is_empty()).then(|| self.doc.clone());
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match live {
            Some(run) => run(self, params),
            None => (spec.run)(self, params).map(|v| (v, None)),
        }));
        drop(scope);
        // Keep the candidate local across post-command checks. Even an early error drops it.
        let staged_section = self.drawing_scenes.staged_section.take();
        let r = match r {
            Ok(r) => r,
            Err(p) => {
                let msg = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
                Err(EngineError::Internal(spec.id.to_string(), msg))
            }
        };
        if raised.and_then(|raised| raised.upgrade()).is_some_and(|raised| Arc::ptr_eq(&raised, &self.doc)) {
            self.put_back_unmarked(before.doc.clone(), &marked);
        }
        // A virtual component holds nothing, whichever change tries to put something in it (opening
        // a design, which no undo step follows, reads it as it is).
        let r = match r {
            Ok(v) if spec.undoable && outermost && !Arc::ptr_eq(&self.doc, &before.doc) => {
                cmd::refuse_filled_virtual(&before.doc, &self.doc).map(|()| v)
            }
            r => r,
        };
        // Cancelled while it ran: no result, even one finished before the cancel came in, and
        // the design goes back as it was (solidcore#3247). Opening, starting or recovering a
        // design (which replaces the session) keeps its own Cancel: the features not yet built
        // are skipped and what is built so far is shown (#10577).
        // A successful Save As Mesh already published the file. Keep its reply if Cancel came
        // in during that write.
        let mesh_written = spec.id == "file.save_mesh" && params.get("slicer").is_none_or(Value::is_null) && r.is_ok();
        // Export Each Part keeps its reply too, and an error that names the files written before the
        // Cancel; one that came in before the first file is a plain `Cancelled` already.
        let parts_written = spec.id == "file.export_parts" && matches!(&r, Ok(_) | Err(EngineError::Other(_)));
        let r = if solidcraft_doc::progress::cancelled() && self.replacements == replacements && !mesh_written && !parts_written {
            Err(EngineError::Cancelled(spec.id.to_string()))
        } else {
            r
        };
        // The kernel's internal errors come up without the command's id.
        let r = r.map_err(|e| match e {
            EngineError::Internal(id, msg) if id.is_empty() => {
                crash::kernel_caught();
                EngineError::Internal(spec.id.to_string(), msg)
            }
            e => e,
        });
        // A sketch nobody edits keeps no group open, however its edit ended: in the same step.
        if outermost && r.is_ok() && self.replacements == replacements {
            cmd::close_unedited(self);
        }
        // A value typed as `name = expression` defines the user parameter `name` (#4071), in the
        // same undo step; a refused definition fails the command, which leaves the design as it was.
        let r = match r {
            Ok((v, live_edit)) if params::has_definition(params) => self.define_inline(&before.doc, spec.id, v).map(|v| (v, live_edit)),
            r => r,
        };
        let r = match r {
            Ok(value) if outermost && spec.undoable && self.replacements == replacements => {
                self.refresh_sheet_fill_sources(&before.doc, spec.id).map(|()| value)
            }
            value => value,
        };
        // Part numbers built from parameters follow them, in the same undo step (#26038).
        if r.is_ok()
            && outermost
            && spec.undoable
            && self.replacements == replacements
            && !Arc::ptr_eq(&self.doc, &before.doc)
            && let Some(next) = self.doc.refreshed_part_numbers()
        {
            self.doc = Arc::new(next);
        }
        // A value set to what it already is changes nothing: the design stays the one it was, so
        // there is no undo step and what could be redone still can.
        if outermost
            && self.replacements == replacements
            && SETS_A_VALUE.contains(&spec.id)
            && r.is_ok()
            && !Arc::ptr_eq(&self.doc, &before.doc)
            && (*self.doc == *before.doc || was_raised && same_but_for_an_edits_start(&self.doc, &before.doc, &marked))
        {
            self.put_back_unmarked(before.doc.clone(), &marked);
        }
        // A parameter error that did not name the command names it here: the engine knows which
        // command ran, and the reader of the parameters may not (#6651).
        let r = match r {
            Ok(r) => Ok(r),
            Err(EngineError::BadParams { cmd, msg }) if cmd.is_empty() => Err(EngineError::BadParams { cmd: spec.id.to_string(), msg }),
            // A handler that returns serde's own text ("missing field `x`") gets the contract's
            // words for the same mistake, which name the parameter and the value.
            Err(EngineError::BadParams { cmd, msg }) if schema::is_raw_serde(&msg) => {
                Err(EngineError::BadParams { cmd, msg: schema::reword_raw_serde(spec.contract, params, msg) })
            }
            Err(e) => Err(e),
        };
        // What a link keeps for its linked design's own is that design's to change. A command
        // that put something of this design into it is refused, whichever command it was: the
        // design goes back to what it was, as after any other error.
        let r = match r {
            Ok(done) if outermost && spec.undoable && self.replacements == replacements && !Arc::ptr_eq(&self.doc, &before.doc) => {
                match cmd::kept_changed(&before.doc, &self.doc) {
                    Some(why) => {
                        // Where new geometry goes is not in the design: it goes back here.
                        (self.active_component, self.active_occurrence_path) = active_before.clone();
                        Err(EngineError::BadParams { cmd: spec.id.to_string(), msg: why })
                    }
                    None => Ok(done),
                }
            }
            r => r,
        };
        // A joint value that would read itself, or a Component Pattern that reads one
        // (`Document::joint_value_problem`): refused, the design goes back as it was. A design
        // that already had the problem is not the command's to refuse.
        let r = match r {
            Ok(done)
                if outermost
                    && spec.undoable
                    && self.replacements == replacements
                    && !matches!(spec.id, "edit.undo" | "edit.redo" | "edit.restore_checkpoint")
                    && !Arc::ptr_eq(&self.doc, &before.doc)
                    && (self.doc.has_joint_value_params() || before.doc.has_joint_value_params()) =>
            {
                // Or a named value gone (its joint removed by a group delete or a component's
                // removal) while something still reads it.
                let problem = self
                    .doc
                    .joint_value_problem()
                    .filter(|_| before.doc.joint_value_problem().is_none())
                    .or_else(|| self.doc.joint_value_vanished(&before.doc));
                match problem {
                    Some(why) => {
                        // Deleting the component being worked in moved the user to the top.
                        (self.active_component, self.active_occurrence_path) = active_before.clone();
                        Err(EngineError::Other(why))
                    }
                    None => Ok(done),
                }
            }
            r => r,
        };
        // New/open/recover can replace the Session. Device ownership belongs to the host,
        // so its capability metadata survives those document lifecycle commands.
        self.render_viewport = host_viewport;
        // Which workspace undoes what is the host's too, whichever design is open.
        self.model_focus = model_focus;
        if self.render_jobs.host.is_none() && host_jobs.is_some() {
            self.set_render_job_host(host_jobs)?;
        }
        for (host, _) in additional_jobs {
            self.register_render_job_host(host)?;
        }
        // A model sketch entered while a sheet sketch is edited, with the host not showing the
        // model (a script), ends the sheet sketch as Finish would: its edits are already in the
        // drawing. The shared sketch tools can reach one sketch only, and the model's is what
        // the command asked for; the model's command is never the one refused.
        if !self.model_focus && self.active_sketch.is_some() && before.active_sketch.is_none() && self.active_sheet_sketch.is_some() {
            self.active_sheet_sketch = None;
        }
        // A command that closed the drawing, or opened another, ends its sheet scenes.
        drawing_scene::forget_closed(self);
        self.prune_drawing_selection();
        // A refused command puts the section back, and leaves what is picked of it.
        if r.is_ok() {
            self.drop_moved_cut_faces(&section_before);
        }
        let crash_outcome = if outermost && crash::enabled() {
            let failed = r.as_ref().err().map(ToString::to_string);
            // Commands that only read leave no trace (the journal keeps what a replay needs).
            let changed = !Arc::ptr_eq(&self.doc, &before.doc)
                || self.active_sketch != before.active_sketch
                || self.active_sheet_sketch != before.active_sheet_sketch
                || self.pending_moves != before.pending_moves
                || self.pending_move_records != before.pending_move_records
                || self.open_drawing != open_drawing
                || self.active_component != active_before.0
                || self.active_occurrence_path != active_before.1
                || journal_form && self.form_replay_revision() != form_replay_before
                || spec.id.starts_with("select.");
            Some((before.doc.clone(), changed, failed, ids.seed()))
        } else {
            None
        };
        let changed = !Arc::ptr_eq(&self.doc, &before.doc);
        // Hiding or showing (`browser.visibility`) leaves the document alone, so it needs its own
        // test: it is saved with the design and has an undo step of its own.
        let hidden = self.visibility != before.visibility;
        // A Section Analysis is view state outside the design, with undo steps of its own.
        let sectioned = self.section_state() != section_before;
        if sectioned {
            before.section = Some(section_before);
        }
        // Only what is shown moved (an exploded view, a move not captured yet): the attached cuts
        // on show follow their supports. That changes neither the design nor its undo steps.
        if r.is_ok() && !changed && self.pending_moves != before.pending_moves {
            self.sync_section_sources();
        }
        let result = match r {
            Ok((v, live_edit)) => {
                let mut v = if changed { self.with_created(spec.id, params, &before, v) } else { v };
                if changed && *self.doc != *before.doc && self.replacements == replacements && !matches!(spec.id, "file.save" | "file.save_as") {
                    self.commit_design_token();
                }
                if changed || hidden {
                    // Another design opened, started or recovered is refreshed in full, however
                    // little it differs from the one before: the shortcut proves a session's own
                    // edit kept its model and joints valid, and a new session has had none.
                    let render_only = self.replacements == replacements && self.render_only_change(&before);
                    let display_only = !changed && hidden;
                    let previous_doc = before.doc.clone();
                    let patterned_components = !self.doc.welds.is_empty() && has_component_pattern(&previous_doc);
                    // One undo step per command: the outermost one saves it, for itself or for an
                    // undoable command it ran (#12393), unless it replaced the session (opening a design starts
                    // a fresh history). A command run inside another saves none.
                    let saves = if self.plugin_state.own_undo_applied {
                        false
                    } else if outermost {
                        spec.undoable || (frames::inner_undoable() && self.replacements == replacements)
                    } else {
                        if spec.undoable {
                            frames::note_inner_undoable();
                        }
                        false
                    };
                    self.plugin_state.own_undo_applied = false;
                    let drawing_step = saves && before.part.is_some();
                    let model_step = (saves || spec.undoable) && before.part.is_none();
                    if saves {
                        // An operation for usage statistics: the action that made this undo step
                        // (`usage`). A drag's frames make none until it ends; replays make none.
                        #[cfg(feature = "usage-stats")]
                        if usage_clock.is_some() {
                            usage::note(usage::Bucket::Operations, spec.id);
                            usage_operation = true;
                        }
                        // A new step ends what could be redone in its part; the other parts' redo
                        // steps still hold, as undo puts back only the part a step changed.
                        before.plugin_owner = self.plugin_state.step_owner.take();
                        before.active_switch = self.active_switch_since(&active_before);
                        let in_play = outermost && (before.doc.has_joint_value_params() || self.doc.has_joint_value_params());
                        if let Some(dropped) = self.push_drag_step(before, in_play) {
                            pushed_step = true;
                            deferred_trim = in_play;
                            superseded = dropped;
                        }
                        self.trim_step_evaluations();
                    }
                    let is_save = matches!(spec.id, "file.save" | "file.save_as");
                    if matches!(spec.id, "edit.undo" | "edit.redo" | "edit.restore_checkpoint") {
                        // (which patterns made their copies then is another matter: looked at again before the next command)
                        self.copies_made.clear();
                    }
                    let pin = outermost && live_edit.is_none() && !render_only && !self.deferred_dirty && !is_save;
                    // A live frame opens a drag or keeps it open; any other change to the design ends it.
                    self.live_drag = live_edit.is_some() || (self.live_drag && !changed);
                    match live_edit {
                        Some(edit) => {
                            let sketch = edit.sketch;
                            self.hold_sheet_sketches_for_edit();
                            self.refresh_live(edit);
                            self.live_links = Some((sketch, self.doc.clone(), self.revision));
                        }
                        None if render_only => self.refresh_render(&previous_doc),
                        None if display_only => self.refresh_display(),
                        // A save evaluates nothing once its file is written: what it changed (the
                        // names it pinned, the design's name, a rebuild it waited for) needs no
                        // evaluation, as a command's own pins need none. A refresh here could
                        // change the design again (prune the browser, solve the joints) after it
                        // was marked saved: the design left unsaved, the file without the change.
                        None if is_save => self.revision += 1,
                        // The next command that reads the model evaluates the design, as after
                        // a finished sketch.
                        None if leaves_evaluation => {
                            self.hold_sheet_sketches_for_edit();
                            self.sketch_finish_pending = true;
                            self.revision += 1;
                        }
                        None => self.refresh_from(
                            started.as_ref().unwrap_or(&previous_doc),
                            matches!(spec.id, "edit.undo" | "edit.redo" | "edit.restore_checkpoint"),
                        ),
                    }
                    // Undo and redo put back the names with the design.
                    if matches!(spec.id, "edit.undo" | "edit.redo" | "edit.restore_checkpoint") || self.replacements != replacements {
                        self.renote_patterns();
                    } else if !render_only && !display_only && !is_save {
                        self.settle_pattern_names();
                    }
                    // Now that `self.model` holds its new states, drop any kept step evaluation
                    // whose unshared footprint exceeds the byte budget (#29271).
                    if !render_only && !display_only {
                        self.trim_step_evaluations();
                    }
                    // A row the change added takes its item number in the same undo step; numbers
                    // draw nothing, so the model and the placed world stay.
                    if spec.undoable && outermost && live.is_none() {
                        let numbered = self.doc.clone();
                        if cmd::record_item_numbers(self) {
                            self.refresh_render(&numbered);
                        }
                    }
                    // A drawing's step keeps the views whose saved numbers it changed, the new
                    // rows' just saved included, so its undo puts them back with the drawing.
                    if drawing_step && let Some(step) = self.undo.last_mut() {
                        step.numbers = solidcraft_doc::bom::renumbered_views(&step.doc, &self.doc, &self.numbered_views);
                    }
                    if pin && !matches!(spec.id, "edit.undo" | "edit.redo" | "edit.restore_checkpoint") {
                        self.hide_split_pieces();
                        cmd::kept_body::drop_mended_errors(&mut v, &self.doc, &self.model);
                    }
                    if pin {
                        if let Some(was) = unsplit {
                            cmd::piece_names::evaluate_first_splits(self, &was);
                        }
                        if !display_only
                            && self.replacements == replacements
                            && !matches!(spec.id, "edit.undo" | "edit.redo" | "edit.restore_checkpoint")
                            && let Some(prev) = before_state.clone().filter(|prev| !Arc::ptr_eq(prev, &self.model.state()))
                        {
                            self.inherit_new_copy_appearances(&previous_copies);
                            let unmarked = self.doc.clone();
                            let (was, prev) = opened
                                .filter(|(sketch, ..)| self.active_sketch != Some(*sketch))
                                .map_or_else(|| (previous_doc.clone(), prev), |(_, doc, model)| (doc, model));
                            if cmd::carry_looks_to_late_pieces(self, &prev, &was) {
                                self.refresh_render(&unmarked);
                            }
                        }
                        if !matches!(spec.id, "edit.undo" | "edit.redo" | "edit.restore_checkpoint") {
                            cmd::piece_names::warn(&mut v, cmd::piece_names::brought_back(self, &previous_doc));
                        }
                        // A drawing's dimensions, balloons and hidden parts follow a part moved into
                        // another component and a body moved to another part (#41888), in the same
                        // step. Undo and redo have done so already (`go_to`).
                        if self.replacements == replacements && !matches!(spec.id, "edit.undo" | "edit.redo" | "edit.restore_checkpoint") {
                            let followed = self.doc.drawings_following_moves(&previous_doc);
                            if !followed.is_empty() {
                                let unfollowed = self.doc.clone();
                                for drawing in followed {
                                    self.doc_mut().put_drawing(drawing);
                                }
                                self.refresh_render(&unfollowed);
                            }
                        }
                        self.pin_body_names();
                        // Undo takes the mark back with the command that set it, and so does Cancel Sketch.
                        // Hiding a body leaves the design alone.
                        if saves
                            && !drawing_step
                            && !display_only
                            && !matches!(spec.id, "edit.undo" | "edit.redo" | "edit.restore_checkpoint" | "sketch.cancel")
                        {
                            self.store_name_marks(&previous_doc);
                        }
                        self.pin_dropped_link_names();
                        self.settle_cap_names();
                        // The welds between parts patterned, and between bodies patterned, mirrored
                        // or moved as copies, follow those copies, however there came to be more or
                        // fewer (the feature made or edited, a parameter it reads), in the same undo
                        // step (#24180 W59).
                        if spec.undoable
                            && live.is_none()
                            && !display_only
                            && self.replacements == replacements
                            && !matches!(spec.id, "edit.undo" | "edit.redo" | "edit.restore_checkpoint")
                            && !self.doc.welds.is_empty()
                        {
                            let patterned = patterned_components || has_component_pattern(&self.doc);
                            let along = cmd::weld_along::follow_copies(self, &previous_doc, &previous_copies, patterned);
                            if v.get("occurrences").is_some() || v.get("feature").is_some() {
                                along.notes.iter().for_each(|note| cmd::append_reply_warning(&mut v, note));
                            }
                        }
                    }
                    // Checkpoint restoration restores matching provenance with history;
                    // its rollback delta must not re-mark the reverted owners.
                    if spec.id != "edit.restore_checkpoint" {
                        // The feet of weld-on parts that went with a pattern's copies leave the weld, in the same undo step.
                        if pin
                            && spec.undoable
                            && live.is_none()
                            && self.replacements == replacements
                            && !matches!(spec.id, "edit.undo" | "edit.redo")
                            && !self.doc.weld_parts.is_empty()
                            && let Err(why) = cmd::weld_on::keep::trim(self, &previous_doc)
                        {
                            cmd::append_reply_warning(&mut v, &why.to_string());
                        }
                        // They go along where the features of the part they stand on took it.
                        let since = if pin { cmd::weld_on::keep::since(self, &previous_doc, before_state.as_ref()) } else { None };
                        // (Finish Sketch has no undo step of its own: it is in the one of the sketch's edit)
                        if let Some((doc, was)) = since.filter(|(_, was)| !Arc::ptr_eq(was, &self.model.state()))
                            && (spec.undoable || spec.id == "sketch.finish")
                            && live.is_none()
                            && self.replacements == replacements
                            && !matches!(spec.id, "edit.undo" | "edit.redo")
                            && let Err(why) = cmd::weld_on::keep::follow(self, &doc, &was)
                        {
                            cmd::append_reply_warning(&mut v, &why.to_string());
                        }
                        // A copy of such a part has no weld yet, and a stud that was moved may stand over another weld's.
                        if pin
                            && (spec.undoable || spec.id == "sketch.finish")
                            && live.is_none()
                            && self.replacements == replacements
                            && !matches!(spec.id, "edit.undo" | "edit.redo")
                            && !self.doc.welds.is_empty()
                        {
                            for note in cmd::weld_on::keep::told_since(self, &previous_doc, before_state.as_deref()) {
                                cmd::append_reply_warning(&mut v, &note);
                            }
                        }
                        self.note_redo_changes(&previous_doc, hidden, model_step);
                    }
                } else if sectioned && spec.undoable {
                    let in_play = outermost && (before.doc.has_joint_value_params() || self.doc.has_joint_value_params());
                    if let Some(dropped) = self.push_drag_step(before, in_play) {
                        pushed_step = true;
                        deferred_trim = in_play;
                        superseded = dropped;
                    }
                } else if had_deferred
                    && !self.deferred_dirty
                    && outermost
                    && self.replacements == replacements
                    && !matches!(spec.id, "edit.undo" | "edit.redo" | "edit.restore_checkpoint")
                {
                    self.settle_pattern_names();
                    self.pin_body_names();
                    self.pin_dropped_link_names();
                }
                if let Some((before_doc, before)) = &rolled_back_before {
                    let failing = cmd::newly_failing_in_history(self, before_doc, before);
                    if !failing.is_empty() {
                        v["failing"] = serde_json::json!(failing);
                    }
                } else if let Some(worked) = working_before.filter(|worked| !worked.is_empty()) {
                    let failing = cmd::newly_failing_features(self, &worked);
                    if !failing.is_empty() {
                        v["failing"] = serde_json::json!(failing);
                    }
                }
                // The refresh found a feature that changes a joint value it reads: the command
                // fails, and the design, the undo step and the redo steps are as they were.
                match self.joint_param_cycle.take() {
                    Some(why) if outermost && spec.undoable && self.replacements == replacements && !self.joint_unsettled_start => {
                        if let Some((nets, comb)) = before_inspection_picks {
                            self.control_nets = nets;
                            self.comb = comb;
                        }
                        // No settle check runs during a hold, so no frame of a drag is ever refused.
                        debug_assert!(self.joint_value_hold.is_none(), "no settle check runs during a hold");
                        if pushed_step && let Some(step) = self.undo.pop() {
                            // The drag's step is gone, so its next frame pushes one again.
                            self.joint_hold_pushed = false;
                            for (at, dropped) in std::mem::take(&mut superseded) {
                                self.redo.insert(at.min(self.redo.len()), dropped);
                            }
                            // (The hold's copy of those steps is the same ones: they are back already.)
                            self.joint_hold_superseded.clear();
                            self.ids = ids;
                            self.design_revision = design_before;
                            self.document_id = identity_before;
                            self.doc_generation = self.doc_generation.wrapping_add(1);
                            self.doc = step.doc;
                            self.active_sketch = step.active_sketch;
                            self.sketching_view = step.sketching_view;
                            self.pending_moves = step.pending_moves;
                            self.exploded = step.exploded;
                            self.exploded_view = step.exploded_view;
                            self.pending_move_records = step.pending_move_records;
                            self.pending_joint_bases = step.pending_joint_bases;
                            self.last_capture_state = step.last_capture_state;
                            self.visibility = step.visibility;
                            self.bodies_hidden_together = step.bodies_hidden_together;
                            // Where new geometry goes is not in the design: it goes back here.
                            (self.active_component, self.active_occurrence_path) = active_before.clone();
                            // Brought back as it was, not moved from where the refused solve left it.
                            self.stood = None;
                            self.refresh();
                        }
                        Err(EngineError::Other(why))
                    }
                    _ => {
                        // (Not in a drag's frames: the release trims, or takes its steps back.)
                        if deferred_trim && self.joint_value_hold.is_none() {
                            self.trim_undo_history();
                        }
                        if let Some(warned) = warned_before {
                            cmd::add_changed_warnings(&mut v, self, Arc::unwrap_or_clone(warned));
                        }
                        if let Some(before) = joints_before {
                            cmd::add_failing_joints(&mut v, self, &before);
                        }
                        if outermost && live.is_none() && self.replacements == replacements {
                            let ignored = self.watch_kept_bodies(matches!(spec.id, "edit.undo" | "edit.redo" | "edit.restore_checkpoint"));
                            if !ignored.is_empty() {
                                cmd::kept_body::warn(spec.id, &mut v, &self.doc, &ignored);
                            }
                        }
                        Ok(v)
                    }
                }
            }
            Err(e) => {
                if let Some((undo, redo)) = history_before {
                    self.undo = undo;
                    self.redo = redo;
                }
                if let Some(form) = form_before {
                    self.forms_prototype = form;
                    self.active_component = active_before.0;
                    self.active_occurrence_path = active_before.1.clone();
                }
                // A returned save error has already renamed the history back. Keep its coherent
                // entry bindings while restoring every other entry field below. Unproven failure
                // paths (including a panic before rename-back) use the ordinary rollback.
                let saved_sketch_binding = sketch_save_history_len.and_then(|(undo_len, redo_len)| {
                    let entry = self.sketch_entry.as_ref()?;
                    let original = before.sketch_entry.as_ref()?;
                    let top = entry.undo_len.checked_sub(1).and_then(|i| self.undo.get(i));
                    let anchored = match (top, &entry.undo_top) {
                        (Some(step), Some(doc)) => Arc::ptr_eq(&step.doc, doc),
                        (None, None) => entry.undo_len == 0,
                        _ => false,
                    };
                    (self.undo.len() == undo_len
                        && self.redo.len() == redo_len
                        && self.active_sketch == before.active_sketch
                        && self.sketching_view == before.sketching_view
                        && self.doc.name == before.doc.name
                        && self.doc.as_ref() == before.doc.as_ref()
                        && entry.sketch == original.sketch
                        && entry.undo_len == original.undo_len
                        && entry.restore_marker == original.restore_marker
                        && entry.pending_moves == original.pending_moves
                        && entry.pending_move_records == original.pending_move_records
                        && entry.pending_joint_bases == original.pending_joint_bases
                        && entry.last_capture_state == original.last_capture_state
                        && entry.visibility == original.visibility
                        && entry.doc.as_ref() == original.doc.as_ref()
                        && entry.undo_top.as_deref() == original.undo_top.as_deref()
                        && anchored)
                        .then(|| (entry.doc.clone(), entry.undo_top.clone()))
                });
                // A failed command draws no ids, so a replay of what succeeded draws the same.
                self.ids = ids;
                self.plugin_state.link_changes = link_observations_before;
                self.plugin_state.link_reads = link_reads_before;
                self.plugin_state.link_read_source = link_read_source_before;
                self.plugin_state.linked_files = linked_files_before;
                self.design_revision = design_before;
                self.document_id = identity_before;
                if let Some(open) = restore_before {
                    open.put_back(self);
                }
                self.redo_watch = redo_watch_before;
                self.open_drawing = open_drawing;
                self.active_sheet_sketch = before.active_sheet_sketch.clone();
                self.active_sketch = before.active_sketch;
                self.sketching_view = before.sketching_view;
                self.sketch_entry.clone_from(&before.sketch_entry);
                if let (Some(entry), Some((doc, undo_top))) = (self.sketch_entry.as_mut(), saved_sketch_binding) {
                    entry.doc = doc;
                    entry.undo_top = undo_top;
                }
                if let Some(section) = before.section.take() {
                    self.set_section_state(section);
                }
                if changed
                    || hidden
                    || self.pending_moves != before.pending_moves
                    || self.pending_move_records != before.pending_move_records
                    || self.pending_joint_bases != before.pending_joint_bases
                    || self.last_capture_state != before.last_capture_state
                {
                    // A refused sheet edit can have published its candidate before a later
                    // constraint-policy check. The same proof used for successful drawing
                    // edits keeps rollback from evaluating or clearing a stale source model.
                    let render_only = self.replacements == replacements && self.render_only_change(&before);
                    let previous_doc = self.doc.clone();
                    self.doc_generation = self.doc_generation.wrapping_add(1);
                    self.doc = before.doc;
                    self.active_sketch = before.active_sketch;
                    self.pending_moves = before.pending_moves;
                    self.exploded = before.exploded;
                    self.pending_move_records = before.pending_move_records;
                    self.pending_joint_bases = before.pending_joint_bases;
                    self.last_capture_state = before.last_capture_state;
                    self.visibility = before.visibility;
                    self.bodies_hidden_together = before.bodies_hidden_together;
                    if render_only {
                        self.refresh_render(&previous_doc);
                    } else {
                        self.refresh();
                    }
                }
                if let Some((nets, comb)) = before_inspection_picks
                    && self.replacements == replacements
                {
                    self.control_nets = nets;
                    self.comb = comb;
                }
                Err(e)
            }
        };
        // A finished command gave out the ids below the counter it left; a failed one gave out
        // none, and its design went back with the counter it had.
        if outermost && result.is_ok() {
            if let Some(section) = staged_section {
                drawing_scene::finish_new_section(self, *section);
            }
            self.issued_ids = self.issued_ids.max(self.doc.next_id);
        }
        // What undo or redo offered from its step was for the evaluation just made.
        if matches!(spec.id, "edit.undo" | "edit.redo") {
            self.model.unprime_after(offered_before);
        }
        // Refresh/pinning preserve the authored state just committed. A failure
        // restored its immutable snapshot and pre-call token; saves keep their token.
        self.refreshed_doc = None;
        self.follow_design_token();
        // A sketch open for editing that failed (a projected edge lost by name) is still shown, its
        // lost link marked, so it can be repaired from inside it (#12085).
        if outermost {
            self.model.hold_failed_sketch(&self.doc, self.active_sketch);
            self.release_left();
        }
        if let Some((before, changed, failed, seed)) = crash_outcome {
            // Refresh and body-name pinning can copy the shared document. Remember the final
            // document, so the next command does not mistake that work for an outside edit
            // and discard the replay. Failed commands have restored their document by now.
            crash::command_done(self.crash_journal, changed, &before, &self.doc, (spec.id, given, seed), failed.map_or(Ok(()), Err));
        }
        // The design as the command leaves it, with what its refresh and body-name pinning stored.
        // One refused, or given the value it had, evaluated the design again and left it as it was.
        // One a batch defers changes the design without evaluating it.
        if let Some((before, revision)) = parameters_before
            && (self.revision != revision || !Arc::ptr_eq(&before, &self.doc))
        {
            self.parameter_edits.note(&before, &self.doc);
        }
        // An operation's or a failure's time, and the failure's kind (never its message).
        #[cfg(feature = "usage-stats")]
        if let Some(clock) = usage_clock {
            let failure = result.as_ref().err().and_then(usage::error_kind);
            if usage_operation || failure.is_some() {
                usage::note_compute(spec.id, clock.elapsed().as_secs_f64() * 1000.0);
            }
            if let Some(kind) = failure {
                usage::note_failure(spec.id, kind);
            }
        }
        if result.is_ok() {
            if let Some(before) = link_read_before {
                plugin::record_changed_link_reads(self, &before);
            }
            self.plugin_state.prune_link_changes(&self.doc);
        }
        result
    }

    /// Store the definitions a command left in the design (`Document::define_inline`): its
    /// result names them, `defined` the first (as `sketch.dimension` does) and `definitions` all.
    /// `before`: the design the command was given, whose own texts are left as they are.
    fn define_inline(&mut self, before: &solidcraft_doc::Document, id: &str, mut v: Value) -> Result<Value> {
        let mut doc = (*self.doc).clone();
        let defined = doc.define_inline(before).map_err(|e| EngineError::BadParams { cmd: id.to_string(), msg: e.to_string() })?;
        frames::name_box_corner(&mut doc);
        let Some(first) = defined.first() else {
            // Only definitions of parameters that already exist, typed again as they were made:
            // nothing new to report, but the text now names the parameter.
            if doc != *self.doc {
                self.doc_generation = self.doc_generation.wrapping_add(1);
                self.doc = Arc::new(doc);
            }
            return Ok(v);
        };
        if let Some(out) = v.as_object_mut() {
            out.insert("defined".into(), serde_json::json!(first.name));
            out.insert("definitions".into(), serde_json::json!(defined));
        }
        self.doc_generation = self.doc_generation.wrapping_add(1);
        self.doc = Arc::new(doc);
        Ok(v)
    }

    /// A sketch command's result gets `created`: the ids of the points, curves, constraints and
    /// dimensions it added to its sketch (the `sketch` param, else the active sketch), so every
    /// drawing and modify command reports them the same way (see `cmd::sketch_created`). A command
    /// that runs another one (`sketch.draw.dimensioned`) gets the whole diff, replacing the nested
    /// command's narrower `created`.
    fn with_created(&self, id: &str, params: &Value, before: &Snapshot, mut v: Value) -> Value {
        if !id.starts_with("sketch.") {
            return v;
        }
        let Some(out) = v.as_object_mut() else { return v };
        if let Some(entry) = self
            .active_sheet_sketch
            .as_ref()
            .or(before.active_sheet_sketch.as_ref())
            .filter(|entry| !self.model_focus && self.open_drawing == Some(entry.drawing))
        {
            let current = self.doc.drawing(entry.drawing).and_then(|drawing| drawing.sheet_sketch(entry.sketch));
            if let Some(after) = current.filter(|record| record.owner == entry.owner) {
                let previous = before.doc.drawing(entry.drawing).and_then(|drawing| drawing.sheet_sketch(entry.sketch));
                out.insert("created".into(), cmd::sketch_created(previous.map(|record| &record.sketch), &after.sketch));
            }
            return v; // never fall back to the model after a sheet cancellation
        }
        let named = match params.get("sketch") {
            Some(Value::Number(n)) => cmd::find_sketch(self, &n.to_string(), id).ok().flatten().map(|f| f.id),
            Some(Value::String(x)) => cmd::find_sketch(self, x, id).ok().flatten().map(|f| f.id),
            _ => None,
        };
        let Some(sk) = named.or(self.active_sketch).or(before.active_sketch) else { return v };
        // design-only: a command's `created` compares two snapshots of the design.
        let Ok(after) = self.doc.sketch(sk) else { return v };
        out.insert("created".into(), cmd::sketch_created(before.doc.sketch(sk).ok(), after));
        v
    }

    /// Another design takes the place of this one: its checkpoints keep the file it has now.
    fn remember_file_at_checkpoints(&mut self) {
        if self.checkpoints.iter().all(|checkpoint| checkpoint.document_id != self.document_id) {
            return;
        }
        let file = Arc::new(DesignFile::of(self));
        for checkpoint in self.checkpoints.iter_mut().filter(|checkpoint| checkpoint.document_id == self.document_id) {
            checkpoint.file = Some(file.clone());
        }
    }

    // Every checkpoint since the last Form edit can share the same snapshot.
    // A document-only batch never copies a Form's cage, display or edit history.
    fn remember_form_at_checkpoints(&mut self) {
        if self.checkpoints.last().is_none_or(|checkpoint| checkpoint.form.is_some()) {
            return;
        }
        self.store_form_at_checkpoints(self.forms_prototype.clone());
    }

    fn remember_form_at_checkpoints_from(&mut self, form: &Option<Box<forms_prototype::Form>>) {
        if self.checkpoints.last().is_some_and(|checkpoint| checkpoint.form.is_none()) {
            self.store_form_at_checkpoints(form.clone());
        }
    }

    fn store_form_at_checkpoints(&mut self, form: Option<Box<forms_prototype::Form>>) {
        let form = Arc::new(form);
        for checkpoint in self.checkpoints.iter_mut().rev().take_while(|checkpoint| checkpoint.form.is_none()) {
            checkpoint.form = Some(form.clone());
        }
    }

    /// Remember the design, editing sessions, open drawing, pending positions, undo history and
    /// section; returns the checkpoint's id.
    pub fn checkpoint(&mut self) -> u64 {
        self.push_checkpoint(false, false)
    }

    /// Take an internal temporary checkpoint that does not count toward or evict the user's
    /// [`MAX_CHECKPOINTS`] milestone slots.
    pub fn internal_checkpoint(&mut self) -> u64 {
        self.push_checkpoint(true, false)
    }

    /// Take the checkpoint a batch or a tool itself goes back to (#40374). It is held from the start:
    /// it pushes out no other, ordinary or internal, and none of those taken while it runs pushes it
    /// out. It is dropped when the batch or tool ends. One left behind goes once
    /// [`MAX_CHECKPOINTS`] later ones were held; a batch within a tool holds one each.
    pub fn held_checkpoint(&mut self) -> u64 {
        self.push_checkpoint(true, true)
    }

    fn push_checkpoint(&mut self, internal: bool, held: bool) -> u64 {
        let id = self.next_checkpoint;
        self.next_checkpoint += 1;
        self.checkpoints.push(Checkpoint {
            id,
            document_id: self.document_id.clone(),
            doc: self.doc.clone(),
            form: None,
            active_sketch: self.active_sketch,
            sketching_view: self.sketching_view,
            sketch_entry: self.sketch_entry.as_ref().filter(|entry| Some(entry.sketch) == self.active_sketch).cloned(),
            mode: self.mode.clone(),
            active_sheet_sketch: self.active_sheet_sketch.clone(),
            open_drawing: self.open_drawing,
            undo: self.undo.iter().map(Snapshot::clone_without_evaluated).collect(),
            pending_moves: self.pending_moves.clone(),
            exploded: self.exploded.clone(),
            pending_move_records: self.pending_move_records.clone(),
            pending_joint_bases: self.pending_joint_bases.clone(),
            last_capture_state: self.last_capture_state.clone(),
            visibility: self.visibility.clone(),
            bodies_hidden_together: self.bodies_hidden_together.clone(),
            redo: self.redo.iter().map(Snapshot::clone_without_evaluated).collect(),
            redo_watch: self.redo_watch.clone(),
            section: self.section_state(),
            internal,
            file: None,
            held,
            discards: Vec::new(),
            dry: false,
        });
        self.keep_last_checkpoints(|c| c.held == held && c.internal == internal);
        id
    }

    /// Drop the oldest of the checkpoints of one `kind` when there are more than are kept.
    fn keep_last_checkpoints(&mut self, kind: impl Fn(&Checkpoint) -> bool) {
        if self.checkpoints.iter().filter(|c| kind(c)).count() > MAX_CHECKPOINTS
            && let Some(pos) = self.checkpoints.iter().position(kind)
        {
            self.checkpoints.remove(pos);
        }
    }

    /// The checkpoints that can be gone back to, oldest first: the ordinary ones, and those a batch
    /// or a tool holds while it runs ([`Session::held_checkpoint`]). Not the other internal ones.
    pub fn checkpoints(&self) -> impl DoubleEndedIterator<Item = u64> + '_ {
        self.checkpoints.iter().filter(|c| !c.internal || c.held).map(|c| c.id)
    }

    /// Which list the checkpoints are in: each open design numbers its own, so a number says
    /// which checkpoint only together with this. The same as long as the checkpoints stay, also
    /// when another design takes this one's place ([`Session::replace_design`]).
    pub fn checkpoint_list(&self) -> u64 {
        self.checkpoint_list
    }

    /// The Form being edited and its revision, which [`Session::design_revision`] leaves out;
    /// going back to a checkpoint puts the Form back too.
    pub fn form_revision(&self) -> Option<(u64, u64)> {
        self.forms_prototype.as_ref().map(|form| form.source_revision())
    }

    /// Go back to checkpoint `id` as if nothing since had happened (the undo history too). It
    /// and later checkpoints are used up.
    pub fn restore_checkpoint(&mut self, id: u64) -> Result<()> {
        self.restore_checkpoint_with_form(id).map(|_| ())
    }

    /// Also tell the window whether to reattach the Form editor or discard its cached preview.
    pub(crate) fn restore_checkpoint_with_form(&mut self, id: u64) -> Result<bool> {
        self.restore_checkpoint_keeping(id, false)
    }

    /// [`Session::restore_checkpoint_with_form`]; with `keep`, checkpoint `id` and the later ones
    /// stay, so a caller can go to one alternative and then back to another (#27921).
    pub(crate) fn restore_checkpoint_keeping(&mut self, id: u64, keep: bool) -> Result<bool> {
        let missing = || {
            EngineError::Other(format!(
                "no checkpoint {id} (used up by restoring it or an earlier one, or by forgetting it, or dropped: only the last {MAX_CHECKPOINTS} are kept)"
            ))
        };
        let i = self.checkpoints.iter().position(|c| c.id == id).ok_or_else(missing)?;
        if self.checkpoints.get(i).is_some_and(|c| c.document_id != self.document_id) {
            self.remember_file_at_checkpoints();
        }
        let c = if keep {
            // A kept checkpoint with no Form of its own yet was taken with the editor as it is
            // now: it gets that one, before this restore puts another in its place.
            self.remember_form_at_checkpoints();
            self.checkpoints.iter_mut().skip(i).for_each(|c| c.discards.clear());
            self.checkpoints.get(i).cloned()
        } else {
            self.checkpoints.drain(i..).next()
        };
        let Some(c) = c else { return Err(missing()) };
        self.clear_deferred_edits();
        let before = Snapshot::of(self, "");
        let restored_form = c.form.is_some_and(|form| {
            let restored = form.is_some() || self.forms_prototype.is_some();
            self.forms_prototype = Arc::unwrap_or_clone(form);
            restored
        });
        self.doc_generation = self.doc_generation.wrapping_add(1);
        self.doc = c.doc;
        if self.document_id != c.document_id
            && let Some(file) = c.file
        {
            Arc::unwrap_or_clone(file).give_back(self);
        }
        self.document_id = c.document_id;
        self.design_revision = solidcraft_doc::ids::new_design_revision();
        // A row put on the design after the checkpoint is gone with it.
        self.config_baseline = None;
        self.study_model_baseline = None;
        self.row_models.clear();
        self.sketching_view = self.historical_sketch_owner(c.active_sketch, c.sketching_view);
        self.active_sketch = c.active_sketch.filter(|_| self.sketching_view.is_some());
        if self.active_sketch.is_none()
            && let Some(marker) = c.sketch_entry.as_ref().and_then(|entry| entry.restore_marker)
        {
            let marker = marker.filter(|position| *position < self.doc.features.len());
            if self.doc.marker != marker {
                self.doc_mut().marker = marker;
            }
        }
        self.sketch_entry = c.sketch_entry.filter(|entry| Some(entry.sketch) == self.active_sketch);
        self.mode = c.mode;
        self.active_sheet_sketch =
            c.active_sheet_sketch.filter(|entry| self.checked_sheet_sketch_owner(&self.view_context, Some(entry), &self.doc).is_ok());
        self.open_drawing = c.open_drawing;
        self.pending_moves = c.pending_moves;
        self.exploded = c.exploded;
        self.pending_move_records = c.pending_move_records;
        self.pending_joint_bases = c.pending_joint_bases;
        self.last_capture_state = c.last_capture_state;
        self.visibility = c.visibility;
        self.bodies_hidden_together = c.bodies_hidden_together;
        self.undo = c.undo;
        self.redo = c.redo;
        self.redo_watch = c.redo_watch;
        if self.section_state() != c.section {
            self.set_section_state(c.section);
        }
        self.clear_selection();
        self.prune_sheet_sketch_edit();
        // A sketch nobody edits now keeps no group open.
        cmd::close_unedited(self);
        // Inspection picks live outside `Checkpoint`, so remap them before refreshing the model.
        let before_state = self.model.state();
        let renames = before.doc.body_renames_to(&self.doc);
        self.remap_inspection_bodies(&before.doc, &before_state, &renames);
        if self.render_only_change(&before) {
            self.refresh_render(&before.doc);
        } else if self.visibility_only_change(&before) {
            self.refresh_display();
        } else if !Arc::ptr_eq(&self.doc, &before.doc)
            || self.active_sketch != before.active_sketch
            || self.pending_moves != before.pending_moves
            || self.pending_move_records != before.pending_move_records
            || self.pending_joint_bases != before.pending_joint_bases
        {
            self.refresh_as_designed();
        } else if restored_form {
            self.invalidate_view(self.revision);
        }
        self.follow_design_token();
        Ok(restored_form)
    }

    /// Forget checkpoint `id` without going back. Later checkpoints stay: a batch forgets the
    /// checkpoint it took before its first step, and one a step of it took outlives the batch.
    /// What was done since stands with that, unless an earlier checkpoint is still held: the recovery
    /// copies it discarded are deleted then. Returns what it says of those that are still there.
    pub fn drop_checkpoint(&mut self, id: u64) -> Vec<String> {
        let Some(i) = self.checkpoints.iter().position(|c| c.id == id) else { return Vec::new() };
        let dropped = self.checkpoints.remove(i);
        let mut discards = dropped.discards;
        if dropped.held {
            for later in self.checkpoints.iter_mut().skip(i).take_while(|c| !c.held) {
                discards.append(&mut later.discards);
            }
        }
        if dropped.dry {
            return Vec::new();
        }
        if self.checkpoints.iter().take(i).any(|c| c.held) {
            if let Some(before) = i.checked_sub(1).and_then(|before| self.checkpoints.get_mut(before)) {
                before.discards.append(&mut discards);
            }
            return Vec::new();
        }
        // (Its batch's checkpoint was pushed out: whether the batch stands is not known.)
        if !dropped.held {
            return Vec::new();
        }
        discards.iter().filter_map(recovery::Discard::run).collect()
    }

    /// The checkpoint `id` is a dry run's: its client puts the design back after it is dropped.
    pub fn dry_checkpoint(&mut self, id: u64) {
        if let Some(checkpoint) = self.checkpoints.iter_mut().find(|c| c.id == id) {
            checkpoint.dry = true;
        }
    }

    /// Delete a recovery copy. While a batch or a tool holds a checkpoint it is deleted only once
    /// that is dropped: going back would leave the work in it in no design and in no copy (#43621).
    /// The latest checkpoint keeps it, so going back to any before this forgets it. Whether it is
    /// deleted now.
    pub(crate) fn discard_recovery_copy(&mut self, copy: recovery::Discard) -> Result<bool> {
        if self.checkpoints.iter().any(|c| c.held)
            && let Some(last) = self.checkpoints.last_mut()
        {
            last.discards.push(copy);
            return Ok(false);
        }
        copy.remove().map(|()| true)
    }

    /// The file of this design, or of the design this scratch copy was taken from (read-only).
    /// `Session::path` stays `None` on a scratch copy so nothing run on it can write over that file.
    pub(crate) fn design_path(&self) -> Option<&str> {
        self.path.as_deref().or(self.source_path.as_deref())
    }

    /// This design opened as another of its own, with the model already evaluated: a sample shown
    /// in a tab from the one the start page keeps. Unlike a [`Session::scratch`], closing it stops
    /// its own work only, and work goes on in it when this session or another copy closes (#37271).
    pub fn opened_copy(&self) -> Session {
        Session {
            stop: Default::default(),
            is_copy: false,
            answers_import_checks: true,
            import_check_wait_limit: None,
            redo_watch: None,
            ids: solidcraft_doc::ids::IdSource::from_entropy(),
            uid: NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            checkpoint_list: NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            source_path: None,
            document_id: solidcraft_doc::ids::new_document_id(),
            scratch_visibility: None,
            scratch_doc: None,
            crash_compute: None,
            ..self.scratch()
        }
    }

    /// Puts back `aside`, the redo steps moved out while [`Self::accept_commands`] undid a plugin's
    /// own step: the step just undone is redone first, then those, as after an ordinary Undo.
    pub fn put_back_redo(&mut self, mut aside: Vec<Snapshot>) {
        aside.append(&mut self.redo);
        self.redo = aside;
    }

    /// A scratch copy of the session (same design and model, no history or log) to try
    /// commands on without touching this one. An active command can be named in a crash report.
    pub fn scratch(&self) -> Session {
        let mut redo_watch: RedoWatch = self.redo_watch.as_ref().map(|watch| watch.keys().map(|part| (*part, false)).collect()).unwrap_or_default();
        for step in &self.redo {
            redo_watch.entry(step.part).or_insert(false);
        }
        Session {
            stop: self.stop.clone(),
            is_copy: true,
            copied_at: if self.is_copy && self.undo.is_empty() && self.redo.is_empty() { self.copied_at } else { StepId::next() },
            parameter_edits: self.parameter_edits.clone(),
            stamp_as: None,
            forms_prototype: self.forms_prototype.clone(),
            background_checks: false,
            answers_import_checks: false,
            import_check_wait_limit: None,
            defer_edit_refresh: false,
            deferred_edits: Vec::new(),
            deferred_dirty: false,
            deferred_moves: false,
            doc: self.doc.clone(),
            model: self.model.clone(),
            undo: Vec::new(),
            redo: Vec::new(),
            redo_watch: Some(redo_watch),
            redefining: None,
            construct_only: false,
            keep_failed_features: self.keep_failed_features,
            active_sketch: self.active_sketch,
            sketching_view: self.sketching_view,
            view_context: self.view_context.clone(),
            sketch_finish_events: Default::default(),
            numbered_views: Vec::new(),
            sketch_finish_sequence: self.sketch_finish_sequence,
            sketch_finish_pending: self.sketch_finish_pending,
            leaves_evaluation: &[],
            sketch_by_person: self.sketch_by_person,
            edit_source_sketch: self.edit_source_sketch,
            prepared_edit_source: self.prepared_edit_source.clone(),
            edit_entry_depth: 0,
            editing: false,
            sheet_holds: self.sheet_holds.clone(),
            edit_start_sequence: 0,
            prepared_edit_intent: self.prepared_edit_intent.clone(),
            active_sheet_sketch: self.active_sheet_sketch.clone(),
            open_drawing: self.open_drawing,
            drawing_files: self.drawing_files.clone(),
            own_file_save: None,
            saved_to_another_file: false,
            save_extension: self.save_extension,
            model_focus: self.model_focus,
            sketch_entry: self.sketch_entry.clone(),
            mode: self.mode.clone(),
            feature_edit_sketch: self.feature_edit_sketch,
            selection: self.selection.clone(),
            selection_all_bodies: self.selection_all_bodies,
            path: None,
            source_path: self.path.clone().or_else(|| self.source_path.clone()),
            ids: self.ids.clone(),
            issued_ids: self.issued_ids,
            uid: self.uid,
            checkpoint_list: self.checkpoint_list,
            disk: self.disk,
            read_only: self.read_only,
            read_only_on_disk: self.read_only_on_disk,
            provenance_chain: self.provenance_chain.clone(),
            provenance: self.provenance.clone(),
            signing_allowed: false,
            screen_pictures: self.screen_pictures.clone(),
            user_named: self.user_named,
            open_preview: None,
            open_stale: None,
            recheck: self.recheck.clone(),
            rebuilds_taken: Vec::new(),
            kept_watch: self.kept_watch.clone(),
            provisional: self.provisional,
            saved: self.saved.clone(),
            log: Vec::new(),
            revision: self.revision,
            visibility_revision: self.visibility_revision,
            browser_stamp: self.browser_stamp,
            document_id: self.document_id.clone(),
            design_revision: self.design_revision.clone(),
            design_state: self.design_state.clone(),
            followed: self.followed.clone(),
            auto_project: self.auto_project,
            project_construction: self.project_construction,
            disabled_plugins: self.disabled_plugins.clone(),
            plugin_limits: self.plugin_limits,
            plugin_state: {
                let mut state = self.plugin_state.clone();
                state.link_reads = Default::default();
                state.link_read_source = state.link_changes.clone();
                state
            },
            generators_dir: self.generators_dir.clone(),
            plugin_forms_interactive: self.plugin_forms_interactive,
            libraries: std::sync::Arc::clone(&self.libraries),
            library_picks: std::sync::Arc::clone(&self.library_picks),
            param_check: self.param_check,
            declared_overlaps: self.declared_overlaps.clone(),
            easyprint_upload: self.easyprint_upload.clone(),
            keep_print_faces: self.keep_print_faces,
            keep_step_evaluations: self.keep_step_evaluations,
            appearance_library: self.appearance_library.clone(),
            linked_bodies: self.linked_bodies,
            live_links: None,
            live_drag: false,
            active_component: self.active_component,
            active_occurrence_path: self.active_occurrence_path.clone(),
            pending_moves: self.pending_moves.clone(),
            pending_move_records: self.pending_move_records.clone(),
            pending_joint_bases: self.pending_joint_bases.clone(),
            last_capture_state: self.last_capture_state.clone(),
            exploded: self.exploded.clone(),
            exploded_view: self.exploded_view,
            // A copy solves and shows its own design, not the poses this one only shows.
            pending_poses: None,
            config_baseline: self.config_baseline.clone(),
            study_model_baseline: None,
            row_models: self.row_models.clone(),
            row_failures: self.row_failures.clone(),
            row_checks: self.row_checks.clone(),
            kept_sketches: self.kept_sketches.clone(),
            drag_preview: None,
            play_preview: None,
            world_cache: std::sync::Mutex::new(self.world_cache.lock().ok().and_then(|cache| cache.clone())),
            weld_beads: self.weld_beads.clone(),
            weld_on_held: None,
            overhang_plate: Default::default(),
            late_ties: self.late_ties.of_copy(),
            joints_settled: self.joints_settled.clone(),
            stood: self.stood.clone(),
            cam_tables_settled: self.cam_tables_settled.clone(),
            joint_issues: self.joint_issues.clone(),
            joint_param_cycle: None,
            joint_value_hold: self.joint_value_hold.clone(),
            joint_unsettled_now: self.joint_unsettled_now,
            joint_unsettled_start: self.joint_unsettled_start,
            joint_cycle_refused: false,
            joint_release_refused: false,
            joint_hold_pushed: false,
            joint_hold_superseded: Vec::new(),
            joint_issues_known: self.joint_issues_known,
            hold_after_body_move: self.hold_after_body_move.clone(),
            // Read again by the copy: handing it these references measured more peak memory on a
            // large design (the rover, evaluated ahead) for no change in what it pins.
            made_bodies: MadeBodies::new(),
            copies_made: self.copies_made.clone(),
            piece_axes_asked: Default::default(),
            split_picks_asked: self.split_picks_asked.clone(),
            names_pinned: None,
            names_in_file: None,
            noted_patterns: self.noted_patterns.clone(),
            occurrence_visibility_cache: Default::default(),
            opacity_cache: Default::default(),
            opacity_base: self.visibility.opacity.clone(),
            disabled_cache: Default::default(),
            swap_memory: None,
            bodies_hidden_together: Default::default(),
            design_hidden_cache: Default::default(),
            visibility_index_cache: Default::default(),
            consumed_sketches_cache: Default::default(),
            hardware_holes_cache: Default::default(),
            removed_later_cache: Default::default(),
            occurrence_bodies_cache: Default::default(),
            placement_index_cache: Default::default(),
            dirty_cache: Default::default(),
            clearance_cache: self.clearance_cache.clone(),
            cut_faces: self.cut_faces.clone(),
            interference_cache: self.interference_cache.clone(),
            mesh_checks: self.mesh_checks.clone(),
            measured_cache: self.measured_cache.clone(),
            body_renames: self.body_renames.clone(),
            body_name_change: self.body_name_change.clone(),
            contact_meshes: self.contact_meshes.clone(),
            contact_clear: self.contact_clear.clone(),
            doc_generation: self.doc_generation,
            carried_layout: None,
            history_traversals: self.history_traversals,
            clipboard: self.clipboard.clone(),
            copied_profiles: self.copied_profiles.clone(),
            clipboard_ups: self.clipboard_ups.clone(),
            clipboard_picks: self.clipboard_picks.clone(),
            clipboard_splits: self.clipboard_splits.clone(),
            clipboard_names: self.clipboard_names.clone(),
            clipboard_splits_own: self.clipboard_splits_own.clone(),
            clipboard_doc: self.clipboard_doc.clone(),
            sketch_clipboard: self.sketch_clipboard.clone(),
            appearance_clipboard: self.appearance_clipboard.clone(),
            foreign_copy: self.foreign_copy.clone(),
            section: Vec::new(),
            section_hidden: Vec::new(),
            section_folder: None,
            section_slices: Default::default(),
            section_sources: Default::default(),
            section_hatch: true,
            colored_components: None,
            surface_types: false,
            analysis: None,
            continuity: Vec::new(),
            isocurves: Vec::new(),
            control_nets: Vec::new(),
            comb: None,
            thickness: Default::default(),
            thickness_kept_count: Default::default(),
            thickness_request: 0,
            thickness_limits: [None, None, None],
            status_order: Vec::new(),
            status_activation: Vec::new(),
            single_surface_analysis: self.single_surface_analysis,
            latest_analysis: None,
            checkpoints: Vec::new(),
            next_checkpoint: 1,
            replacements: 0,
            visibility: self.visibility.clone(),
            camera: self.camera,
            view_up_axis: self.view_up_axis,
            render_camera: self.render_camera,
            render_viewport: self.render_viewport.clone(),
            render_jobs: self.render_jobs.scratch(),
            // The open drawing's lines are the sheet page's: a copy for an export takes them
            // (`scratch_as_shown`), the many others never read them.
            drawing_scenes: Default::default(),
            saved_visibility: self.saved_visibility.clone(),
            scratch_visibility: Some(Box::new(self.visibility.clone())),
            scratch_doc: Some(self.doc.clone()),
            dimension_values: self.dimension_values.clone(),
            opened_import: self.opened_import.clone(),
            evaluations: 0,
            #[cfg(test)]
            body_name_passes: 0,
            refreshed_doc: None,
            motion_traces: self.motion_traces.clone(),
            last_link_stamps: Default::default(),
            command_check: self.command_check.clone(),
            crash_journal: false,
            crash_compute: self.crash_copy_enabled().then(crash::Compute::default),
            #[cfg(feature = "usage-stats")]
            count_usage: false,
        }
    }

    /// The active render camera: a pending viewport request (`camera`) if set, otherwise the last
    /// explicit render camera (`render_camera`) retained after the viewport consumed it.
    pub fn effective_render_camera(&self) -> Option<solidcraft_viewport::Camera> {
        self.camera.or(self.render_camera)
    }

    fn crash_copy_enabled(&self) -> bool {
        self.crash_journal || self.crash_compute.is_some()
    }

    /// A blank session for work such as opening a file beside the window.
    /// It records active commands for crash diagnosis and has no recovery history of its own.
    pub fn fresh_for_background_work(&self) -> Session {
        Session { crash_compute: self.crash_copy_enabled().then(crash::Compute::fresh), ..Default::default() }
    }

    /// End the copy's crash trace before its design is adopted into an app tab.
    pub fn finish_background_work(mut self) -> Self {
        self.crash_compute = None;
        self
    }

    /// Run a copy's command including any work its caller performs before or after executing it.
    /// If this operation dies, the crash report can name the active command.
    pub fn run_copy_command<T, E>(
        &mut self,
        id: &str,
        params: &Value,
        run: impl FnOnce(&mut Self) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        let active = crash::compute_begin(self, id, params);
        let result = run(self);
        if let Some(active) = active {
            crash::compute_done(self, active, result.is_ok());
        }
        result
    }

    /// [`Session::scratch`] for a motion trace that may be wanted no more before its end: once
    /// `stop` is stopped it ends at its next sample. Between samples, so no kernel call is cut
    /// short while it fills a cache the design shares.
    pub fn scratch_until(&self, stop: solidcraft_kernel::Stop) -> Session {
        Session { stop, ..self.scratch() }
    }

    /// [`Session::scratch`], showing the drawing open as this session does: a deferred drawing held
    /// since its last update keeps its views' last lines. The copy a sheet export runs on beside the
    /// window.
    pub fn scratch_as_shown(&self) -> Session {
        Session { drawing_scenes: self.drawing_scenes.shown_copy(self.open_drawing), ..self.scratch() }
    }

    /// Keeps the views a [`Session::scratch_as_shown`] copy drew while it read the drawing open beside
    /// the window, so what didn't change isn't drawn again. Nothing once this session has moved on.
    pub fn take_drawing_read(&mut self, read: Session) {
        drawing_scene::take_read(self, read);
    }

    /// Whether the drawing open is deferred and the model has moved on from its last update.
    pub fn drawing_is_held(&self) -> bool {
        self.drawing("drawing.check").is_ok_and(|d| drawing_scene::held(self, d))
    }

    /// [`Session::scratch`] to draw a picture of the view from, with what the view shows that a
    /// scratch copy leaves out: the poses and the joint drag a preview shows, the surface analysis
    /// and its curves (with the Thickness measurements already kept, which the window's thread
    /// only reads), Surface Types, the components' colours and whether a cut face is hatched.
    /// The section planes are not copied: a picture passes the cut it shows.
    pub fn drawn_copy(&self) -> Session {
        let mut copy = self.scratch();
        copy.pending_poses.clone_from(&self.pending_poses);
        copy.drag_preview.clone_from(&self.drag_preview);
        copy.play_preview.clone_from(&self.play_preview);
        copy.analysis = self.analysis;
        let kept = self.thickness.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        copy.thickness = Arc::new(std::sync::Mutex::new(kept));
        copy.thickness_request = self.thickness_request;
        copy.thickness_limits.clone_from(&self.thickness_limits);
        copy.section_hatch = self.section_hatch;
        copy.isocurves.clone_from(&self.isocurves);
        copy.surface_types = self.surface_types;
        copy.colored_components = self.colored_components;
        copy
    }

    /// [`Session::scratch`], with the open drawing's views as its page last drew them, those it would draw
    /// so now ([`drawing_scene::preview_cache`]): the copy a dimension's or a note's preview is worked out on,
    /// so it is laid out from its view's lines and keeps off the other views as its sheet will, with no view
    /// measured or drawn again, nor what the design hides worked out again for them.
    pub(crate) fn scratch_for_preview(&self) -> Session {
        let drawing_scenes = drawing_scene::preview_cache(self);
        let hidden = self.design_hidden_cache.lock().ok().and_then(|hidden| hidden.clone());
        Session { drawing_scenes, design_hidden_cache: std::sync::Mutex::new(hidden), ..self.scratch() }
    }

    /// Lightweight scratch copy for `component.links` inspection off the UI thread: shares `doc`
    /// by `Arc`, preserves `path` and plugin/command-check state read by `list_links`, and leaves
    /// `model`, `row_models`, `world_cache`, and other evaluated/view state empty.
    pub fn scratch_for_links(&self) -> Session {
        Session {
            stop: self.stop.clone(),
            weld_beads: Default::default(),
            weld_on_held: None,
            is_copy: true,
            copied_at: StepId::next(),
            parameter_edits: Default::default(),
            stamp_as: None,
            forms_prototype: None,
            background_checks: false,
            answers_import_checks: false,
            import_check_wait_limit: None,
            defer_edit_refresh: false,
            deferred_edits: Vec::new(),
            deferred_dirty: false,
            deferred_moves: false,
            doc: Arc::clone(&self.doc),
            model: Model::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            redo_watch: None,
            redefining: None,
            construct_only: false,
            keep_failed_features: false,
            active_sketch: None,
            sketching_view: None,
            view_context: ViewContext::default(),
            sketch_finish_events: Default::default(),
            numbered_views: Vec::new(),
            sketch_finish_sequence: 0,
            sketch_finish_pending: false,
            leaves_evaluation: &[],
            sketch_by_person: None,
            edit_source_sketch: None,
            prepared_edit_source: None,
            edit_entry_depth: 0,
            editing: false,
            sheet_holds: Default::default(),
            edit_start_sequence: 0,
            prepared_edit_intent: None,
            active_sheet_sketch: None,
            open_drawing: None,
            drawing_files: std::collections::BTreeMap::new(),
            own_file_save: None,
            saved_to_another_file: false,
            save_extension: None,
            model_focus: false,
            sketch_entry: None,
            mode: None,
            feature_edit_sketch: None,
            selection: Vec::new(),
            selection_all_bodies: false,
            path: self.path.clone(),
            source_path: self.path.clone().or_else(|| self.source_path.clone()),
            ids: self.ids.clone(),
            issued_ids: self.issued_ids,
            uid: self.uid,
            checkpoint_list: self.checkpoint_list,
            disk: None,
            read_only: self.read_only,
            read_only_on_disk: self.read_only_on_disk,
            provenance_chain: None,
            provenance: None,
            signing_allowed: false,
            screen_pictures: Arc::default(),
            user_named: self.user_named,
            open_preview: None,
            open_stale: None,
            recheck: None,
            rebuilds_taken: Vec::new(),
            kept_watch: Default::default(),
            provisional: self.provisional,
            saved: Arc::clone(&self.doc),
            log: Vec::new(),
            revision: self.revision,
            visibility_revision: self.visibility_revision,
            browser_stamp: self.browser_stamp,
            document_id: self.document_id.clone(),
            design_revision: self.design_revision.clone(),
            design_state: self.design_state.clone(),
            followed: None,
            auto_project: self.auto_project,
            project_construction: self.project_construction,
            disabled_plugins: self.disabled_plugins.clone(),
            plugin_limits: self.plugin_limits,
            plugin_state: {
                let mut state = self.plugin_state.clone();
                state.link_reads = Default::default();
                state.link_read_source = state.link_changes.clone();
                state
            },
            generators_dir: self.generators_dir.clone(),
            plugin_forms_interactive: self.plugin_forms_interactive,
            libraries: std::sync::Arc::clone(&self.libraries),
            library_picks: std::sync::Arc::clone(&self.library_picks),
            param_check: self.param_check,
            declared_overlaps: self.declared_overlaps.clone(),
            easyprint_upload: None,
            keep_print_faces: self.keep_print_faces,
            keep_step_evaluations: self.keep_step_evaluations,
            appearance_library: None,
            linked_bodies: self.linked_bodies,
            live_links: None,
            live_drag: false,
            active_component: 0,
            active_occurrence_path: None,
            pending_moves: Default::default(),
            pending_move_records: Vec::new(),
            pending_joint_bases: Default::default(),
            last_capture_state: None,
            exploded: Default::default(),
            exploded_view: None,
            pending_poses: None,
            config_baseline: None,
            study_model_baseline: None,
            row_models: Vec::new(),
            row_failures: std::collections::BTreeMap::new(),
            row_checks: std::collections::BTreeMap::new(),
            kept_sketches: Vec::new(),
            drag_preview: None,
            play_preview: None,
            world_cache: Default::default(),
            late_ties: Default::default(),
            overhang_plate: Default::default(),
            joints_settled: None,
            stood: None,
            cam_tables_settled: None,
            joint_issues: Default::default(),
            joint_param_cycle: None,
            joint_value_hold: None,
            joint_unsettled_now: false,
            joint_unsettled_start: false,
            joint_cycle_refused: false,
            joint_release_refused: false,
            joint_hold_pushed: false,
            joint_hold_superseded: Vec::new(),
            joint_issues_known: false,
            hold_after_body_move: std::collections::BTreeSet::new(),
            copies_made: Default::default(),
            made_bodies: MadeBodies::new(),
            piece_axes_asked: Default::default(),
            split_picks_asked: Default::default(),
            names_pinned: None,
            names_in_file: None,
            noted_patterns: Default::default(),
            occurrence_visibility_cache: Default::default(),
            opacity_cache: Default::default(),
            opacity_base: Default::default(),
            disabled_cache: Default::default(),
            swap_memory: None,
            bodies_hidden_together: Default::default(),
            design_hidden_cache: Default::default(),
            visibility_index_cache: Default::default(),
            consumed_sketches_cache: Default::default(),
            hardware_holes_cache: Default::default(),
            removed_later_cache: Default::default(),
            occurrence_bodies_cache: Default::default(),
            placement_index_cache: Default::default(),
            dirty_cache: Default::default(),
            clearance_cache: Default::default(),
            cut_faces: Default::default(),
            interference_cache: Default::default(),
            mesh_checks: Default::default(),
            measured_cache: Default::default(),
            body_renames: Vec::new(),
            body_name_change: None,
            contact_meshes: Default::default(),
            contact_clear: Default::default(),
            doc_generation: self.doc_generation,
            carried_layout: None,
            history_traversals: self.history_traversals,
            clipboard: Vec::new(),
            copied_profiles: Default::default(),
            clipboard_ups: Default::default(),
            clipboard_picks: Default::default(),
            clipboard_splits: Default::default(),
            clipboard_names: Default::default(),
            clipboard_splits_own: Default::default(),
            clipboard_doc: None,
            sketch_clipboard: None,
            appearance_clipboard: None,
            foreign_copy: None,
            section: Vec::new(),
            section_hidden: Vec::new(),
            section_folder: None,
            section_slices: Default::default(),
            section_sources: Default::default(),
            section_hatch: true,
            colored_components: None,
            surface_types: false,
            analysis: None,
            continuity: Vec::new(),
            isocurves: Vec::new(),
            control_nets: Vec::new(),
            comb: None,
            thickness: Default::default(),
            thickness_kept_count: Default::default(),
            thickness_request: 0,
            thickness_limits: [None, None, None],
            status_order: Vec::new(),
            status_activation: Vec::new(),
            single_surface_analysis: true,
            latest_analysis: None,
            checkpoints: Vec::new(),
            next_checkpoint: 1,
            replacements: 0,
            visibility: Default::default(),
            camera: None,
            view_up_axis: Default::default(),
            render_camera: None,
            render_viewport: None,
            render_jobs: Default::default(),
            drawing_scenes: Default::default(),
            saved_visibility: Default::default(),
            scratch_visibility: None,
            scratch_doc: None,
            dimension_values: Default::default(),
            opened_import: None,
            evaluations: 0,
            #[cfg(test)]
            body_name_passes: 0,
            refreshed_doc: None,
            motion_traces: Default::default(),
            last_link_stamps: Default::default(),
            command_check: self.command_check.clone(),
            crash_journal: false,
            crash_compute: self.crash_copy_enabled().then(crash::Compute::default),
            #[cfg(feature = "usage-stats")]
            count_usage: false,
        }
    }

    /// File stamps captured by the most recent `component.links` execution on this session.
    pub fn last_link_stamps(&self) -> &std::collections::BTreeMap<u64, Option<(std::time::SystemTime, u64)>> {
        &self.last_link_stamps
    }

    /// Evaluate a feature dialog's complete transaction, including the dependent timeline.
    /// `marker` restores an editor's original marker before recording its undo snapshot.
    /// The source remains untouched, including its history and recovery journal.
    pub fn compute_commands(self, commands: &[(String, Value)], marker: Option<Option<usize>>) -> Result<ComputedCommands> {
        self.compute_commands_inner(commands, marker, None, None)
    }

    /// Start an edit from its pinned original model, so restoring the original marker cannot
    /// recompute the obsolete suffix even when previews have evicted its evaluation cache.
    ///
    /// The design's parameters may have changed while the editor was open: one added for the edit
    /// the user is making (#9223), or one given another value (#38464). The edit is then computed
    /// on the design with its parameters as they are now. The commands still say what the edited
    /// feature gets: its own input changed in the parameters list takes the value the editor
    /// shows. Every other change leaves the editor stale, and the edit is refused.
    pub fn compute_editor_commands(self, commands: &[(String, Value)], source: &Session, original: Session) -> Result<ComputedCommands> {
        let unchanged = self.same_document_context(source);
        if !unchanged && !self.same_editor_context_with_changed_parameters(source) {
            return Err(EngineError::Other("the design changed while the feature editor was open".into()));
        }
        let mut expected = (*original.doc).clone();
        // The temporary rollback is another revision of the same model inputs.
        expected.marker = source.doc.marker;
        // The id counter is no model input: opening the editor right after an undo raises it
        // past the ids the session gave out (#28014).
        expected.next_id = source.doc.next_id;
        // Rolling the marker solves the joints again and stores where that puts each occurrence...
        if expected.occurrences.len() == source.doc.occurrences.len() {
            for e in &mut expected.occurrences {
                if let Some(s) = source.doc.occurrences.iter().find(|s| s.id == e.id) {
                    e.transform = s.transform;
                    e.base_transform = s.base_transform;
                    e.expressed_moves.clone_from(&s.expressed_moves);
                }
            }
        }
        // ...and stores the solved degrees of freedom, offsets, and angles of matching joints...
        if expected.assembly.joints.len() == source.doc.assembly.joints.len() {
            for e in &mut expected.assembly.joints {
                if let Some(s) = source.doc.assembly.joints.iter().find(|s| s.id == e.id) {
                    e.values.clone_from(&s.values);
                    e.captured.clone_from(&s.captured);
                    e.exprs.values.clone_from(&s.exprs.values);
                    e.base_values.clone_from(&s.base_values);
                    e.base_exprs.clone_from(&s.base_exprs);
                    e.offset = s.offset;
                    e.angle = s.angle;
                }
            }
        }
        // ...and works out each coupled joint's ratio and lift from the faces at that marker.
        if expected.assembly.links.len() == source.doc.assembly.links.len() {
            for e in &mut expected.assembly.links {
                if let Some(s) = source.doc.assembly.links.iter().find(|s| (s.a, s.ia, s.b, s.ib) == (e.a, e.ia, e.b, e.ib)) {
                    e.ratio = s.ratio;
                    e.lift.clone_from(&s.lift);
                }
            }
        }
        // ...and notes the pieces of a joined Pattern it takes past the marker (#40123).
        if expected.features.len() == source.doc.features.len() {
            for (i, s) in source.doc.features.iter().enumerate() {
                if expected.features.get(i).is_some_and(|e| e.id == s.id && e.inactive_pattern_pieces != s.inactive_pattern_pieces)
                    && let Some(e) = expected.features.get_mut(i)
                {
                    e.inactive_pattern_pieces.clone_from(&s.inactive_pattern_pieces);
                }
            }
        }
        // ...and, in an older design, marks the features that name their bodies by pick from then on
        // ([`Self::to_mark_names`]). The commands run here mark them again.
        for (e, s) in expected.features.iter_mut().zip(&source.doc.features) {
            e.names_by_pick |= s.names_by_pick && e.id == s.id;
            if e.id == s.id && e.pieces_by_face.is_empty() {
                e.pieces_by_face.clone_from(&s.pieces_by_face);
            }
        }
        if expected != *source.doc {
            return Err(EngineError::Other("the original editor model does not match its source design".into()));
        }
        let base = if unchanged {
            None
        } else {
            let stop = self.stop.clone();
            Some(stop.within(|| self.with_changed_parameters(source, original.scratch()))?)
        };
        let mut computed = self.compute_commands_inner(commands, Some(original.doc.marker), Some(original), base)?;
        // A step the user made before the editor opened can hold another document with the same
        // content, so the editor's own steps are told by when they were taken (#9223).
        computed.editor_rollback = Some((source.doc.clone(), source.copied_at));
        Ok(computed)
    }

    fn compute_commands_inner(
        self,
        commands: &[(String, Value)],
        marker: Option<Option<usize>>,
        original: Option<Session>,
        base: Option<Session>,
    ) -> Result<ComputedCommands> {
        let stop = self.stop.clone();
        stop.within(|| self.compute_commands_under(commands, marker, original, base))
    }

    fn compute_commands_under(
        mut self,
        commands: &[(String, Value)],
        marker: Option<Option<usize>>,
        original: Option<Session>,
        base: Option<Session>,
    ) -> Result<ComputedCommands> {
        let editor_original = original.as_ref().map(|session| session.doc.clone());
        let mut computed = self.scratch();
        // Preserve an explicit path placed on the scratch source (e.g. off-thread
        // `component.break_link` resolving relative links against the owning design's folder).
        // Normal scratch callers leave `self.path` as `None`.
        computed.path.clone_from(&self.path);
        computed.plugin_state.defer_user_settings();
        computed.plugin_state.defer_own_undo = true;
        computed.plugin_state.pending_own_undo = None;
        // UI consent travels to the worker invocation, never to the source identity that is
        // compared with the live session when accepting its result.
        self.plugin_state.user.dialog_folders = None;
        let mut steps = Vec::new();
        if let Some(marker) = marker {
            let before = computed.doc.clone();
            let params = marker.map(|position| serde_json::json!({"position":position})).unwrap_or_else(|| serde_json::json!({}));
            let reply = if let Some(original) = original {
                // The editor's own model, or the design as it is now when its parameters changed
                // while the editor was open (#9223, #38464).
                let base = base.unwrap_or(original);
                computed.doc = base.doc;
                // What this session was offered (a preview's build, the window's Join) is
                // offered to the editor's model too.
                let offered = std::mem::replace(&mut computed.model, base.model);
                computed.model.prime_as(&offered);
                computed.world_cache = base.world_cache;
                computed.pending_joint_bases = base.pending_joint_bases;
                computed.last_capture_state = base.last_capture_state;
                serde_json::json!({"marker":marker.unwrap_or(computed.doc.features.len()),"features":computed.doc.features.len()})
            } else {
                let undo = std::mem::take(&mut computed.undo);
                let redo = std::mem::take(&mut computed.redo);
                let selection = computed.selection.clone();
                let all_bodies = computed.selection_all_bodies;
                let reply = computed.execute("timeline.roll_to", &params)?;
                computed.undo = undo;
                computed.redo = redo;
                computed.selection = selection;
                computed.selection_all_bodies = all_bodies;
                reply
            };
            let changed = !Arc::ptr_eq(&before, &computed.doc);
            steps.push(ComputedCommand {
                id: "timeline.roll_to".into(),
                runs: vec![(params.clone(), changed)],
                params,
                before,
                after: computed.doc.clone(),
                changed,
                reply,
            });
        }
        let start = Snapshot::of(&computed, "");
        for (id, params) in commands {
            steps.push(ComputedCommand::run(&mut computed, id, params)?);
        }
        // What the source was primed with stays out of the session that is adopted (#6901).
        computed.unprime();
        Ok(ComputedCommands { source: self, computed, steps, editor_original, start, editor_rollback: None, step_undo: None })
    }

    /// Whether this session is free of interactive/window-only state that a scratch copy cannot
    /// replicate when adopting off-thread computed batches (`active_sketch`, live previews, active
    /// section analysis, etc.).
    pub fn takes_computed_context(&self) -> bool {
        self.active_sketch.is_none()
            && self.forms_prototype.is_none()
            && self.open_drawing.is_none()
            && self.active_sheet_sketch.is_none()
            && self.mode.is_none()
            && !self.provisional
            && self.recheck.is_none()
            && self.command_check.is_none()
            && self.pending_poses.is_none()
            && self.drag_preview.is_none()
            && self.play_preview.is_none()
            && self.study_model_baseline.is_none()
            && self.live_links.is_none()
            && !self.live_drag
            && !self.defer_edit_refresh
            && self.deferred_edits.is_empty()
            && !self.model.checking_features()
            && !self.model.has_pending_import_checks()
            && self.doc.assembly.traces.is_empty()
            && self.thickness_limits.iter().all(Option::is_none)
            && self.section.is_empty()
            && self.section_hidden.is_empty()
            && self.section_slices.is_empty()
            && self.section_sources.is_empty()
    }

    /// Evaluate a multi-step `engine.batch` payload (`commands`) on a scratch copy, returning both
    /// the completed prefix in `prepared` and any first failing step so callers can adopt the
    /// result (or reply after rollback) without re-evaluating on the window thread.
    pub fn compute_batch(
        mut self,
        steps: &[Value],
        coalesce: bool,
        timed: bool,
        profile: bool,
        progress: &std::sync::atomic::AtomicUsize,
    ) -> ComputedBatch {
        let stop = self.stop.clone();
        let failing_before = batch_failing::Before::read(&self);
        stop.within(|| {
            let mut computed = self.scratch();
            computed.path.clone_from(&self.path);
            computed.plugin_state.defer_user_settings();
            self.plugin_state.user.dialog_folders = None;
            let start = Snapshot::of(&computed, "");
            let clock = timing::Clock::start();
            let mut state = (computed, Vec::with_capacity(steps.len()), Vec::with_capacity(steps.len()), Vec::new(), 0usize);

            let failed = batch_params::run_planned(
                &mut state,
                steps,
                coalesce,
                |_, idx| progress.store(idx + 1, std::sync::atomic::Ordering::Relaxed),
                |(computed, _, _, timings, _), indices, changes| {
                    let combined = batch_params::combined_params(changes);
                    let (r, took) = timing::time(profile, || ComputedCommand::run(computed, "parameters.change", &combined));
                    match r {
                        Ok(step) => {
                            if timed {
                                timings.push(took.to_json(indices.first().copied().unwrap_or(0), "parameters.change"));
                            }
                            Ok(step)
                        }
                        Err(_) => Err(()),
                    }
                },
                |(_, prepared_steps, results, _, completed), indices, step| {
                    let reply = step.reply.clone();
                    prepared_steps.push(step);
                    results.extend(batch_params::step_results(steps, indices, &reply));
                    *completed += indices.len();
                },
                |(computed, _, _, timings, _), i, cmd_raw, step| {
                    let (r, took) = timing::time(profile, || match cmd_raw {
                        Some(raw) => {
                            let id = find_command(raw).map_or(raw, |spec| spec.id);
                            let params = step_params(step).map_err(|e| e.to_string())?;
                            let params = if params.is_null() { serde_json::json!({}) } else { params };
                            ComputedCommand::run(computed, id, &params).map_err(|e| e.to_string())
                        }
                        None => Err("missing `command`".to_string()),
                    });
                    if timed {
                        timings.push(took.to_json(i, cmd_raw.unwrap_or_default()));
                    }
                    r
                },
                |(_, prepared_steps, results, _, completed), _, done_step| {
                    results.push(done_step.reply.clone());
                    prepared_steps.push(done_step);
                    *completed += 1;
                },
            );

            let (mut computed, prepared_steps, results, timings, completed) = state;
            computed.unprime();
            let total_ms = clock.ms();
            ComputedBatch {
                prepared: ComputedCommands {
                    source: self,
                    computed,
                    steps: prepared_steps,
                    editor_original: None,
                    start,
                    editor_rollback: None,
                    step_undo: None,
                },
                failing_before,
                results,
                timings,
                total_ms,
                completed,
                failed,
            }
        })
    }

    /// Adopt evaluated commands only if their document and authoring context are still current.
    /// No model evaluation occurs here. Rejected or cancelled work never enters the journal.
    pub fn accept_commands(&mut self, mut prepared: ComputedCommands) -> Result<Vec<(String, Value)>> {
        self.checked_sketch_owner(prepared.computed.active_sketch, prepared.computed.sketching_view)?;
        self.checked_sheet_sketch_owner(&self.view_context, prepared.computed.active_sheet_sketch.as_deref(), &prepared.computed.doc)?;
        // A plugin is evaluated only once on its worker. Recheck its precondition while
        // holding the live transaction, before accepting any of its computed steps.
        if !prepared.is_current(self) {
            for step in &prepared.steps {
                if (step.id.eq_ignore_ascii_case("plugin.run")
                    || step.id.split_once('.').is_some_and(|(package, _)| prepared.source.plugin_state.packages.contains_key(package)))
                    && let Some(expected) = step.params.get("expected_design").filter(|expected| !expected.is_null())
                {
                    let expected: craft_plugin::DesignToken =
                        serde_json::from_value(expected.clone()).map_err(|error| params::bad(&step.id, error.to_string()))?;
                    let actual = self.design_token();
                    if expected != actual {
                        return Err(craft_plugin::HostError::StaleRevision { expected, actual }.into());
                    }
                }
            }
            return Err(EngineError::Other("the design changed while the feature was computing".into()));
        }
        // A drag's frames held the named joint values on the copy: what reads them is built there
        // now. When that is refused nothing of the copy is taken.
        if self.joint_value_hold.is_none() && prepared.computed.joint_value_hold.is_some() {
            prepared.computed.end_joint_value_hold()?;
            if let Some(last) = prepared.steps.last_mut() {
                last.after = prepared.computed.doc.clone();
            }
        }
        if let Some(plugin) = prepared.computed.plugin_state.pending_own_undo.take() {
            if prepared.steps.len() != 1 || prepared.steps.iter().any(|step| step.changed) {
                return Err(plugin::undo_refused("Undo own step must run without other edits."));
            }
            // The settings and panels of the run go with its undo: both, or neither if it is refused.
            plugin::check_own_undo(self, &plugin)?;
            if !self.plugin_state.user.defer_user_settings {
                prepared.computed.plugin_state.publish_user_settings()?;
            }
            plugin::undo_own(self, &plugin)?;
            self.plugin_state.user.pending_user_settings = std::mem::take(&mut prepared.computed.plugin_state.user.pending_user_settings);
            if prepared.computed.plugin_state.panels != prepared.source.plugin_state.panels {
                self.plugin_state.panels.clone_from(&prepared.computed.plugin_state.panels);
            }
            return Ok(prepared.steps.into_iter().map(|step| (step.id, step.reply)).collect());
        }
        if !self.plugin_state.user.defer_user_settings {
            prepared.computed.plugin_state.publish_user_settings()?;
        }
        if let (Some(original), Some((rollback, opened))) = (&prepared.editor_original, &prepared.editor_rollback) {
            self.restore_editor_history(rollback, *opened, original);
        }
        // Visibility may have changed while the worker ran. Undoing its first command must
        // restore that current view, including sketches, folders and joint glyphs.
        let shown = &prepared.source.visibility;
        for (n, before) in prepared.computed.undo.iter_mut().enumerate() {
            if n == 0 || before.visibility == *shown {
                before.visibility.clone_from(&self.visibility);
            } else {
                rebase_view(&mut before.visibility, &self.visibility, shown);
            }
        }
        for step in &prepared.steps {
            // Every command folded into the step, in order, as a replay runs them: the first from
            // the design the step began on, the others each from where the one before left it.
            let mut before = &step.before;
            for (params, changed) in &step.runs {
                crash::accepted_command(self, before, &step.after, &step.id, params, *changed);
                before = &step.after;
            }
            // Computed off the window thread on a scratch copy, which counts nothing: each command
            // that changed the design is the person's operation here, with the time it took.
            #[cfg(feature = "usage-stats")]
            if self.count_usage
                && step.changed
                && let Some(spec) = find_command(&step.id)
            {
                usage::note(usage::Bucket::Operations, spec.id);
                if let Some(ms) = step.reply.get("ms").and_then(Value::as_f64) {
                    usage::note_compute(spec.id, ms);
                }
            }
        }
        // A model worker that did not update panels must keep newer view state on
        // the window (including data merged into a frame or a panel the user closed).
        if prepared.computed.plugin_state.panels != prepared.source.plugin_state.panels {
            self.plugin_state.panels.clone_from(&prepared.computed.plugin_state.panels);
        }
        // Timers may have come due or gone with their panel meanwhile, so only what these commands
        // changed is applied to the live list.
        if prepared.computed.plugin_state.timers != prepared.source.plugin_state.timers {
            plugin::merge_panel_timers(&mut self.plugin_state.timers, &prepared.source.plugin_state.timers, &prepared.computed.plugin_state.timers);
            plugin::prune_panel_timers(self);
        }
        // Disk checks and no-op source reads may finish after a newer live observation.
        // Merge only entries whose source observation is still current in the live session.
        let observations: Vec<_> = prepared
            .computed
            .plugin_state
            .link_changes
            .values()
            .filter(|change| {
                let source = prepared.source.plugin_state.link_changes.get(&change.component);
                source != Some(*change) && self.plugin_state.link_changes.get(&change.component) == source
            })
            .cloned()
            .collect();
        // Show Only This Form is a view choice outside the compared source: one made while the
        // worker ran stays, in the Form and in its replies, unless the commands set it themselves.
        if let (Some(live), Some(source), Some(computed)) =
            (&self.forms_prototype, &prepared.source.forms_prototype, &mut prepared.computed.forms_prototype)
            && computed.isolated == source.isolated
            && computed.isolated != live.isolated
        {
            computed.isolated = live.isolated;
            for step in prepared.steps.iter_mut().filter(|step| step.id.get(..5).is_some_and(|area| area.eq_ignore_ascii_case("form."))) {
                if let Some(reply) = step.reply.get_mut("isolated").filter(|reply| reply.is_boolean()) {
                    *reply = live.isolated.into();
                }
            }
        }
        let replies = prepared.steps.into_iter().map(|step| (step.id, step.reply)).collect();
        self.accept_computed(prepared.computed)?;
        for change in observations {
            if self.doc.links.get(&change.component).is_some_and(|link| link.path == change.path) {
                plugin::record_link_change(self, change.component, change.path, change.digest, change.read);
            }
        }
        Ok(replies)
    }

    fn same_document_context(&self, source: &Session) -> bool {
        Arc::ptr_eq(&self.doc, &source.doc)
            && self.document_id == source.document_id
            && self.design_revision == source.design_revision
            && self.ids.seed() == source.ids.seed()
            && self
                .revision
                .checked_sub(source.revision)
                .is_some_and(|delta| self.visibility_revision.checked_sub(source.visibility_revision) == Some(delta))
            && self.active_sketch == source.active_sketch
            && self.sketching_view == source.sketching_view
            && self.active_sheet_sketch == source.active_sheet_sketch
            && self.open_drawing == source.open_drawing
            && self.active_component == source.active_component
            && self.active_occurrence_path == source.active_occurrence_path
            && self.pending_moves == source.pending_moves
            && self.same_form_draft(source)
            && self.pending_move_records == source.pending_move_records
            && self.pending_joint_bases == source.pending_joint_bases
    }

    fn same_form_draft(&self, source: &Session) -> bool {
        match (&self.forms_prototype, &source.forms_prototype) {
            (None, None) => true,
            (Some(a), Some(b)) => a.same_authoring_source(b),
            _ => false,
        }
    }

    /// The editor's context is the one it was opened in, and only parameters changed since: the
    /// design gained some (#9223), or the parameter commands changed them (#38464: a new value,
    /// another name, a comment, one deleted) or left the design as it was (a value refused, or the
    /// one it had). They are the user's edits outside the editor, which carries them into the
    /// design it closes on ([`Self::with_changed_parameters`]). Every other change leaves the
    /// editor stale.
    fn same_editor_context_with_changed_parameters(&self, source: &Session) -> bool {
        self.document_id == source.document_id
            && self.ids.seed() == source.ids.seed()
            && self.active_sketch == source.active_sketch
            && self.sketching_view == source.sketching_view
            && self.active_sheet_sketch == source.active_sheet_sketch
            && self.open_drawing == source.open_drawing
            && self.active_component == source.active_component
            && self.active_occurrence_path == source.active_occurrence_path
            && self.pending_moves == source.pending_moves
            && self.pending_move_records == source.pending_move_records
            && self.pending_joint_bases == source.pending_joint_bases
            && self.same_form_draft(source)
            && self
                .revision
                .checked_sub(source.revision)
                .is_some_and(|delta| self.visibility_revision.checked_sub(source.visibility_revision).is_some_and(|shown| delta >= shown))
            && (self.design_gained_only_parameters(source) || self.parameter_edits.connect(&source.doc, &self.doc))
    }

    /// The design is the one the editor was opened on, plus the parameters it gained: the
    /// parameters it gained are the last ones, and nothing else about it moved.
    fn design_gained_only_parameters(&self, source: &Session) -> bool {
        let gained = &self.doc.params;
        let pinned = &source.doc.params;
        if gained.len() <= pinned.len() || !gained.starts_with(pinned) {
            return false;
        }
        let mut design = (*self.doc).clone();
        design.params = pinned.clone();
        design == *source.doc
    }

    /// `original`, the design as it was when the editor was opened (`source` is the editor's own
    /// rollback of it), with the parameters as they are now. Unchanged when nothing changed since.
    /// No feature that was already built reads a parameter the design only gained (#9223), so
    /// the editor's model still describes that design; after any other parameter change (#38464)
    /// the design is evaluated with the new values. Refused when anything else changed.
    pub fn with_changed_parameters(&self, source: &Session, mut original: Session) -> Result<Session> {
        if self.same_document_context(source) {
            return Ok(original);
        }
        if !self.same_editor_context_with_changed_parameters(source) {
            return Err(EngineError::Other("the design changed while the feature editor was open; its current timeline was preserved".into()));
        }
        let design = restored_editor_document(&original.doc, &source.doc, &self.doc);
        if Arc::ptr_eq(&design, &original.doc) {
            return Ok(original);
        }
        if self.design_gained_only_parameters(source) {
            original.doc = design;
            return Ok(original);
        }
        // The later features take the new values here, as when the marker is moved past them: one
        // that cannot is shown failing, and never keeps the editor open.
        let solved = original.solved_sketches();
        original.forget_document_caches();
        original.doc = design;
        original.settle_value_edit_as(&solved, Unsolvable::Keep)?;
        original.kept_sketches.clear();
        original.settle_pattern_names();
        original.hide_split_pieces();
        original.pin_body_names();
        original.pin_dropped_link_names();
        Ok(original)
    }

    /// Cancel an unchanged feature editor by restoring its original evaluated model, even
    /// after preview work has evicted the old suffix from the shared evaluation cache.
    ///
    /// The design's parameters may have changed while the editor was open (#9223, #38464): they
    /// are not part of the edit being cancelled, so they stay as they are now, and the later
    /// features come back with them. Every other change leaves the editor stale, and the cancel
    /// is refused.
    pub fn restore_editor(&mut self, source: &Session, mut original: Session) -> Result<()> {
        self.checked_sketch_owner(original.active_sketch, original.sketching_view)?;
        self.checked_sheet_sketch_owner(&self.view_context, original.active_sheet_sketch.as_deref(), &original.doc)?;
        let opened_on = original.doc.clone();
        original = self.with_changed_parameters(source, original)?;
        let params = original.doc.marker.map(|position| serde_json::json!({"position":position})).unwrap_or_else(|| serde_json::json!({}));
        crash::accepted_command(self, &self.doc, &original.doc, "timeline.roll_to", &params, !Arc::ptr_eq(&self.doc, &original.doc));
        self.restore_editor_history(&source.doc, source.copied_at, &opened_on);
        let undo = std::mem::take(&mut self.undo);
        let redo = std::mem::take(&mut self.redo);
        let selection = std::mem::take(&mut self.selection);
        let all_bodies = self.selection_all_bodies;
        let redo_watch = self.redo_watch.clone();
        let ids = self.ids.clone();
        // The editor's original authored snapshot carries an old session token.
        // Cancelling restores its bytes, while remaining a fresh traversal.
        original.design_revision = solidcraft_doc::ids::new_design_revision();
        original.follow_design_token();
        self.accept_computed(original)?;
        self.undo = undo;
        self.redo = redo;
        // Cancelling the editor restores its history, not a newly edited branch.
        self.redo_watch = redo_watch;
        self.ids = ids;
        self.selection = selection;
        self.selection_all_bodies = all_bodies;
        Ok(())
    }

    /// Drop a feature editor without putting its design back, when the feature it edits is gone:
    /// the design stays as it is now, and only the steps taken in the editor are put back to the
    /// complete design ([`Self::restore_editor`] does both).
    pub fn discard_editor(&mut self, source: &Session, original: &Session) {
        self.restore_editor_history(&source.doc, source.copied_at, &original.doc);
    }

    /// Hide/show steps and parameter changes made in an editor belong to the complete design, not
    /// its temporary rollback `source`. Keep each step's visibility, parameters and ordering, on
    /// both sides of the history. A step older than `opened` is the user's own from before the
    /// editor, whatever it holds (#9223), unless it is the editor's very document.
    fn restore_editor_history(&mut self, source: &Arc<Document>, opened: StepId, original: &Arc<Document>) {
        for snapshot in self.undo.iter_mut().chain(&mut self.redo) {
            if Arc::ptr_eq(&snapshot.doc, source) || snapshot.id > opened {
                snapshot.doc = restored_editor_document(original, source, &snapshot.doc);
            }
        }
    }

    /// Refresh UI caches when adopting a session or switching tabs, without discarding its
    /// already prepared world-space geometry. This does not change the document.
    pub fn invalidate_view(&mut self, previous_revision: u64) {
        let old = self.revision;
        self.revision = old.max(previous_revision).saturating_add(1);
        self.visibility_revision += self.revision - old;
    }

    /// The document/model revision with display-only refreshes and tab-switch jumps
    /// removed. A worker must also compare document identity, draft and authoring
    /// context, as [`ComputedCommands::is_current`] does; this is not a source key alone.
    pub fn authoring_revision(&self) -> u64 {
        self.revision.saturating_sub(self.visibility_revision)
    }

    /// Offer what a copy of this session evaluated ahead for the commands about to run
    /// ([`Ahead::evaluate`]): until [`Session::unprime`], evaluating takes each feature result
    /// whose inputs match instead of computing it again (a design changed meanwhile matches
    /// less, or nothing, and is evaluated as usual).
    pub fn prime(&mut self, evaluated: &Evaluated) {
        self.model.prime(&evaluated.0);
    }

    /// Offer what `evaluated` computed as well as what was offered already ([`Session::prime`]):
    /// a dialog's OK takes its live preview's build of the feature this way and only checks it
    /// (#27101).
    pub fn prime_also(&mut self, evaluated: &Evaluated) {
        self.model.prime_also(&evaluated.0);
    }

    /// Stop offering what [`Session::prime`] offered.
    pub fn unprime(&mut self) {
        self.model.unprime();
    }

    /// Whether undo and redo steps capture kept model evaluations ([`Self::set_keep_step_evaluations`]).
    pub fn keep_step_evaluations(&self) -> bool {
        self.keep_step_evaluations
    }

    /// Control whether undo and redo steps capture kept model evaluations. Turning this off also
    /// drops any evaluations currently kept on the undo and redo stacks.
    pub fn set_keep_step_evaluations(&mut self, keep: bool) {
        self.keep_step_evaluations = keep;
        if !keep {
            self.forget_step_evaluations();
        }
    }

    /// Keeps the model's evaluation only with the newest [`STEP_EVALUATIONS`] undo steps and
    /// the newest as many redo steps whose combined unshared memory fits within
    /// [`solidcraft_doc::step_evaluation_bytes`], and never inside checkpoints. Older or
    /// over-budget steps are undone as before, through the evaluation cache.
    pub fn trim_step_evaluations(&mut self) {
        let max_bytes = if self.keep_step_evaluations { solidcraft_doc::step_evaluation_bytes() } else { 0 };
        self.trim_step_evaluations_with(STEP_EVALUATIONS, max_bytes);
    }

    /// [`Self::trim_step_evaluations`] with explicit count and byte limits.
    pub(crate) fn trim_step_evaluations_with(&mut self, max_steps: usize, max_bytes: usize) {
        for checkpoint in &mut self.checkpoints {
            checkpoint.strip_evaluations();
        }
        if max_steps == 0 || max_bytes == 0 {
            self.forget_step_evaluations();
            return;
        }
        let mut undo_kept = Vec::with_capacity(max_steps);
        let mut redo_kept = Vec::with_capacity(max_steps);
        for (steps, kept_indices) in [(&mut self.undo, &mut undo_kept), (&mut self.redo, &mut redo_kept)] {
            for (idx, step) in steps.iter_mut().enumerate().rev() {
                if step.evaluated.is_some() {
                    if kept_indices.len() < max_steps {
                        kept_indices.push(idx);
                    } else {
                        step.evaluated = None;
                    }
                }
            }
        }
        if undo_kept.is_empty() && redo_kept.is_empty() {
            return;
        }
        let mut ledger = self.model.step_evaluation_ledger();
        let mut used = 0usize;
        for rank in 0..max_steps {
            if let Some(&idx) = undo_kept.get(rank)
                && let Some(step) = self.undo.get_mut(idx)
                && let Some(kept) = step.evaluated.as_ref()
            {
                match ledger.try_charge(kept, max_bytes.saturating_sub(used)) {
                    Some(added) => used = used.saturating_add(added),
                    None => step.evaluated = None,
                }
            }
            if let Some(&idx) = redo_kept.get(rank)
                && let Some(step) = self.redo.get_mut(idx)
                && let Some(kept) = step.evaluated.as_ref()
            {
                match ledger.try_charge(kept, max_bytes.saturating_sub(used)) {
                    Some(added) => used = used.saturating_add(added),
                    None => step.evaluated = None,
                }
            }
        }
    }

    /// Drops the model's evaluation from every undo and redo step: taking a step evaluates it.
    pub(crate) fn forget_step_evaluations(&mut self) {
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            step.evaluated = None;
        }
    }

    /// Total bytes of superseded `FeatureKind::Import` payloads (`Arc<str>` STEP text and
    /// `SharedRecords`) retained in `self.undo` that are not shared with `self.doc`, deduplicated
    /// by `Arc` pointer.
    pub fn undo_superseded_payload_bytes(&self) -> usize {
        if !self.undo.iter().any(|step| doc_has_import_payload(&step.doc)) {
            return 0;
        }
        let mut seen_docs = std::collections::HashSet::new();
        let mut seen_steps = std::collections::HashSet::new();
        let mut seen_records = std::collections::HashSet::new();
        seen_docs.insert(Arc::as_ptr(&self.doc) as usize);
        let _ = collect_doc_import_payloads(&self.doc, &mut seen_steps, &mut seen_records);
        let mut total = 0usize;
        for step in &self.undo {
            if seen_docs.insert(Arc::as_ptr(&step.doc) as usize) {
                total = total.saturating_add(collect_doc_import_payloads(&step.doc, &mut seen_steps, &mut seen_records));
            }
        }
        total
    }

    /// Enforce both [`MAX_UNDO`] and [`MAX_UNDO_SUPERSEDED_BYTES`] on `self.undo`, evicting the
    /// oldest steps first while keeping at least [`MIN_UNDO_STEPS`]. Returns the number of evicted
    /// steps.
    pub(crate) fn trim_undo_history(&mut self) -> usize {
        self.trim_undo_history_with(MAX_UNDO, MAX_UNDO_SUPERSEDED_BYTES, MIN_UNDO_STEPS)
    }

    pub(crate) fn trim_undo_history_with(&mut self, max_steps: usize, max_superseded_bytes: usize, min_steps: usize) -> usize {
        let mut evict = self.undo.len().saturating_sub(max_steps);
        let remaining = &self.undo[evict..];
        // Payloads are read from a design's features alone: of steps that share theirs, as those of a drag do,
        // one is read for all.
        let has_payload = |(i, step): (usize, &Snapshot)| {
            let before = i.checked_sub(1).and_then(|i| remaining.get(i));
            !before.is_some_and(|before| before.doc.features.shared_with(&step.doc.features)) && doc_has_import_payload(&step.doc)
        };
        if remaining.len() > min_steps && remaining.iter().enumerate().any(has_payload) {
            let mut seen_steps = std::collections::HashSet::new();
            let mut seen_records = std::collections::HashSet::new();
            let _ = collect_doc_import_payloads(&self.doc, &mut seen_steps, &mut seen_records);
            // The keys of the design counted last (the live one first): all of them are counted
            // by then, so a step whose design has the same keys adds nothing and is not hashed
            // again. A design counted before (the live one, or one two steps share) adds nothing
            // either way. The steps of a drag share the live design's payloads: each is compared,
            // none is hashed.
            let (mut counted, mut keys) = (Vec::new(), Vec::new());
            import_payload_keys(&self.doc, &mut counted);
            // The features read last: a step that holds them again (steps that share one design, as
            // those that only show or hide do, or its features) is not read again. Its keys are the ones counted.
            let mut read_last = &self.doc.features;
            let mut retained_bytes = 0usize;
            for (offset_from_end, step) in remaining.iter().rev().enumerate() {
                let kept_from_newest = offset_from_end + 1;
                let added = if step.doc.features.shared_with(read_last) {
                    0
                } else {
                    read_last = &step.doc.features;
                    import_payload_keys(&step.doc, &mut keys);
                    if keys == counted {
                        0
                    } else {
                        std::mem::swap(&mut keys, &mut counted);
                        collect_doc_import_payloads(&step.doc, &mut seen_steps, &mut seen_records)
                    }
                };
                if kept_from_newest > min_steps && added > 0 && retained_bytes.saturating_add(added) > max_superseded_bytes {
                    evict += remaining.len() - offset_from_end;
                    break;
                }
                retained_bytes = retained_bytes.saturating_add(added);
            }
        }
        if evict > 0 {
            self.undo.drain(..evict);
        }
        evict
    }

    /// Retain scratch provenance for relevant owners even after MAX_UNDO eviction.
    /// Drawing undo/redo and lifecycle commands cannot be classified by their
    /// generic CommandSpec part, so inspect the actual drawing/model delta.
    /// Visibility belongs to the model history even when the document is unchanged.
    ///
    /// A step of the model's (`model_step`) can rewrite a drawing that is still there: its references follow
    /// what the step moved or renamed. That is no edit of the drawing, whose own history goes on over it, as it
    /// does when the command runs in the session itself.
    fn note_redo_changes(&mut self, previous: &Document, hidden: bool, model_step: bool) {
        let Some(watch) = &mut self.redo_watch else { return };
        let model_changed = watch.get(&None) == Some(&false)
            && (hidden
                || self.doc.drawings.len() != previous.drawings.len()
                || previous.drawings.iter().any(|drawing| self.doc.drawing(drawing.id).is_none())
                || (!self.doc.differs_only_in_drawings(previous) && *self.doc != *previous));
        for (part, touched) in watch {
            if !*touched {
                *touched = match part {
                    None => model_changed,
                    Some(id) => match (self.doc.drawing(*id), previous.drawing(*id)) {
                        (Some(after), Some(before)) => !model_step && !Arc::ptr_eq(after, before),
                        (None, None) => false,
                        _ => true,
                    },
                };
            }
        }
    }

    /// Commit commands evaluated on a scratch copy without losing this session's file,
    /// saved state, view state, checkpoints or earlier undo steps. A vanished sketch owner is
    /// refused before any part of the computed transaction is installed.
    pub fn accept_computed(&mut self, mut computed: Session) -> Result<()> {
        let owner = self.checked_sketch_owner(computed.active_sketch, computed.sketching_view)?;
        self.checked_sheet_sketch_owner(&self.view_context, computed.active_sheet_sketch.as_deref(), &computed.doc)?;
        computed.sketching_view = owner;
        self.plugin_state.user.pending_user_settings = std::mem::take(&mut computed.plugin_state.user.pending_user_settings);
        // The files a caller named while the worker ran (Insert Design, opening a KiCad board) stay
        // its own choice for Update Links in the window's session.
        self.plugin_state.linked_files.extend(std::mem::take(&mut computed.plugin_state.linked_files));
        // Audited direct-mutation jobs may not have passed through execute. Their
        // accepted document is still a new committed state with a fresh token.
        let newer = match (design_revision_generation(&computed.design_revision), design_revision_generation(&self.design_revision)) {
            (Some((incoming_epoch, incoming)), Some((current_epoch, current))) => incoming_epoch == current_epoch && incoming > current,
            _ => false,
        };
        // Reads usually share their document; only an older or untracked candidate
        // needs a content comparison. A newly issued revision already names its edit.
        let same_content = Arc::ptr_eq(&computed.doc, &self.doc) || (!newer && *computed.doc == *self.doc);
        if !newer && computed.design_revision != self.design_revision {
            // A retained original editor or another historical candidate must
            // not restore an issued token, even when it restores authored bytes.
            computed.design_revision = if same_content { self.design_revision.clone() } else { solidcraft_doc::ids::new_design_revision() };
            computed.follow_design_token();
        } else if computed.design_revision == self.design_revision && same_content {
            computed.follow_design_token();
        } else {
            computed.commit_design_token();
        }
        if self.checkpoints.last().is_some_and(|checkpoint| checkpoint.form.is_none())
            && match (&self.forms_prototype, &computed.forms_prototype) {
                (None, None) => false,
                (Some(before), Some(after)) => !before.same_authoring_source(after),
                _ => true,
            }
        {
            self.remember_form_at_checkpoints();
        }
        let previous_revision = self.revision;
        // Audited direct-mutation callers edit one current owner without commands.
        // Command provenance takes precedence if nested tools erased their history.
        let tracked = computed.redo_watch.as_ref().is_some_and(|watch| watch.values().any(|touched| *touched));
        let implicit_part = (computed.undo.is_empty() && computed.redo.is_empty() && !tracked && !Arc::ptr_eq(&self.doc, &computed.doc))
            .then_some(computed.open_drawing);
        // What the computation itself hid or showed is kept, on top of what this session hid or
        // showed meanwhile (#22153). A session not made by `scratch` changed nothing to keep.
        let start = computed.scratch_visibility.take().map(|v| *v).unwrap_or_else(|| computed.visibility.clone());
        let mut renames = self.doc.body_renames_to(&computed.doc);
        if renames.is_empty()
            && let Some((old, new, _)) = computed.body_rename(&self.doc)
        {
            renames.insert(old, new);
        }
        // Body names in the computation's undo steps are this document's where it renamed no
        // body or placement.
        let same_names = renames.is_empty() && computed.doc.occurrences == self.doc.occurrences;
        // Each computed step's undo restores the view at acceptance: what this session hid or
        // showed meanwhile, and what the computation's earlier steps hid or showed.
        let live = &self.visibility;
        for (i, before) in computed.undo.iter_mut().enumerate() {
            if same_names || (i == 0 && Arc::ptr_eq(&before.doc, &self.doc)) {
                rebase_hidden(&mut before.visibility.hidden_bodies, &live.hidden_bodies, &start.hidden_bodies);
                // Keep the cue with the bodies. A snapshot in renamed bodies keeps its own view.
                if before.visibility.swapped == start.swapped {
                    before.visibility.swapped = live.swapped;
                }
                // The display opacity in the same names: this session's percentages, with what
                // the computation's earlier steps set.
                if before.visibility.opacity != start.opacity || live.opacity != start.opacity {
                    let mut rebased = (*live.opacity).clone();
                    rebased.take_changes(&start.opacity, &before.visibility.opacity, |_| true, |_| true);
                    before.visibility.opacity = rebased.into();
                }
            }
            rebase_hidden(&mut before.visibility.hidden_occurrences, &live.hidden_occurrences, &start.hidden_occurrences);
            rebase_hidden(&mut before.visibility.disabled_occurrences, &live.disabled_occurrences, &start.disabled_occurrences);
            rebase_hidden(&mut before.visibility.hidden_folders, &live.hidden_folders, &start.hidden_folders);
            rebase_hidden(&mut before.visibility.hidden_joint_origins, &live.hidden_joint_origins, &start.hidden_joint_origins);
            rebase_hidden(&mut before.visibility.hidden_routes, &live.hidden_routes, &start.hidden_routes);
        }
        // The rest of what is shown, in the copy's names, before the remap below takes this
        // session's hidden bodies into it.
        let own = computed.visibility.clone();
        // This session's hidden bodies, and the computation's start, follow its renames; then
        // what the computation hid or showed is compared in its own names.
        // What the copy itself changed of the display opacity, in its names for the bodies, for
        // the live percentages below.
        let base = std::mem::take(&mut computed.opacity_base);
        let changed = std::mem::replace(&mut computed.visibility.opacity, self.visibility.opacity.clone());
        let ran = std::mem::replace(&mut computed.visibility.hidden_bodies, self.visibility.hidden_bodies.clone());
        let state = self.model.state();
        let selection = std::mem::take(&mut computed.selection);
        // This session's inspection picks follow the computation's renames.
        computed.control_nets = std::mem::take(&mut self.control_nets);
        computed.bodies_hidden_together = std::mem::take(&mut self.bodies_hidden_together);
        computed.comb = self.comb.take();
        computed.remap_hidden_bodies_map(&self.doc, &state, &renames);
        self.control_nets = std::mem::take(&mut computed.control_nets);
        self.bodies_hidden_together = std::mem::take(&mut computed.bodies_hidden_together);
        self.comb = computed.comb.take();
        computed.selection = selection;
        let started =
            if same_names { start.hidden_bodies.clone() } else { computed.remapped_hidden(start.hidden_bodies.clone(), &self.doc, &state, &renames) };
        merge_hidden(&mut computed.visibility.hidden_bodies, &started, &ran);
        self.visibility.hidden_bodies = std::mem::take(&mut computed.visibility.hidden_bodies);
        if computed.is_copy && changed != base {
            let bodies: std::collections::HashSet<String> =
                computed.world_state().map(|world| world.bodies.iter().map(|b| b.name.clone()).collect()).unwrap_or_default();
            let mut opacity = (*computed.visibility.opacity).clone();
            opacity.take_changes(&base, &changed, |name| bodies.contains(name), |path| computed.occurrence_placement(path).is_ok());
            // A percentage the copy forgot with its body (Delete, Update Links, Relink Source) goes here too.
            opacity.take_forgotten(&base, &changed);
            computed.visibility.opacity = opacity.into();
        }
        self.visibility.opacity = std::mem::take(&mut computed.visibility.opacity);
        merge_hidden(&mut self.visibility.hidden_occurrences, &start.hidden_occurrences, &computed.visibility.hidden_occurrences);
        merge_hidden(&mut self.visibility.disabled_occurrences, &start.disabled_occurrences, &computed.visibility.disabled_occurrences);
        merge_hidden(&mut self.visibility.hidden_folders, &start.hidden_folders, &computed.visibility.hidden_folders);
        merge_hidden(&mut self.visibility.hidden_joint_origins, &start.hidden_joint_origins, &computed.visibility.hidden_joint_origins);
        self.body_renames = computed.body_renames;
        self.body_name_change = computed.body_name_change;
        // Only committed source reads cross back from the worker. A no-op read must not
        // replace a disk observation made since this evaluation began; changed source bytes
        // being committed still describe a new design state and publish their read observation.
        let link_reads: Vec<_> = computed
            .plugin_state
            .link_changes
            .values()
            .filter(|change| {
                let source_changed = self
                    .doc
                    .links
                    .get(&change.component)
                    .is_none_or(|link| link.path != change.path || link.file_sha256.as_ref() != Some(&change.digest));
                let observed = self.plugin_state.link_changes.get(&change.component);
                let started = computed.plugin_state.link_read_source.get(&change.component);
                change.read
                    && computed.plugin_state.link_reads.contains(&change.component)
                    && computed
                        .doc
                        .links
                        .get(&change.component)
                        .is_some_and(|link| link.path == change.path && link.file_sha256.as_ref() == Some(&change.digest))
                    && (source_changed || observed == started)
            })
            .cloned()
            .collect();
        self.doc_generation = self.doc_generation.wrapping_add(1);
        self.history_traversals = computed.history_traversals;
        self.doc = computed.doc;
        for change in link_reads {
            Arc::make_mut(&mut self.plugin_state.link_reads).insert(change.component);
            plugin::record_link_change(self, change.component, change.path, change.digest, true);
        }
        self.plugin_state.prune_link_changes(&self.doc);
        self.design_state = computed.design_state;
        self.design_revision = computed.design_revision;
        self.ids = computed.ids;
        self.issued_ids = self.issued_ids.max(computed.issued_ids).max(self.doc.next_id);
        self.model = computed.model;
        self.kept_watch.take_new(&computed.kept_watch);
        // A copy taken while the design was rebuilt beside the window, back after that rebuild
        // landed: its model is built on the other build's, so the design is rebuilt again.
        if let Some(recheck) = computed.recheck.as_ref().filter(|_| self.recheck.is_none()) {
            self.recheck = cmd::open_saved_model::Recheck::start_named(self.doc.clone(), recheck.names(), self.model.state(), self.validation());
        }
        let prev_world_cache = std::mem::replace(&mut self.world_cache, computed.world_cache);
        // The joints in error for that model, as the computation's own refresh found them (#27039).
        self.joint_issues = computed.joint_issues;
        self.joint_issues_known = computed.joint_issues_known;
        self.release_left();
        if !self.is_copy
            && let Ok(Some(prev)) = prev_world_cache.into_inner()
        {
            let mut keep_ids = self.model.held_solid_ids();
            if let Ok(current) = self.world_cache.lock()
                && let Some(active) = current.as_ref()
                && let Ok(world) = &active.world
            {
                for b in &world.bodies {
                    keep_ids.insert(b.body.solid_id());
                }
            }
            if let Ok(world) = &prev.world {
                for b in &world.bodies {
                    if !keep_ids.contains(&b.body.solid_id()) {
                        b.body.release_kernel_form();
                    }
                }
            }
            if let Ok(placed) = prev.placed.lock() {
                placed.release_superseded(&keep_ids);
            }
        }
        self.forms_prototype = computed.forms_prototype;
        self.parameter_edits = computed.parameter_edits;
        let replaces = |part| {
            Some(part) == implicit_part
                || computed.redo_watch.as_ref().and_then(|watch| watch.get(&part)).copied().unwrap_or(false)
                || computed.undo.iter().chain(&computed.redo).any(|edit| edit.part == part)
        };
        self.redo.retain(|step| !replaces(step.part));
        if let Some(watch) = &mut self.redo_watch {
            // Propagate only this parent's already-watched keys. Child-local redo
            // owners do not turn this into a growing, lifetime edit log.
            for (part, touched) in watch {
                *touched |= replaces(*part);
            }
        }
        let trimmed = (self.undo.len() + computed.undo.len()).saturating_sub(MAX_UNDO);
        // The worker started with an empty history. Bind an edit it opened to the live steps
        // that precede its history. Entries copied from the live edit already have that anchor.
        for entry in
            computed.undo.iter_mut().chain(&mut computed.redo).filter_map(|step| step.sketch_entry.as_mut()).chain(computed.sketch_entry.as_mut())
        {
            let copied = self.sketch_entry.as_ref().is_some_and(|live| Arc::ptr_eq(&entry.working_features, &live.working_features));
            if !copied {
                if entry.undo_len == 0 && entry.undo_top.is_none() {
                    entry.undo_top = self.undo.last().map(|step| step.doc.clone());
                }
                entry.undo_len = entry.undo_len.saturating_add(self.undo.len());
            }
            entry.undo_len = entry.undo_len.saturating_sub(trimmed);
        }
        // A mode the worker entered starts in its empty history too: bind it the same way.
        if let Some(entry) = computed.mode.as_mut()
            && !self.is_live_mode(entry)
        {
            if entry.undo_len == 0 && entry.undo_top.is_none() {
                entry.undo_top = self.undo.last().map(|step| step.doc.clone());
            }
            entry.undo_len = entry.undo_len.saturating_add(self.undo.len()).saturating_sub(trimmed);
        }
        self.redo.append(&mut computed.redo);
        self.undo.append(&mut computed.undo);
        self.undo.drain(..trimmed);
        let extra_trimmed = self.trim_undo_history();
        if extra_trimmed > 0 {
            for entry in self
                .undo
                .iter_mut()
                .chain(&mut self.redo)
                .filter_map(|step| step.sketch_entry.as_mut())
                .chain(computed.sketch_entry.as_mut())
                .chain(self.sketch_entry.as_mut())
            {
                entry.undo_len = entry.undo_len.saturating_sub(extra_trimmed);
            }
        }
        self.active_sketch = computed.active_sketch;
        self.sketching_view = computed.sketching_view;
        self.sketch_entry = computed
            .sketch_entry
            .filter(|entry| Some(entry.sketch) == self.active_sketch)
            .or_else(|| self.sketch_entry.take().filter(|entry| Some(entry.sketch) == self.active_sketch));
        self.active_sheet_sketch = computed.active_sheet_sketch;
        self.open_drawing = computed.open_drawing;
        self.adopt_mode(computed.mode.take());
        self.prune_sheet_sketch_edit();
        drawing_scene::forget_closed(self);
        if self.model_focus == computed.model_focus {
            self.selection = computed.selection;
            self.selection_all_bodies = computed.selection_all_bodies;
        }
        // An origin deleted on the worker may have been hidden in the live view meanwhile.
        self.prune_joint_origin_state();
        // These counters describe the same computed history. Adopt them as a pair
        // before accounting for the view jump past the live tab's last revision.
        self.revision = computed.revision;
        self.visibility_revision = computed.visibility_revision;
        self.invalidate_view(previous_revision);
        self.active_component = computed.active_component;
        self.active_occurrence_path = computed.active_occurrence_path;
        self.pending_moves = computed.pending_moves;
        self.pending_move_records = computed.pending_move_records;
        self.pending_joint_bases = computed.pending_joint_bases;
        self.last_capture_state = computed.last_capture_state;
        self.exploded = computed.exploded;
        self.exploded_view = computed.exploded_view;
        self.config_baseline = computed.config_baseline;
        self.study_model_baseline = computed.study_model_baseline;
        self.row_models = computed.row_models;
        self.row_failures = computed.row_failures;
        self.row_checks = computed.row_checks;
        self.kept_sketches = computed.kept_sketches;
        if !self.section_sources.is_empty() {
            // The scratch copy has no section. Only the live view can tell which picked cuts moved.
            let section_before = self.section_state();
            self.sync_section_sources();
            self.drop_moved_cut_faces(&section_before);
        }
        merge_view(&mut self.visibility, &start, own);
        self.sketch_finish_pending = computed.sketch_finish_pending;
        self.noted_patterns = computed.noted_patterns;
        self.split_picks_asked = computed.split_picks_asked;
        self.sketch_by_person = computed.sketch_by_person;
        self.sheet_holds = std::mem::take(&mut computed.sheet_holds);
        self.prepared_edit_source = computed.prepared_edit_source;
        self.prepared_edit_intent = computed.prepared_edit_intent;
        self.edit_start_sequence = self.edit_start_sequence.saturating_add(computed.edit_start_sequence);
        for event in computed.sketch_finish_events {
            self.publish_sketch_finish(event);
        }
        for message in computed.log {
            self.echo(message);
        }
        Ok(())
    }

    /// `names` (hidden bodies of `previous`) mapped as [`Session::remap_hidden_bodies_map`] maps this
    /// session's hidden bodies, leaving its own hidden bodies, selection and isolation as they are.
    fn remapped_hidden(
        &mut self,
        names: Vec<String>,
        previous: &Document,
        state: &ModelState,
        renames: &std::collections::BTreeMap<String, String>,
    ) -> Vec<String> {
        let hidden = std::mem::replace(&mut self.visibility.hidden_bodies, names);
        let selection = std::mem::take(&mut self.selection);
        let isolate = self.visibility.before_isolate.take();
        // The display opacity has followed the renames already: only `names` is remapped here.
        let opacity = std::mem::take(&mut self.visibility.opacity);
        let opacity_base = std::mem::take(&mut self.opacity_base);
        self.remap_hidden_bodies_map(previous, state, renames);
        self.selection = selection;
        self.visibility.before_isolate = isolate;
        self.visibility.opacity = opacity;
        self.opacity_base = opacity_base;
        std::mem::replace(&mut self.visibility.hidden_bodies, hidden)
    }

    /// Read a primary origin for the Joint dialog without modifying the session.
    pub fn joint_origin_for_alignment(&self, params: &serde_json::Value) -> Result<doc::joints::JointOrigin> {
        cmd::joints::origin_param(self, Some(params), "joint.create")
    }

    /// Validate a secondary selection through the command resolver without authoring it.
    pub fn joint_alignment_frame(&self, origin: doc::joints::JointOrigin, alignment: &serde_json::Value) -> Result<doc::Mat> {
        let origin = cmd::joints::alignment_param(self, origin, Some(alignment), "joint.create")?;
        doc::joints::resolve_origin(&self.doc, &self.model.state(), &origin).map_err(Into::into)
    }

    /// What the app draws to edit a loft's shape (#16528): for the loft `command` (`solid.loft`
    /// or `surface.loft`) would make with `params` (a dialog's preview parameters, or those of an
    /// existing feature), every section's outline, every connector the loft shows with its point
    /// on every section (as a connector point stores it), and the arrows at the first and the last
    /// section ([`doc::LoftHandles`]), in the space the viewport draws: through the placement the
    /// loft's component is shown at. Read only: the work is done on a scratch copy.
    pub fn loft_handles(&self, command: &str, params: &serde_json::Value) -> Result<doc::LoftHandles> {
        cmd::loft_handles(self, command, params, None, None)
    }

    /// [`Session::loft_handles`] that also proposes a new connector through `at`, a point of one
    /// section ([`doc::LoftHandles::proposed`]).
    pub fn loft_handles_at(&self, command: &str, params: &serde_json::Value, at: Option<&doc::LoftHandleAt>) -> Result<doc::LoftHandles> {
        cmd::loft_handles(self, command, params, None, at)
    }

    /// [`Session::loft_handles_at`] of the existing loft `edited` as `params` would redefine it: a
    /// loft an older version made keeps how its sections are spaced, unchanged connectors stay as
    /// they were saved, and a surface loft keeps whether it builds construction curves when `params`
    /// leave that choice out.
    pub fn loft_handles_editing(
        &self,
        edited: Option<&str>,
        command: &str,
        params: &serde_json::Value,
        at: Option<&doc::LoftHandleAt>,
    ) -> Result<doc::LoftHandles> {
        cmd::loft_handles(self, command, params, edited, at)
    }

    /// [`Session::loft_handles`] of the existing loft or surface loft named `feature`, as it is
    /// stored, read against the model after it is built.
    pub fn loft_handles_of(&self, feature: &str) -> Result<doc::LoftHandles> {
        cmd::loft_handles_of(self, feature, None)
    }

    /// [`Session::loft_handles_of`] that also proposes a new connector through `at`.
    pub fn loft_handles_of_at(&self, feature: &str, at: Option<&doc::LoftHandleAt>) -> Result<doc::LoftHandles> {
        cmd::loft_handles_of(self, feature, at)
    }

    /// Live preview: run `commands` (id, parameters) on a scratch copy and return the model
    /// before and after. Nothing in this session changes (document, undo history, selection).
    /// A `timeline.redefine` is shown even while the timeline is rolled back to the feature
    /// being edited.
    pub fn preview(&self, commands: &[(String, Value)]) -> Result<Preview> {
        self.preview_scratch()
            .preview_in_place(commands, None)
            .map(|(after, replies)| Preview::new(self.model.state(), after.model.state(), self, &after, replies))
    }

    /// [`Session::preview`], with the model it evaluated: OK offers it to its own evaluation
    /// ([`Session::prime_also`]), which takes its builds of rounds and chamfers and only checks
    /// them (#27101).
    pub fn preview_evaluated(&self, commands: &[(String, Value)]) -> Result<(Preview, Evaluated)> {
        self.preview_scratch().preview_in_place(commands, None).map(|(after, replies)| {
            let preview = Preview::new(self.model.state(), after.model.state(), self, &after, replies);
            (preview, Evaluated(after.model))
        })
    }

    /// The same evaluated preview in occurrence coordinates, including uncaptured moves.
    pub fn preview_world(&self, commands: &[(String, Value)]) -> Result<Preview> {
        self.preview_world_evaluated(commands).map(|(preview, _)| preview)
    }

    /// [`Session::preview_world`], with the model it evaluated, which OK takes as
    /// [`Session::preview_evaluated`] gives it (#27101): a whole preview drawn where the view
    /// shows each body (#29475).
    pub fn preview_world_evaluated(&self, commands: &[(String, Value)]) -> Result<(Preview, Evaluated)> {
        let (after, replies) = self.preview_scratch().preview_in_place(commands, None)?;
        let preview = Preview::new(self.world_state()?, after.world_state()?, self, &after, replies);
        Ok((preview, Evaluated(after.model)))
    }

    /// [`Session::preview_world_evaluated`] by the computation OK makes ([`Session::compute_commands`]), checked as OK checks it and handed over
    /// with it: OK adopts that and computes nothing itself.
    pub fn preview_world_ready(&self, commands: &[(String, Value)]) -> Result<(Preview, Evaluated, ComputedCommands)> {
        let ready = self.scratch().compute_commands(commands, None)?;
        let replies = ready.steps.iter().map(|step| step.reply.clone()).collect();
        let preview = Preview::new(self.world_state()?, ready.computed.world_state()?, self, &ready.computed, replies);
        let model = Evaluated(ready.computed.model.clone());
        Ok((preview, model, ready))
    }

    /// World preview with each session's visibility applied, including new body placements.
    pub fn preview_visible_world(&self, commands: &[(String, Value)]) -> Result<Preview> {
        let (after, replies) = self.preview_scratch().preview_in_place(commands, None)?;
        Preview::visible_world(self, &after, replies)
    }

    /// The id the next command gives the first item it makes: past the design's counter and past
    /// every id this session gave out, which after an undo is further on. For a preview that names
    /// an item before the command that makes it has run.
    pub fn next_item_id(&self) -> Result<u64> {
        Ok(self.doc.next_item_id()?.max(self.issued_ids))
    }

    /// The scratch copy a live preview runs on (T-4536), so each pick and typed value shows the
    /// feature's own kernel work and nothing more:
    /// - The bodies it builds are not checked ([`solidcraft_kernel::Validation::Off`]): the check
    ///   took one to three times as long as the fillet it followed, on every preview. OK runs the
    ///   commands on the session, where the features are checked as before; the cache keeps
    ///   results apart by check mode, so OK never takes an unchecked preview as checked.
    /// - A feature that fails with "Certify geometry" off shows the fast run's refusal instead of
    ///   being run again certified ([`solidcraft_doc::Model::set_preview`]); OK runs it certified.
    /// - A round or chamfer keeps what its steps combined, unchecked
    ///   ([`solidcraft_doc::Model::set_records_unchecked`]): OK offered the preview's model
    ///   ([`Session::preview_evaluated`]) takes that build and runs only the check, which refuses
    ///   what it refuses as before (#27101).
    fn preview_scratch(&self) -> Session {
        let mut scratch = self.scratch();
        if !scratch.model.is_preview_second_pass() {
            scratch.model.set_preview(true);
        }
        scratch.model.set_validation(solidcraft_kernel::Validation::Off);
        scratch.model.set_records_unchecked(true);
        scratch
    }

    /// Run `commands` on a [`Session::scratch`] copy that keeps the undo and redo stacks: what
    /// they evaluate lands in the evaluation cache the copy shares with this session, so running
    /// them here afterwards finds it there. For a front end that computes a command which may
    /// take a while (undo, the history marker moved) off its window thread first.
    pub fn ahead(&self) -> Ahead {
        let mut copy = self.scratch();
        copy.undo.clone_from(&self.undo);
        copy.redo.clone_from(&self.redo);
        copy.sketch_entry.clone_from(&self.sketch_entry);
        copy.model.keep(Some(Arc::default()));
        Ahead(copy, None, false, None)
    }

    /// Give this copy the checkpoints of `of` that `commands` restore or inspect, and the number of
    /// its next one. Only those, as each holds its undo history.
    pub fn checkpoints_as(&mut self, of: &Session, commands: &[(String, Value)]) {
        let referenced: Vec<u64> = commands
            .iter()
            .filter(|(id, _)| find_command(id).is_some_and(|spec| matches!(spec.id, "edit.restore_checkpoint" | cmd::pick_history::COMMAND)))
            .filter_map(|(_, params)| params.get("checkpoint").and_then(Value::as_u64))
            .collect();
        if !referenced.is_empty() {
            self.checkpoints = of.checkpoints.iter().filter(|c| referenced.contains(&c.id)).cloned().collect();
            self.next_checkpoint = of.next_checkpoint;
        }
    }

    /// [`Session::ahead`] for `commands`, with the checkpoints they restore or inspect.
    pub fn ahead_for(&self, commands: &[(String, Value)]) -> Ahead {
        let mut ahead = self.ahead();
        ahead.0.checkpoints_as(self, commands);
        ahead
    }

    /// [`Session::ahead_for`] for the steps of a batch that this session runs as
    /// `control::batch_steps` does: first its own checkpoint when it goes back to it on a failing
    /// step (`rollback`), then `taken` more (its `edit.checkpoint` steps before `commands`). The
    /// copy takes the same, so each `edit.checkpoint` among `commands` gets the id it gets here,
    /// unless a deferred run of edits comes before it, and a restore of it later in
    /// the batch is evaluated ahead too. With `rollback`, the copy goes
    /// back to that checkpoint when a command fails ([`Ahead::evaluate_counting`]), so the
    /// batch's own restore finds the design it goes back to evaluated.
    pub fn ahead_for_batch(&self, commands: &[(String, Value)], rollback: bool, taken: u64) -> Ahead {
        let mut ahead = self.ahead_for(commands);
        ahead.0.next_checkpoint = self.next_checkpoint;
        if rollback {
            // A held one, as the batch's own: it pushes out none of those `commands` go back to.
            ahead.1 = Some(ahead.0.held_checkpoint());
        }
        for _ in 0..taken {
            ahead.0.checkpoint();
        }
        ahead
    }

    fn preview_in_place(mut self, commands: &[(String, Value)], step: Option<&std::sync::atomic::AtomicUsize>) -> Result<(Self, Vec<Value>)> {
        // A preview shows only the design the commands end with.
        let replies = self.run_in_place(commands, step, true, None)?;
        Ok((self, replies))
    }

    /// Run `commands` on this session in turn (a run of edits evaluates once, as a window's batch
    /// runs it; one of moves of sketch points only with `moves_together`): their replies, or the
    /// error of the first that fails, which ends them.
    fn run_in_place(
        &mut self,
        commands: &[(String, Value)],
        step: Option<&std::sync::atomic::AtomicUsize>,
        moves_together: bool,
        deferred: Option<&[bool]>,
    ) -> Result<Vec<Value>> {
        self.plugin_state.defer_user_settings();
        if commands.is_empty() {
            return Err(EngineError::Other("nothing to preview".into()));
        }
        let mut replies = Vec::with_capacity(commands.len());
        for (i, (id, params)) in commands.iter().enumerate() {
            if let Some(step) = step {
                step.store(i + 1, std::sync::atomic::Ordering::Relaxed);
            }
            // A run of edits evaluates once, as a window's batch runs it.
            let this = (id.as_str(), params);
            let defers = match deferred {
                Some(flags) => flags.get(i).copied().unwrap_or(false),
                None => commands.get(i + 1).is_some_and(|(next, next_params)| {
                    let next = (next.as_str(), next_params);
                    batch_params::evaluate_together(this, next) && (moves_together || !batch_params::moves_together(this, next))
                }),
            };
            self.set_defer_edit_refreshes(defers);
            let r = self.execute(id, params);
            self.set_defer_edit_refreshes(false);
            let r = r?;
            replies.push(r.clone());
            if id == "timeline.redefine"
                && let Some(fid) = r.get("feature").and_then(Value::as_u64)
                && let Some(idx) = self.doc.feature_index(fid)
                && self.doc.marker.is_some_and(|m| m <= idx)
            {
                self.doc_mut().marker = Some(idx + 1);
                self.refresh();
                if let Some(r) = self.model.result(fid)
                    && let Some(e) = r.error.clone()
                {
                    return Err(EngineError::of_feature(r, e));
                }
            }
        }
        Ok(replies)
    }

    /// Measure one or two selections, or three or more round ones for their spacing (see
    /// `inspect.measure` with `items`); errors come back as
    /// `{"error": …}`.
    pub fn measure_items(&self, items: &[Sel]) -> Value {
        let v = serde_json::to_value(items).unwrap_or(Value::Null);
        cmd::measure_selections(self, &v).unwrap_or_else(|e| serde_json::json!({ "error": e.to_string() }))
    }

    /// Run a script: a JSON array of `{"command": id, "params": {...}}` (or an object with a
    /// `commands` array). Stops at the first error. Returns each command's result.
    pub fn run_script(&mut self, script: &Value) -> Result<Vec<Value>> {
        Ok(self.run_script_with(script, None, &mut |_, _| {})?.0)
    }

    /// [`Session::run_script`], calling `each(index, result)` as each command succeeds, so a
    /// caller sees the steps before a later one fails.
    pub fn run_script_each(&mut self, script: &Value, each: &mut dyn FnMut(usize, &Value)) -> Result<Vec<Value>> {
        Ok(self.run_script_with(script, None, each)?.0)
    }

    /// [`Session::run_script`], timing each command (#1833): the results and
    /// `{"timings": [{"index", "command", "ms", "profile"?}], "total_ms"}`, with `profile` the
    /// kernel's share of each command ([`timing`]). `each` is called as in
    /// [`Session::run_script_each`].
    pub fn run_script_timed(&mut self, script: &Value, profile: bool, each: &mut dyn FnMut(usize, &Value)) -> Result<(Vec<Value>, Value)> {
        let (results, timings) = self.run_script_with(script, Some(profile), each)?;
        Ok((results, timings.unwrap_or(Value::Null)))
    }

    fn run_script_with(&mut self, script: &Value, profile: Option<bool>, each: &mut dyn FnMut(usize, &Value)) -> Result<(Vec<Value>, Option<Value>)> {
        let run = self.run_script_kept(script, profile, each)?;
        match run.failure {
            Some(f) => Err(f.into_error()),
            None => Ok((run.results, run.timings)),
        }
    }

    /// [`Session::run_script_each`], timing each command as [`Session::run_script_timed`] does
    /// when `profile` is given, that keeps what ran when a step fails (#19964): the results of
    /// the steps before it, the timings of those and of the failing one, and the failure. Only a
    /// script that is not a list of steps is an error.
    pub fn run_script_kept(&mut self, script: &Value, profile: Option<bool>, each: &mut dyn FnMut(usize, &Value)) -> Result<ScriptRun> {
        self.run_script_checked(script, profile, &mut |_, i, r| {
            each(i, r);
            Ok(())
        })
    }

    /// [`Session::run_script_kept`], where `each` also gets the session and can refuse a step that
    /// worked: its error is the step's failure, which ends the run as a failing command does. The
    /// command line stops on a warning of a file a script imports with it (#45012).
    pub fn run_script_checked(
        &mut self,
        script: &Value,
        profile: Option<bool>,
        each: &mut dyn FnMut(&mut Session, usize, &Value) -> Result<()>,
    ) -> Result<ScriptRun> {
        let list = script_steps(script)?;
        let mut results = Vec::new();
        let mut steps = Vec::new();
        let mut failure = None;
        let clock = timing::Clock::start();
        for (i, c) in list.iter().enumerate() {
            let Some(id) = c.get("command").or_else(|| c.get("id")).and_then(Value::as_str) else {
                failure = Some(StepFailure { index: i, command: None, error: EngineError::Other("missing `command`".into()) });
                break;
            };
            let mut run = || script_step_params(script, c).and_then(|p| self.execute(id, &p));
            let r = match profile {
                Some(profile) => {
                    let (r, step) = timing::time(profile, run);
                    steps.push(step.to_json(i, id));
                    r
                }
                None => run(),
            };
            match r.and_then(|r| each(self, i, &r).map(|()| r)) {
                Ok(r) => results.push(r),
                Err(error) => {
                    failure = Some(StepFailure { index: i, command: Some(id.to_string()), error });
                    break;
                }
            }
        }
        let timings = profile.map(|_| serde_json::json!({"timings": steps, "total_ms": timing::round_ms(clock.ms())}));
        Ok(ScriptRun { results, timings, failure })
    }
}

/// What [`Session::run_script_kept`] ran.
#[derive(Debug)]
pub struct ScriptRun {
    /// The result of each step that worked, in order.
    pub results: Vec<Value>,
    /// When timed: `{"timings": [{"index", "command", "ms", "profile"?}], "total_ms"}`, the
    /// failing step's time included.
    pub timings: Option<Value>,
    /// The step that failed, which ended the run; `None` when every step worked.
    pub failure: Option<StepFailure>,
}

/// The step a script stopped at.
#[derive(Debug)]
pub struct StepFailure {
    /// The step's index, from 0.
    pub index: usize,
    /// The command it named; `None` when it named none.
    pub command: Option<String>,
    /// Its error.
    pub error: EngineError,
}

impl StepFailure {
    /// `{"step": its number from 1, "command"?, "error": the error's words}`.
    pub fn to_json(&self) -> Value {
        let mut v = serde_json::json!({"step": self.index + 1, "error": self.error.to_string()});
        if let (Some(o), Some(c)) = (v.as_object_mut(), &self.command) {
            o.insert("command".into(), Value::String(c.clone()));
        }
        v
    }

    /// The error a script that stops here returns, named after the step, as it always was.
    pub fn into_error(self) -> EngineError {
        match self.command {
            Some(id) => EngineError::Other(format!("step {} ({id}): {}", self.index + 1, self.error)),
            None => EngineError::Other(format!("script step {}: {}", self.index + 1, self.error)),
        }
    }
}

/// A step's `params`: an object, or null when it has none. Commands read named parameters, so
/// text or a list would run the command as if it were given none.
pub fn step_params(step: &Value) -> Result<Value> {
    match step.get("params") {
        None | Some(Value::Null) => Ok(Value::Null),
        Some(p @ Value::Object(_)) => Ok(p.clone()),
        Some(_) => Err(EngineError::Other("`params` must be an object".into())),
    }
}

/// Step `step` of `script`'s `params`, as [`step_params`] reads them, with what the script's
/// `about` says about its steps: a `timeline.add` step that names no `format` gets the script's
/// `about.format` (and `about.format_pending`), so its feature gets the format steps a design of
/// that format gets as it opens (#34235). The engine's and the app's `engine.script` read their
/// steps' parameters here; a batch has no `about`, so it reads them as [`step_params`] does.
pub fn script_step_params(script: &Value, step: &Value) -> Result<Value> {
    let mut params = step_params(step)?;
    if let Some(id) = step.get("command").or_else(|| step.get("id")).and_then(Value::as_str) {
        cmd::recorded_step_params(script, id, &mut params);
    }
    Ok(params)
}

/// A script's steps: the JSON array itself, or the `commands` array of an object; at most 100 000.
pub fn script_steps(script: &Value) -> Result<&Vec<Value>> {
    let list = match script {
        Value::Array(a) => a,
        Value::Object(o) => {
            o.get("commands").and_then(Value::as_array).ok_or_else(|| EngineError::Other("script: missing `commands` array".into()))?
        }
        _ => return Err(EngineError::Other("script must be a JSON array or {\"commands\": [...]}".into())),
    };
    if list.len() > 100_000 {
        return Err(EngineError::Other("script too long".into()));
    }
    Ok(list)
}

/// Whether any feature is a component pattern. Only a Pattern can be one, so the id lookup
/// behind `is_component_pattern` runs for Patterns alone, not for every feature. The answer is
/// the same: another feature answers yes only when the first feature holding its id is a
/// component Pattern, and that Pattern is looked up itself.
fn has_component_pattern(doc: &solidcraft_doc::Document) -> bool {
    doc.features.iter().any(|f| {
        matches!(f.kind, solidcraft_doc::FeatureKind::Pattern { .. }) && {
            #[cfg(test)]
            refresh_pattern_tests::count_check();
            doc.is_component_pattern(f.id)
        }
    })
}

/// `doc` with the copies its Patterns of components made laid out again
/// ([`solidcraft_doc::reconcile_component_patterns`]), those in `keep` (placed by a joint) left
/// where they are. `None` when that changes nothing or cannot be worked out.
fn reconciled_component_patterns(
    doc: &solidcraft_doc::Document,
    state: &solidcraft_doc::ModelState,
    keep: &std::collections::BTreeSet<u64>,
) -> Option<solidcraft_doc::Document> {
    let mut next = doc.clone();
    solidcraft_doc::reconcile_component_patterns(&mut next, state).ok()?;
    if !keep.is_empty() {
        let kept: std::collections::HashMap<u64, _> = doc.occurrences.iter().filter(|o| keep.contains(&o.id)).map(|o| (o.id, o.transform)).collect();
        for occ in &mut next.occurrences {
            if let Some(at) = kept.get(&occ.id) {
                occ.transform = *at;
            }
        }
    }
    (next != *doc).then_some(next)
}

#[cfg(test)]
mod browser_find_tests;
#[cfg(test)]
mod computed_commands_tests;
#[cfg(test)]
mod extent_tests;
#[cfg(test)]
mod format_test_util;
#[cfg(test)]
mod measure_centre_tests;
#[cfg(test)]
mod own_kernel_tests;
#[cfg(test)]
mod refresh_pattern_tests;
#[cfg(test)]
mod snap_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod thread_tests;
#[cfg(test)]
mod world_placement_cache_tests;

/// Per sketch feature: its parameter-driven dimensions' values (see [`own_values`]).
pub(crate) type SketchValues = std::collections::BTreeMap<u64, std::collections::BTreeMap<String, f64>>;

/// What a value edit does with a sketch whose constraints the new values make conflict
/// ([`Session::settle_value_edit_as`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Unsolvable {
    /// Refuse the edit, leaving the values as they were: a parameter edit.
    Refuse,
    /// Go ahead; the sketch keeps its last solved shape: a configuration switch (#28994).
    Keep,
}

/// What each drawing dimension last read, by drawing and dimension.
pub(crate) type DimensionValues = std::collections::BTreeMap<(u64, u64), f64>;

/// A design as its file holds it: `doc` with what is hidden in it and what its dimensions last read.
/// `live` with what a computation that began at `start` and ended at `ran` hid (in `ran`, not
/// in `start`) or showed (in `start`, not in `ran`). Sets keep this linear in the lists' length.
fn merge_hidden<T: Eq + std::hash::Hash + Clone>(live: &mut Vec<T>, start: &[T], ran: &[T]) {
    if start == ran {
        return;
    }
    use std::collections::HashSet;
    let (started, kept): (HashSet<&T>, HashSet<&T>) = (start.iter().collect(), ran.iter().collect());
    live.retain(|item| !started.contains(item) || kept.contains(item));
    let have: HashSet<&T> = live.iter().collect();
    let hid: Vec<T> = ran.iter().filter(|item| !started.contains(item) && !have.contains(item)).cloned().collect();
    live.extend(hid);
}

/// What a computation that began at `start` and ended at `ran` changed of the sketches, origin
/// items, joints, profiles, dimensions, locks and Isolate, on top of `live`'s own.
/// [`Session::accept_computed`] merges the hidden bodies, placements, folders and opacity itself.
fn merge_view(live: &mut Visibility, start: &Visibility, ran: Visibility) {
    merge_hidden(&mut live.hidden_origin, &start.hidden_origin, &ran.hidden_origin);
    // A worker moving only the paths must not undo an explicit Show or Hide in the live view.
    let flags = |v: &Visibility, id: u64| (v.hidden_sketches.contains(&id), v.shown_sketches.contains(&id));
    let moved: std::collections::HashSet<u64> = [&start.hidden_sketches, &start.shown_sketches, &ran.hidden_sketches, &ran.shown_sketches]
        .into_iter()
        .flatten()
        .chain(start.hidden_sketch_copies.keys())
        .chain(ran.hidden_sketch_copies.keys())
        .copied()
        .filter(|id| {
            let old = flags(start, *id);
            old != flags(&ran, *id)
                || (start.hidden_sketch_copies.get(id) != ran.hidden_sketch_copies.get(id)
                    && old == flags(live, *id)
                    && start.hidden_sketch_copies.get(id) == live.hidden_sketch_copies.get(id))
        })
        .collect();
    live.placement_orders.merge(&start.placement_orders, ran.placement_orders);
    live.hidden_sketches.retain(|id| !moved.contains(id));
    live.hidden_sketch_copies.retain(|id, _| !moved.contains(id));
    live.hidden_sketch_copies.extend(ran.hidden_sketch_copies.into_iter().filter(|(id, _)| moved.contains(id)));
    live.shown_sketches.retain(|id| !moved.contains(id));
    live.hidden_sketches.extend(ran.hidden_sketches.iter().filter(|id| moved.contains(id)));
    live.shown_sketches.extend(ran.shown_sketches.iter().filter(|id| moved.contains(id)));
    merge_hidden(&mut live.hidden_joints, &start.hidden_joints, &ran.hidden_joints);
    merge_hidden(&mut live.hidden_routes, &start.hidden_routes, &ran.hidden_routes);
    merge_hidden(&mut live.shown_component_origins, &start.shown_component_origins, &ran.shown_component_origins);
    merge_hidden(&mut live.hidden_profiles, &start.hidden_profiles, &ran.hidden_profiles);
    merge_hidden(&mut live.shown_dimensions, &start.shown_dimensions, &ran.shown_dimensions);
    merge_hidden(&mut live.locked_bodies, &start.locked_bodies, &ran.locked_bodies);
    if ran.swapped != start.swapped {
        live.swapped = ran.swapped;
    }
    if ran.origin_hidden != start.origin_hidden {
        live.origin_hidden = ran.origin_hidden;
    }
    // Isolate going on or off in the computation is its own. Names inside the record follow the
    // computation's renames while this session has left the record as it was.
    if ran.before_isolate.is_some() != start.before_isolate.is_some() || live.before_isolate == start.before_isolate {
        live.before_isolate = ran.before_isolate;
    }
}

/// A later undo snapshot `step` of a computation that began at `start`, with `live`'s changes since:
/// what [`merge_view`] merges, here. The hidden bodies and occurrences, folders, joint origins and
/// the opacity stay the computation's: `accept_computed` rebases those, by the names it gave them.
/// Pinned by `a_hide_made_while_commands_computed_stays_in_each_undo_step`.
fn rebase_view(step: &mut Visibility, live: &Visibility, start: &Visibility) {
    let ran = step.clone();
    let mut view = live.clone();
    merge_view(&mut view, start, ran.clone());
    merge_hidden(&mut view.hidden_weld_symbols, &start.hidden_weld_symbols, &ran.hidden_weld_symbols);
    let Visibility { hidden_bodies, hidden_occurrences, disabled_occurrences, hidden_folders, hidden_joint_origins, opacity, .. } = ran;
    *step = Visibility { hidden_bodies, hidden_occurrences, disabled_occurrences, hidden_folders, hidden_joint_origins, opacity, ..view };
}

/// A computation's undo snapshot `step` (which began at `start`) with `live`'s changes since:
/// `live`, with what the computation had hid or showed by that step.
fn rebase_hidden<T: Eq + std::hash::Hash + Clone>(step: &mut Vec<T>, live: &[T], start: &[T]) {
    let mut rebased = live.to_vec();
    merge_hidden(&mut rebased, start, step);
    *step = rebased;
}

pub(crate) fn as_saved<'a>(doc: &'a Document, visibility: &Visibility, dimension_values: &DimensionValues) -> std::borrow::Cow<'a, Document> {
    if visibility.is_empty() && dimension_values.is_empty() {
        return std::borrow::Cow::Borrowed(doc);
    }
    let mut copy = doc.clone();
    if !visibility.is_empty() {
        copy.set_visibility(visibility.clone());
    }
    copy.keep_last_good(dimension_values);
    std::borrow::Cow::Owned(copy)
}

/// Where the points placed by parameters are (`SPoint::exprs`), by id.
fn placed_points(sk: &solidcraft_sketch::Sketch) -> std::collections::BTreeMap<String, (f64, f64)> {
    sk.points.iter().filter(|p| p.exprs.is_some()).map(|p| (p.id.clone(), (p.pos.x, p.pos.y))).collect()
}

/// The values of a sketch's driving dimensions that come from parameters: what a value edit
/// changes in it (as opposed to geometry it projects or links from upstream).
fn own_values(sk: &solidcraft_sketch::Sketch) -> std::collections::BTreeMap<String, f64> {
    let mut values: std::collections::BTreeMap<_, _> = sk
        .constraints
        .iter()
        .filter(|c| c.param.is_some() && !c.driven)
        .filter_map(|c| {
            let v = match c.kind {
                solidcraft_sketch::ConstraintKind::OffsetDistance { value, reverse, .. } => {
                    if reverse {
                        -value
                    } else {
                        value
                    }
                }
                _ => c.kind.value()?,
            };
            Some((c.id.clone(), v))
        })
        .collect();
    // 3D dimensions, and 3D points placed by expressions (#10608).
    for c in &sk.wire_constraints {
        match &c.kind {
            solidcraft_sketch::WireConstraintKind::Fix { at, exprs: Some(_), .. } => {
                values.extend([(format!("{}.x", c.id), at.x), (format!("{}.y", c.id), at.y), (format!("{}.z", c.id), at.z)]);
            }
            k if c.param.is_some() && !c.driven => values.extend(k.value().map(|v| (c.id.clone(), v))),
            _ => {}
        }
    }
    for p in &sk.patterns {
        use solidcraft_sketch::SketchPatternKind;
        let inputs = match &p.kind {
            SketchPatternKind::Circular { count, angle, .. } => vec![("count", *count as f64), ("angle", *angle)],
            SketchPatternKind::Rectangular { count, spacing, count2, spacing2, row, row2, .. } => {
                // A direction set by an extent or a spacing list (#23878) has no count or spacing
                // expression of its own: what its row came to is what a parameter changes in it.
                for (k, row, count, spacing) in [("row", row, count, spacing), ("row2", row2, count2, spacing2)] {
                    if !row.distance.is_default() {
                        values.insert(format!("{}.{k}.count", p.id), *count as f64);
                        values.insert(format!("{}.{k}.spacing", p.id), *spacing);
                        values.extend(row.offsets.iter().enumerate().map(|(i, offset)| (format!("{}.{k}.offset{i}", p.id), *offset)));
                    }
                }
                vec![("count", *count as f64), ("spacing", *spacing), ("count2", *count2 as f64), ("spacing2", *spacing2)]
            }
        };
        for (key, value) in inputs {
            if p.expressions.contains_key(key) || (key == "count" && p.count_expression.is_some()) {
                values.insert(format!("{}.{}", p.id, key), value);
            }
        }
    }
    values
}

/// Format the refusal error for a sketch whose own parameter values make its constraints conflict.
fn sketch_conflict_error(
    doc: &solidcraft_doc::Document,
    name: &str,
    before: &std::collections::BTreeMap<String, f64>,
    solved_before: Option<&solidcraft_sketch::Sketch>,
    sketch: &solidcraft_sketch::Sketch,
    report: &solidcraft_sketch::SolveReport,
) -> EngineError {
    if !report.folded.is_empty()
        && let Some(was) = solved_before.filter(|was| placed_points(was) == placed_points(sketch))
        && let Some(why) = cmd::round_too_large(doc, was, sketch)
    {
        return EngineError::Other(format!("sketch `{name}`: {why}; the values were not changed"));
    }
    let mut report = report.clone();
    let now = own_values(sketch);
    let changed: Vec<String> =
        sketch.constraints.iter().filter(|c| now.get(&c.id).is_some_and(|v| before.get(&c.id) != Some(v))).map(|c| c.id.clone()).collect();
    let probed = if changed.is_empty() { Vec::new() } else { cmd::conflict_probe(sketch, &changed) };
    if !probed.is_empty() && report.folded.is_empty() {
        report.failing = sketch.constraints.iter().filter(|c| changed.contains(&c.id) || probed.contains(&c.id)).map(|c| c.id.clone()).collect();
    }
    // Another driving dimension in the conflict is what the person changes next (#34270).
    let expr_of = |name: &str| doc.param(name).map(|p| p.expr.clone());
    let anchored = if report.folded.is_empty() { cmd::held_in_conflict(sketch, &report.failing) } else { String::new() };
    let held = cmd::dimensions_holding(sketch, &changed, &report.failing, before, &expr_of);
    let why = report.failure(|f| match held {
        Some(held) => format!("its constraints would conflict ({f}): {held}{anchored}"),
        None => format!("its constraints would conflict ({f}){anchored}"),
    });
    EngineError::Other(format!("sketch `{name}`: {why}; the values were not changed"))
}

/// Whether `plane` resolves from origin/datum planes and expressions alone, without upstream bodies.
fn plane_is_self_contained(plane: &solidcraft_doc::PlaneRef) -> bool {
    use solidcraft_doc::PlaneRef;
    match plane {
        PlaneRef::Origin { .. } | PlaneRef::Custom { .. } | PlaneRef::Datum { .. } | PlaneRef::Placed { .. } => true,
        PlaneRef::AtAngle { line: Some(_), .. } | PlaneRef::AtAngle { pivot: Some(_), .. } => false,
        PlaneRef::Offset { base, .. } | PlaneRef::AtAngle { base, .. } | PlaneRef::Flipped { base, .. } => plane_is_self_contained(base),
        _ => false,
    }
}

/// Whether `sketch` has any value-driven input that `settle_value_edit_as` inspects.
fn sketch_has_value_inputs(sketch: &solidcraft_sketch::Sketch) -> bool {
    sketch.constraints.iter().any(|c| c.param.is_some() && !c.driven) || !sketch.wire_constraints.is_empty() || !sketch.patterns.is_empty()
}

/// Parameter names that are driven sketch dimensions or joints' named values, or transitively
/// depend on one: a rebuild or a joint solve can still change them.
fn driven_affected_params(doc: &solidcraft_doc::Document) -> std::collections::HashSet<String> {
    if !doc.has_driven_params() && !doc.has_joint_value_params() {
        return std::collections::HashSet::new();
    }
    let mut affected: std::collections::HashSet<String> =
        doc.driven_params().into_iter().map(|d| d.name).chain(doc.joint_value_params().into_iter().map(|p| p.name)).collect();
    let defs = doc.param_defs();
    let mut readers: std::collections::HashMap<String, Vec<&str>> = std::collections::HashMap::new();
    for def in &defs {
        for r in solidcraft_doc::expr::references(&def.expr) {
            readers.entry(r).or_default().push(&def.name);
        }
    }
    let mut pending: Vec<String> = affected.iter().cloned().collect();
    while let Some(changed) = pending.pop() {
        for reader in readers.get(&changed).into_iter().flatten() {
            if affected.insert((*reader).to_string()) {
                pending.push((*reader).to_string());
            }
        }
    }
    affected
}

/// Whether a sketch feature or its plane references any parameter in `names`.
fn sketch_touches_params(f: &solidcraft_doc::Feature, sketch: &solidcraft_sketch::Sketch, names: &std::collections::HashSet<String>) -> bool {
    if sketch.dimension_params().into_iter().any(|p| names.contains(p)) {
        return true;
    }
    if f.kind.expressions().into_iter().flat_map(solidcraft_doc::expr::references).any(|r| names.contains(&r)) {
        return true;
    }
    sketch
        .points
        .iter()
        .filter_map(|p| p.exprs.as_deref())
        .flat_map(|e| e.x.iter().chain(&e.y))
        .flat_map(|e| solidcraft_doc::expr::references(e))
        .any(|r| names.contains(&r))
}

/// Whether a saved file is the current design or one of its linked components.
pub fn session_uses_file(session: &Session, path: &str) -> bool {
    cmd::file_library_uses_file(session, path)
}

/// Capabilities are fixed at registration; availability is live device/host state.
fn image_host_availability(host: Option<&render::job::ImageHost>, expected: &render::ExecutorId) -> render::Availability {
    match host.map(render::job::ImageHost::descriptor) {
        Some(Ok(current)) if current.id == *expected => current.availability,
        Some(Ok(_)) => render::Availability::Unavailable { reason: "image executor identity changed after registration".into() },
        Some(Err(error)) => render::Availability::Unavailable { reason: format!("image executor status unavailable: {error}") },
        None => render::Availability::Unavailable { reason: "image host is unavailable".into() },
    }
}

/// Only the host compares generation order internally, to identify historical
/// candidate tokens. Plugin clients continue to compare complete tokens for equality.
fn design_revision_generation(token: &str) -> Option<(&str, u64)> {
    if token.len() > 128 {
        return None;
    }
    let (epoch, generation) = token.split_once(':')?;
    if epoch.len() != 32
        || !epoch.bytes().all(|byte| byte.is_ascii_hexdigit())
        || generation.is_empty()
        || generation.len() > 20
        || !generation.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    Some((epoch, generation.parse().ok()?))
}

/// The design a step of the editor's history is restored to, and the one the editor closes on:
/// `step` with the history marker, and the poses the marker's rollback solved, of the design the
/// editor was opened on. `source` is the editor's own rollback of `original`. What changed since
/// (the parameters, and what follows them) is not part of the editor's edit, so it stays with
/// the step (#9223, #38464).
fn restored_editor_document(original: &Arc<Document>, source: &Arc<Document>, step: &Arc<Document>) -> Arc<Document> {
    use std::collections::BTreeMap;
    if Arc::ptr_eq(step, source) || **step == **source {
        return original.clone();
    }
    let mut design = (**step).clone();
    design.marker = original.marker;
    design.next_id = design.next_id.max(original.next_id);
    let rolled: BTreeMap<_, _> = source.occurrences.iter().map(|o| (o.id, o)).collect();
    let before: BTreeMap<_, _> = original.occurrences.iter().map(|o| (o.id, o)).collect();
    for o in &mut design.occurrences {
        if let (Some(rolled), Some(before)) = (rolled.get(&o.id), before.get(&o.id))
            && o.transform == rolled.transform
            && o.base_transform == rolled.base_transform
            && o.expressed_moves == rolled.expressed_moves
        {
            o.transform = before.transform;
            o.base_transform = before.base_transform;
            o.expressed_moves.clone_from(&before.expressed_moves);
        }
    }
    let rolled: BTreeMap<_, _> = source.assembly.joints.iter().map(|j| (j.id, j)).collect();
    let before: BTreeMap<_, _> = original.assembly.joints.iter().map(|j| (j.id, j)).collect();
    for j in &mut design.assembly.joints {
        if let (Some(rolled), Some(before)) = (rolled.get(&j.id), before.get(&j.id)) {
            put_back(&mut j.values, &rolled.values, &before.values);
            put_back(&mut j.captured, &rolled.captured, &before.captured);
            put_back(&mut j.exprs.values, &rolled.exprs.values, &before.exprs.values);
            put_back(&mut j.base_values, &rolled.base_values, &before.base_values);
            put_back(&mut j.base_exprs, &rolled.base_exprs, &before.base_exprs);
            put_back(&mut j.offset, &rolled.offset, &before.offset);
            put_back(&mut j.angle, &rolled.angle, &before.angle);
        }
    }
    let rolled: BTreeMap<_, _> = source.assembly.links.iter().map(|l| ((l.a, l.ia, l.b, l.ib), l)).collect();
    let before: BTreeMap<_, _> = original.assembly.links.iter().map(|l| ((l.a, l.ia, l.b, l.ib), l)).collect();
    for l in &mut design.assembly.links {
        let key = (l.a, l.ia, l.b, l.ib);
        if let (Some(rolled), Some(before)) = (rolled.get(&key), before.get(&key)) {
            put_back(&mut l.ratio, &rolled.ratio, &before.ratio);
            put_back(&mut l.lift, &rolled.lift, &before.lift);
        }
    }
    Arc::new(design)
}

/// `now` as it was in `original`, where nothing changed it since the rollback `rolled`.
fn put_back<T: Clone + PartialEq>(now: &mut T, rolled: &T, original: &T) {
    if *now == *rolled {
        now.clone_from(original);
    }
}

/// The versions of a design that parameter commands (`parameters.change`, `.rename`, `.delete`, ...)
/// led from one to the next, with nothing else changed between them: whether an open feature
/// editor's design changed only in its parameters (#38464). What those commands change besides the
/// parameter list (a feature's own input, a sketch solved again, a name in an expression) cannot
/// be told from another edit by its content. Weak, so no version is kept alive.
#[derive(Clone, Debug, Default)]
pub(crate) struct ParameterEdits(Vec<std::sync::Weak<Document>>);

impl ParameterEdits {
    fn holds(&self, doc: &Arc<Document>) -> bool {
        self.0.iter().any(|known| std::sync::Weak::as_ptr(known) == Arc::as_ptr(doc))
    }

    /// A parameter command took the design from `before` to `after`, the same one when it was
    /// refused or changed nothing.
    fn note(&mut self, before: &Arc<Document>, after: &Arc<Document>) {
        if !self.holds(before) {
            self.0 = vec![Arc::downgrade(before)];
        }
        if Arc::ptr_eq(before, after) {
            return;
        }
        self.0.retain(|known| known.strong_count() > 0);
        self.0.push(Arc::downgrade(after));
    }

    /// Whether only parameter commands (and Undo or Redo of them) lie between `a` and `b`.
    fn connect(&self, a: &Arc<Document>, b: &Arc<Document>) -> bool {
        self.holds(a) && self.holds(b)
    }
}

/// Whether a joint solve moved a part: the same occurrences, each placed further than the
/// rounding a solve leaves (a loop solve keeps its loops closed to a few nanometres). Comparing
/// exactly saw that rounding as a move and evaluated the model three times more for it (#29937).
/// Every other field is compared exactly, and named, so a new one has to be decided on here.
fn joint_solve_moved(before: &[solidcraft_doc::Occurrence], after: &[solidcraft_doc::Occurrence]) -> bool {
    before.len() != after.len()
        || before.iter().zip(after).any(|(a, b)| {
            let solidcraft_doc::Occurrence { id, component, parent, name, transform: _, base_transform, grounded, bom_type, expressed_moves } = a;
            *id != b.id
                || *component != b.component
                || *parent != b.parent
                || *name != b.name
                || *base_transform != b.base_transform
                || *grounded != b.grounded
                || *bom_type != b.bom_type
                || *expressed_moves != b.expressed_moves
                || solidcraft_doc::joints::placement_moved(&a.transform, &b.transform)
        })
}

/// Whether two designs differ at most in their features. Every field is named, so a new one has
/// to be decided on here.
fn same_but_features(a: &Document, b: &Document) -> bool {
    let Document {
        load_warnings: _,
        faces_renumbered: _,
        pieces_named_before: _,
        rounds_named_before: _,
        unstitch_names_unsettled: _,
        renamed_faces: _,
        pieces_never_asked: _,
        tangents_estimated: _,
        unsure_picks: _,
        threads_as_symbols,
        joins_saved_as_one: _,
        weld_touches: _,
        beads_rebuilt,
        copied_bodies: _,
        body_origins: _,
        body_name_log: _,
        param_name_log: _,
        remade_log: _,
        newer_file: _,
        render,
        format,
        format_pending,
        name,
        units,
        certify_geometry,
        runs_on,
        metadata,
        params,
        text_params,
        user_parameter_groups,
        features: _,
        marker,
        next_id,
        reserved_body_names,
        first_box_picks,
        components,
        occurrences,
        assembly,
        cable_routes,
        sheet,
        plastic,
        parts,
        weld_parts,
        gears,
        links,
        configs,
        favorites,
        canvases,
        point_clouds,
        param_comments,
        materials,
        file_materials,
        kept_faces,
        kept_pieces,
        print_faces,
        plugin_screens,
        collision_shapes,
        body_visual_styles,
        edgeless_bodies,
        triangle_edge_bodies,
        massless_bodies,
        body_masses,
        user_materials,
        material_contacts,
        appearances,
        identification,
        body_components,
        body_offsets,
        browser_groups,
        timeline_groups,
        browser_order,
        named_views,
        named_selections,
        measurements,
        home_view,
        saved_sections,
        notes,
        annotations,
        welds,
        weld_standard,
        weld_bodies,
        weld_symbol_look,
        weld_execution_class,
        weld_procedures,
        bend_notes,
        design_notes,
        visibility,
        hidden_sketch_copies,
        placed_after,
        placement_orders,
        weld_sequence,
        drawings,
        next_component_color_index,
        plane_extents,
        view_frame,
        plugin_data,
        plugin_data_omissions,
        markup_images,
        linked_bodies_left_out,
        container_generator,
        kernel,
        kept_on_solidcore,
        // The names of deleted features change only with the features.
        deleted_feature_names: _,
    } = a;
    *plugin_data == b.plugin_data
        && *plugin_data_omissions == b.plugin_data_omissions
        && *markup_images == b.markup_images
        && *linked_bodies_left_out == b.linked_bodies_left_out
        && *container_generator == b.container_generator
        && *kernel == b.kernel
        && *kept_on_solidcore == b.kept_on_solidcore
        && *render == b.render
        && *format == b.format
        && *format_pending == b.format_pending
        && *name == b.name
        && *units == b.units
        && *certify_geometry == b.certify_geometry
        && *threads_as_symbols == b.threads_as_symbols
        && *runs_on == b.runs_on
        && *metadata == b.metadata
        && *params == b.params
        && *text_params == b.text_params
        && *user_parameter_groups == b.user_parameter_groups
        && *marker == b.marker
        && *next_id == b.next_id
        && *reserved_body_names == b.reserved_body_names
        && *first_box_picks == b.first_box_picks
        && *components == b.components
        && *occurrences == b.occurrences
        && *assembly == b.assembly
        && *cable_routes == b.cable_routes
        && *sheet == b.sheet
        && *plastic == b.plastic
        && *parts == b.parts
        && *weld_parts == b.weld_parts
        && *gears == b.gears
        && *links == b.links
        && *configs == b.configs
        && *favorites == b.favorites
        && *canvases == b.canvases
        && *point_clouds == b.point_clouds
        && *param_comments == b.param_comments
        && *materials == b.materials
        && *file_materials == b.file_materials
        && *kept_faces == b.kept_faces
        && *kept_pieces == b.kept_pieces
        && *print_faces == b.print_faces
        && *plugin_screens == b.plugin_screens
        && *collision_shapes == b.collision_shapes
        && *body_visual_styles == b.body_visual_styles
        && *edgeless_bodies == b.edgeless_bodies
        && *triangle_edge_bodies == b.triangle_edge_bodies
        && *massless_bodies == b.massless_bodies
        && *body_masses == b.body_masses
        && *user_materials == b.user_materials
        && *material_contacts == b.material_contacts
        && *appearances == b.appearances
        && *identification == b.identification
        && *body_components == b.body_components
        && *body_offsets == b.body_offsets
        && *browser_groups == b.browser_groups
        && *timeline_groups == b.timeline_groups
        && *browser_order == b.browser_order
        && *named_views == b.named_views
        && *named_selections == b.named_selections
        && *measurements == b.measurements
        && *home_view == b.home_view
        && *saved_sections == b.saved_sections
        && *notes == b.notes
        && *annotations == b.annotations
        && *welds == b.welds
        && *beads_rebuilt == b.beads_rebuilt
        && *weld_standard == b.weld_standard
        && *weld_bodies == b.weld_bodies
        && *weld_symbol_look == b.weld_symbol_look
        && *weld_execution_class == b.weld_execution_class
        && *weld_procedures == b.weld_procedures
        && *bend_notes == b.bend_notes
        && *design_notes == b.design_notes
        && *visibility == b.visibility
        && *hidden_sketch_copies == b.hidden_sketch_copies
        && *placed_after == b.placed_after
        && *placement_orders == b.placement_orders
        && *weld_sequence == b.weld_sequence
        && *drawings == b.drawings
        && *next_component_color_index == b.next_component_color_index
        && *plane_extents == b.plane_extents
        && *view_frame == b.view_frame
}

/// The thin extrudes on sketch `sketch` follow its patterns' copies when a pattern makes a
/// different number of them (#30887): `before` is the patterns as they were, `after` the sketch
/// now. A wall that ran along every copy of a pattern's curve (or along that curve itself, when
/// the pattern had no copies) runs along each copy made now as well; the copies no longer made
/// leave it, instead of failing on an unknown curve. A wall that would follow none keeps its
/// curves, and its error names the one missing.
pub(crate) fn follow_thin_copies(
    features: &mut solidcraft_doc::Features,
    sketch: u64,
    before: &[solidcraft_sketch::SketchPattern],
    after: &solidcraft_sketch::Sketch,
) {
    // The features are taken mutably only where one is such a wall: without one the design goes on
    // sharing them with the undo step before it (#34422 review). Pinned by
    // `following_pattern_copies_leaves_features_shared_without_a_wall_on_the_sketch`.
    let on_sketch: Vec<usize> = features
        .iter()
        .enumerate()
        .filter(|(_, f)| matches!(&f.kind, solidcraft_doc::FeatureKind::Extrude { sketch: on, thin: Some(_), .. } if on.0 == sketch))
        .map(|(i, _)| i)
        .collect();
    for i in on_sketch {
        let Some(f) = features.get_mut(i) else { continue };
        let solidcraft_doc::FeatureKind::Extrude { sketch: on, thin: Some(thin), .. } = &mut f.kind else { continue };
        if on.0 != sketch {
            continue;
        }
        let mut curves = thin.curves.clone();
        for old in before {
            let Some(new) = after.patterns.iter().find(|p| p.id == old.id) else { continue };
            // The pattern's own curves, in the order each copy lists its copies of them.
            let seeds: Vec<&String> = old.entities.iter().filter(|id| after.curve_index(id).is_some()).collect();
            let slots = old.instances.iter().chain(&new.instances).map(|i| i.curves.len()).max().unwrap_or(0);
            for slot in 0..slots {
                let followed = if old.instances.is_empty() {
                    seeds.get(slot).is_some_and(|seed| thin.curves.contains(seed))
                } else {
                    old.instances.iter().all(|i| i.curves.get(slot).is_some_and(|c| thin.curves.contains(c)))
                };
                if followed {
                    for c in new.instances.iter().filter_map(|i| i.curves.get(slot)) {
                        if !curves.contains(c) {
                            curves.push(c.clone());
                        }
                    }
                }
            }
        }
        let copied = |c: &String| before.iter().any(|p| p.instances.iter().any(|i| i.curves.contains(c)));
        let kept: Vec<String> = curves.into_iter().filter(|c| after.curve_index(c).is_some() || !copied(c)).collect();
        if !kept.is_empty() {
            thin.curves = kept;
        }
    }
}

/// Store `pins` (sketch, link, vertex name, edge name) on the links they name: a name the link
/// already has stays, and the link is no longer marked `name_dropped`.
pub(crate) fn store_link_names(doc: &mut Document, pins: Vec<(u64, String, Option<String>, Option<String>)>) {
    for (id, link, vertex, edge) in pins {
        let Ok(sk) = doc.sketch_mut(id) else { continue };
        if let Some(l) = sk.links.iter_mut().find(|l| l.id == link) {
            l.vertex_name = l.vertex_name.take().or(vertex);
            l.edge_name = l.edge_name.take().or(edge);
            l.name_dropped = false;
        }
    }
}

/// Shared compile-time input: `docs/plugin-examples/dusk/plugin.json`.
pub const PLUGIN_DUSK_MANIFEST: &str = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/docs/plugin-examples/dusk/plugin.json"));
/// Path for file-based readers of `docs/plugin-examples/dusk/plugin.json`.
pub const PLUGIN_DUSK_MANIFEST_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/plugin-examples/dusk/plugin.json");
/// Shared compile-time input: `docs/plugin-examples/panorama/plugin.json`.
pub const PLUGIN_PANORAMA_MANIFEST: &str = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/docs/plugin-examples/panorama/plugin.json"));
/// Path for file-based readers of `docs/plugin-examples/panorama/plugin.json`.
pub const PLUGIN_PANORAMA_MANIFEST_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/plugin-examples/panorama/plugin.json");

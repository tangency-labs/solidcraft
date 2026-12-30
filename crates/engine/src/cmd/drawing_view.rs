//! `drawing.view.snapshot` (W07, #5866): one orthographic view of the design, worked out and
//! returned without saving anything. It reads the evaluated model and changes nothing.
//!
//! `drawing.view.inspect` and `drawing.view.edit` (W17c, #4816) read and change a saved view of a
//! drawing: each setting with where its value comes from ([`solidcraft_doc::drawing::Drawing::resolve_view`])
//! and where the view sits on its sheet ([`crate::drawing_view::on_sheet`]), and a change as one
//! undo step. Drawing or measuring a view of another configuration evaluates a copy of the design
//! ([`crate::drawing_view::copy_for`]); the design is unchanged.
//!
//! `drawing.view.move` (#4816 E9) drags a saved view across its sheet: a view lined up with its
//! parent keeps to its line, and the views lined up with it follow. One undo step, with no model
//! evaluated.
//!
//! `drawing.view.move_to_sheet` and `drawing.view.copy_to_sheet` (#4816) put a saved view on a
//! sheet: the views lined up with it go with it, and keep their places beside it. A copy is
//! independent of the views it was copied from (Cameron, 2026-10-26). Each lists the views it puts
//! outside the sheet's drawing space and moves none back in (#3875 S5).
//!
//! `drawing.view.base` and `drawing.view.projected` (#4816) make a saved view: a base view of the
//! drawing's design on a sheet, or a view projected from another, lined up with it a gap past its
//! boundary unless placed. Each is one undo step, refused whole by the record's rules, and lists
//! itself when it lies outside the sheet's drawing space. On a diagonal of its parent,
//! `drawing.view.projected` makes a pictorial view, placed apart (#13044): isometric, or dimetric or
//! at three scales of its own as its `axonometry` says, which `drawing.view.edit` changes.
//! `drawing.view.projection_for` (#13044) answers which view a point that far from the parent's
//! centre would make, under the drawing's projection, by the record's one rule, for a preview.
//! `drawing.view.auxiliary` (#13044) makes an auxiliary view: its parent folded toward the side that
//! looks square to an edge or a face the parent shows as a line, read exactly from the model, and
//! saved as that side alone; unfolded beside its parent, a gap past it, unless placed. A section or
//! an auxiliary view placed by default keeps clear of the views already on its sheet, and on it.
//!
//! `drawing.view.flat` (#13030) makes a flat pattern view: one sheet-metal body's flat pattern as
//! `sheet.flat_pattern` reports it, on a sheet, turned a quarter at a time ([`crate::drawing_view::flat`]).
//!
//! What a saved view shows, its `source`, `hide` and `hide_bodies` (#22107), is set when it is made or
//! edited and follows the parent as any setting does. The occurrences and bodies are checked as they
//! are chosen: one deleted or renamed later leaves the view as it is, and it draws what is left ([`crate::drawing_view::measured`]).
//!
//! The view's settings are `doc::drawing_view::ViewSettings`; its basis, scale and map onto
//! paper are `geom::drawing_view`'s. Without a scale it takes the largest preset scale at
//! which the view, centred where it goes, lies inside the sheet's drawing border. Without a
//! position as well, it goes beside or above the title block when that holds it larger than
//! the sheet's centre does (#29386).

use std::collections::BTreeSet;
use std::sync::Arc;

use cad_geom::section_line::{self, LineUp};
use cad_values::Plane;
use cad_values::Vec2;
use serde::Serialize;
use serde_json::{Value, json};
use solidcraft_doc::config::RowKey;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::balloon::Balloon;
use solidcraft_doc::drawing::centre_circle::CentreCircle;
use solidcraft_doc::drawing::centre_line::CentreLine;
use solidcraft_doc::drawing::centre_mark::CentreMark;
use solidcraft_doc::drawing::dimension::{
    AngleLine, CentreEnd, CentrePoint, Dimension, DimensionKind, LabelKind, MAX_DECIMALS, ModelPoint, Reference, reading_label,
};
use solidcraft_doc::drawing::fold::{Axonometry, FoldFor, FoldRefusal, FoldSide, auxiliary_side};
use solidcraft_doc::drawing::gdt::{Controls, FeatureFrame};
use solidcraft_doc::drawing::measure::{self, AngleFrom, LinearDirection, Measured, Reading};
use solidcraft_doc::drawing::note::Note;
use solidcraft_doc::drawing::symbol::PlacedSymbol;
use solidcraft_doc::drawing::thread_lines::{ThreadPiece, ThreadStroke};
use solidcraft_doc::drawing::view::{
    Beside, CutOnly, DetailBoundary, Diagonal, HatchedSection, ResolvedView, SectionCrop, SetBy, Setting, View, ViewKind, ViewLabel, ViewPlace,
    check_hidden_bodies, check_occurrence_paths, check_overlays, check_pose, kept_turn, turn_sin_cos,
};
use solidcraft_doc::drawing::weld::WeldAnnotation;
use solidcraft_doc::drawing::{Owner, SheetSketch};
use solidcraft_doc::drawing_view::{
    Exploded, HiddenBodies, HiddenBody, JointPose, Looking, MAX_OVERLAYS, MAX_POSE_JOINTS, OccurrencePaths, Pose, Shows, StudyStep, TangentEdges,
    ViewConfiguration, ViewDirection, ViewOverrides,
};
use solidcraft_doc::ids;
use solidcraft_geom::cell::{PaperText, Projection};
use solidcraft_geom::drawing_detail::{MIN_WINDOW_MM, Shape, window_fits};
use solidcraft_geom::drawing_sheet::{DrawingBorderProfile, Sheet};
use solidcraft_geom::drawing_view::{Invalid, NamedView, PRESETS, ProjectedSide, Scale};
use solidcraft_geom::paper::{MAX_COORDINATE_MM, MAX_SIDE_MM, Picture};
use solidcraft_geom::prelude::*;
use solidcraft_geom::section::CurveAccuracy;
use solidcraft_geom::{Aabb2, EPS, Similarity2};
use solidcraft_io::paper::MAX_PICTURE_DPI;
use solidcraft_kernel::hlr::Visibility;
use solidcraft_kernel::{affine, planar};
use solidcraft_render::VisualStyle;

use super::CommandSpec;
use crate::drawing_dimension_paper::{BAND_MM, ROW_MM};
use crate::drawing_view::{
    CHORD_RANGE, Choice, Extents, Filter, LeftOut, LineRequest, Lines, NOTHING_CHOSEN, OnSheet, PreparedBodies, Room, ShownSet, Styles, Unmeasured,
    ViewSessions,
};
use crate::params::bad;
use crate::schema::drawing_view::{
    AccuracyResult, AlongParam, AngleFromParam, ArrowSideParam, AuxiliaryMode, AuxiliaryParams, AxonometryParam, BaseParams, BoxResult,
    ChoicesResult, ConfigurationParam, ConfigurationResult, CopyParams, CreateResult, CutOnlyParam, CuttingLineParam, DPI_RANGE, DetailBoundaryParam,
    DetailParams, DrawnJointResult, DrawnRowResult, EditParams, EditResult, ExplodedParam, ExtentsResult, FlatAlignment, FlatAlignmentAxis,
    FlatParams, FromResult, HiddenBodyParam, InspectParams, InspectResult, LabelResult, LabelSet, LineAlignment, LineResult, LinesStatusResult,
    MeasureParam, MeasurementResult, MoveParams, OutsideResult, OverlaysResult, PathSegResult, PictureResult, PieceResult, PlaceParam, PoseParam,
    PoseResult, PositionResult, ProjectedParams, ProjectionForParams, ProjectionForResult, ScaleResult, SceneResult, SectionKindParam, SectionParams,
    SettingResult, SettingsResult, SnapshotParams, SnapshotResult, SourceResult, StandardParams, StandardResult, StudyPoseParam, StudyStepResult,
    ThreadPieceResult, ThreadResult, ToSheetResult, ViewBodyResult, ViewLineParam, ViewMoveParams, ViewMoveResult, ViewParam, ViewResult, ViewSet,
};
use crate::schema::types::Point2;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CMD: &str = "drawing.view.snapshot";
const CONTRACT: TypedContract<SnapshotParams> = TypedContract::new();
const INSPECT: &str = "drawing.view.inspect";
const INSPECT_CONTRACT: TypedContract<InspectParams> = TypedContract::new();
const EDIT: &str = "drawing.view.edit";
const EDIT_CONTRACT: TypedContract<EditParams> = TypedContract::new();
const DRAG: &str = "drawing.view.move";
const DRAG_CONTRACT: TypedContract<ViewMoveParams> = TypedContract::new();
const MOVE: &str = "drawing.view.move_to_sheet";
const MOVE_CONTRACT: TypedContract<MoveParams> = TypedContract::new();
const COPY: &str = "drawing.view.copy_to_sheet";
const COPY_CONTRACT: TypedContract<CopyParams> = TypedContract::new();
const BASE: &str = "drawing.view.base";
const BASE_CONTRACT: TypedContract<BaseParams> = TypedContract::new();
const PROJECTED: &str = "drawing.view.projected";
const PROJECTED_CONTRACT: TypedContract<ProjectedParams> = TypedContract::new();
const PROJECTION_FOR: &str = "drawing.view.projection_for";
const PROJECTION_FOR_CONTRACT: TypedContract<ProjectionForParams> = TypedContract::new();
const AUXILIARY: &str = "drawing.view.auxiliary";
const AUXILIARY_CONTRACT: TypedContract<AuxiliaryParams> = TypedContract::new();
const FLAT: &str = "drawing.view.flat";
const FLAT_CONTRACT: TypedContract<FlatParams> = TypedContract::new();

/// How far from its parent's centre `drawing.view.projection_for` takes a point, either way, in
/// paper millimetres: the most two points of one sheet are apart along an axis.
const MAX_OFFSET_MM: f64 = 2.0 * MAX_SIDE_MM;
const DETAIL: &str = "drawing.view.detail";
const DETAIL_CONTRACT: TypedContract<DetailParams> = TypedContract::new();
const SECTION: &str = "drawing.view.section";
const SECTION_CONTRACT: TypedContract<SectionParams> = TypedContract::new();

const STANDARD: &str = "drawing.view.standard";
const STANDARD_CONTRACT: TypedContract<StandardParams> = TypedContract::new();
/// The most paper gap `drawing.view.standard` takes round its views, in millimetres.
const MAX_STANDARD_GAP_MM: f64 = 1000.0;
/// How much wider the gaps between the standard views are than their gaps to the border and the title
/// block: two views' dimensions meet between them, one view's beside an edge.
const BETWEEN_PER_EDGE: f64 = 2.0;
/// The most of the sheet's width the main view takes when the standard views pick their own scale; chosen by eye
/// from pictures of every sheet size.
const MAX_VIEW_SHARE: f64 = 1.0 / 3.0;
/// How far the standard views shrink, at most, for a row of room to dimension them: down to this share of the scale
/// at which they fit packed together, never below. Chosen by eye from pictures of every sheet size.
const ALLOWED_SHRINK: f64 = 2.0 / 3.0;
/// The gap between the standard views on one axis is at most this many times the gap on the other, so neither
/// looks much emptier; the room that frees goes to the outside gaps. Chosen by eye from pictures of every sheet size.
const MAX_GAP_RATIO: f64 = 2.0;

/// How far a new projected view's boundary is from its parent's, in paper millimetres, until a
/// drawing style gives it; and how far apart the standard views go on a sheet with no room for dimensions.
const DEFAULT_GAP_MM: f64 = 20.0;
/// Two views' unit axes no further apart than this are the same axes ([`seen_by`]): twice the 1e-6 rad by which
/// the camera's Top and Bottom stop short of straight down and up (`Camera::set_view`).
const SAME_AXES: f64 = 2e-6;
/// Why an axonometry is refused on a view that isn't pictorial.
const ONLY_PICTORIAL: &str = "only a pictorial view has an axonometry";
/// Why a region or a border is refused on a view that isn't a detail.
const ONLY_DETAIL: &str = "only a detail view has a region and a border";
/// Why a crop is refused on a view that isn't a section.
const ONLY_SECTION: &str = "only a section view can be cropped";

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Drawing View Snapshot", crate::checked!("drawing.view.snapshot", snapshot))
    .icon("export")
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<SnapshotResult>)
    .params(concat!(
        "view?: front (default), back, top, bottom, left, right, iso (= iso_front_right), iso_front_left, iso_back_right, iso_back_left, {direction, up, origin?}, or {saved: name}, the way the design's named view of that name (view.list) looks now, without its zoom or perspective; ",
        "scale?: \"paper:model\" such as \"1:2\" (default: the largest preset scale at which it keeps the room two rows of dimensions take to the sheet's drawing border); ",
        "position_mm?: [x, y] for the view's centre on the sheet (default the sheet's centre); ",
        "sheet?: {size: {standard: a3} or {custom: {sides_mm: [w, h]}}, orientation?: landscape|portrait, dpi?: 25..2400} (default A3 landscape, 300 dpi); ",
        "visual_style?, reference_style?: visible (default), visible_hidden, shaded, shaded_visible or unlit_visible (assigned colours without lighting, with visible edges); snapshots do not support shaded_visible_hidden; ",
        "reference_hides_model?: false; ",
        "reference_shown_percent?: 0..100, how far the box grows from the model's towards holding its reference parts, each side on its own (0, the default: the model's box; 100: holds them all); ",
        "tangent_edges?: hide (default) or show; ",
        "chord_mm?: 0.001..1 paper mm the lines are sampled at (default 0.01); ",
        "max_error_mm?: the accuracy the lines must certify on paper (refused while a piece is sampled, as the mesh's are, or bounded past it); ",
        "scene?: true adds the lines as a paper scene of the sheet, hidden lines dashed under the visible ones; ",
        "source?: {occurrences: [[ids…]]}, the occurrence subtrees drawn ([] the design's own bodies; default every body); ",
        "hide?: [[ids…]], subtrees left out; ",
            "hide_bodies?: [{path: [ids…] (default [], the design's own bodies), body: its definition's body name}], single bodies of a part left out, each one the design places there; shows?: all (default: every body, whatever the browser shows) or design (only the bodies the design shows: the browser's eyes on bodies, placements, folders and groups, isolation included); ",
        "at most 1000 paths in each and 4096 ids in all. measure?: up to 100 values to read on the view, each {linear: {along: x|y, from, to}}, {aligned: {from, to}} (model points), {angle: {edge: [a, b], from: horizontal|vertical|[c, d]}} or {radius: {edge}} (an edge as drawing.dimension.add takes it, which the view must see face on), with units?: mm|cm|m|in|ft (default the design's) and decimals?: 0..6 (default 2) for their labels; ",
        "the reply then has measurements: [{kind, value_mm and paper_mm, or value_rad, label, meaning: projected, foreshortened, status: exact|approximate}]. Every body the design places, whatever the browser shows, unless shows: design. Returns {view, scale: {text, factor, fitted}, position_mm, sheet, extents (model mm on the view's plane), boundary_mm (on the sheet), lines: [{occurrence, body, reference, source: {kind: edge, edge, tangent} or {kind: silhouette, face}, pieces: [{visibility, path: [paper mm lines, and arcs for circles facing the view], accuracy}]}], status: {lines: exact|approximate, provenance: hidden_lines|mesh_projection|hidden_lines_and_mesh_projection, chord_mm, model_chord_mm, uncertain_pieces, covered_pieces}, stats, scene (with scene: true: {size_mm, groups: [{object: 0, kind: view, items: [{kind: stroke, path, closed, width_mm}]}]}), picture? ({pixels: [w, h], dpi, rect_mm} when something is shaded: the boundary's pixel grid at sheet.dpi or 1200, the lower, which dpi gives), source}. Read-only: saves nothing.",
    )),
    CommandSpec::new(INSPECT, "Inspect Drawing View", crate::checked!("drawing.view.inspect", inspect))
        .icon("inspect")
        .in_drawing()
        .noundo()
        .doc_only()
        .contract(&INSPECT_CONTRACT)
        .output(output_schema_for::<InspectResult>)
        .params(concat!(
            "view: a saved view's id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority) → {view, sheet, kind: base|projected|flat, source, parent?, side?, axonometry? (a pictorial view's), boundary? and border? (a detail view's region on its parent's plane, and whether it draws the region's outline round itself), direction, place: {at: [x, y]} or {aligned: n}, settings: {scale, visual_style, reference_style, reference_hides_model, tangent_edges, occurrences (null: every body), exploded (\"assembled\" or {view: id}), pose (\"designed\", {joints: [...]} as saved, in radians and mm, or {study: {id, step}}; with drawn?, skipped? and study? for a position of its own), overlays (the other positions it draws over its own in phantom lines: a list of positions as pose shows one, with drawn: what each draws), configuration (\"active\" or {row: id}, with drawn: {id, name} or null, and errors?), hide: {value, from: this|parent|default, parent?, set}, hide_bodies: as hide, [{path, body}] or null, shows: as hide, all|design}, unmatched?: [the hide_bodies entries that name no body the design places there now, as {path, body}: renamed or deleted since], bodies: [{path, body, drawn}: every body its design places, before source, hide and hide_bodies, and whether the view draws it now (false for one the design hides when shows: design)], reference_shown_percent, boundary_mm: {min, max} on the sheet (a 20 x 20 mm placeholder round the view's centre when there's nothing to measure), extents: {min, max, error_mm, status: approximate|exact (a flat pattern view's, and cut faces)|placeholder, provenance (a placeholder's reason: past_walk_limit, no_bodies, not_placed, nothing_chosen, no_exploded_view, not_posed, no_configuration, not_configured, no_flat, cut_away, not_cut, no_cut_faces or tessellation_failed; a flat pattern view's: flat_pattern; a section's of its cut faces alone: cut_faces)} in model mm on the view's plane, linked? (a projected view's display settings: true, false or \"partly\"), dimensions: [its dimensions' ids, in id order], balloons: [its balloons' ids, in id order], centre_marks: [its manual marks' ids], centre_lines: [its manual lines' ids], centre_circles: [its pitch circles' ids], choices: {visual_style, scale}}. Read-only; ",
            "a view of another configuration evaluates a copy of the design; ",
            "the design is unchanged. ",
            "A section view (kind: section) also reports hatch_thin_faces unless it is an offset section, crop and border when it is cropped, and cut_only (revolved|removed) when it shows its cut faces alone.",
        )),
    CommandSpec::new(EDIT, "Edit Drawing View", crate::checked!("drawing.view.edit", edit)).begins_edit_when(crate::edit_start::changes_editor_fields)
        .icon("edit")
        .in_drawing()
        .doc_only()
        .contract(&EDIT_CONTRACT)
        .output(output_schema_for::<EditResult>)
        .params(concat!(
            "view: a saved view's id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); ",
            "set: {align?: {bend: number, to: horizontal|vertical} or longest_edge (flat views only, resolve once to ordinary rotation, cannot accompany rotation); scale?, visual_style?, reference_style?, reference_hides_model?, tangent_edges?, line_group?: an ISO 128 line group by its wide line (0.25, 0.35, 0.5, 0.7, 1, 1.4 or 2), source?: {occurrences: [[ids…]]}, hide?: [[ids…]], hide_bodies?: [{path, body}], shows?: all|design (design is refused on a view of a linked design or a flat pattern view) as drawing.view.snapshot's, exploded?, pose?, overlays?, configuration?: as drawing.view.base's: each a value, or null to follow the parent (a base or flat pattern view's scale follows its sheet's, and it keeps a scale when its sheet has none; a base view's line group follows its sheet's, then its drawing's); reference_shown_percent?; view?: a base view's direction, as drawing.view.snapshot's; line?: a section view's cutting line, as drawing.view.section takes it and checked for kind and shape by the same rules, but a line that misses the part is kept, so a drag can cross empty paper (the cut moves; the view stays where it is placed, keeps its letter and looks the new line's arrows' way); line_align?: horizontal|vertical (a full section's line turned about its middle to lie so on the sheet, its length and sense kept) or parent_centre (moved across itself through its parent's centre), resolved once into line (give one); place?: {at: [x, y]} or {aligned: n}; linked?: a projected view's display settings all following its parent (true) or all its own, as they are now (false); axonometry?: a pictorial view's, as drawing.view.projected takes it; boundary? or boundary_mm?: a detail view's region, as drawing.view.detail takes it; crop?: a section view's region of itself on its own plane, {circle} or {rectangle} as `boundary` takes them, everything outside left out and the view's place kept, or crop_mm?: the same drawn on the view on its sheet, in paper mm; crop: null shows the whole section again; border?: whether a detail view or a cropped section view draws its region's outline round itself; name?: what the view is called wherever the app names it, one line of at most 256 bytes, printed as the view's label's name line when the label has none of its own (\"\" for the name the app gives it)} → {view, changed: [fields], followers: [the views projected from it whose settings changed with it], outside?: [it and the views lined up with it, when it moved or changed size and their boundary leaves the sheet's drawing space or lies over its title block, none moved back in]}. One undo step; ",
            "no model is evaluated, but to check a new source, hide or hide_bodies, a view of another configuration evaluates a copy of the design; ",
            "the design is unchanged. ",
            "Use set.hatch_thin_faces (boolean, default false) to hatch thin faces of a section view. Offset sections keep solid fill.",
        )),
    CommandSpec::new(DRAG, "Move View", crate::checked!("drawing.view.move", move_view)).begins_edit()
        .icon("move")
        .in_drawing()
        .doc_only()
        .contract(&DRAG_CONTRACT)
        .output(output_schema_for::<ViewMoveResult>)
        .params(concat!(
            "view: a saved view's id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); ",
            "to_mm: [x, y] for its centre; ",
            "break_alignment?: place a view lined up with its parent apart (default false: it takes only its free axis) → {view, place, centre_mm, followers: the views lined up with it that went with it, outside: [{view, boundary_mm, unmeasured?}], those now outside the sheet's drawing space}. One undo step, no model evaluated; ",
            "a move to where it is makes no step.",
        )),
    CommandSpec::new(MOVE, "Move View to Sheet", crate::checked!("drawing.view.move_to_sheet", move_to_sheet)).begins_edit()
        .icon("move")
        .in_drawing()
        .doc_only()
        .contract(&MOVE_CONTRACT)
        .output(output_schema_for::<ToSheetResult>)
        .params(concat!(
            "view: a saved view's id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); ",
            "sheet: id or name; ",
            "position_mm?: [x, y] for its centre (default: where it is, or the sheet's centre for a view lined up with its parent); ",
            "break_alignment?: true to move a view lined up with its parent, which is then placed apart → {view, sheet, views: [it, then the views lined up with it, which go with it], outside?: [those whose boundary leaves the sheet's drawing space or lies over its title block, none moved back in]}. One undo step. On the sheet it is on, a position_mm moves it as drawing.view.move does, and none changes nothing.",
        )),
    CommandSpec::new(COPY, "Copy View to Sheet", crate::checked!("drawing.view.copy_to_sheet", copy_to_sheet)).begins_edit()
        .icon("copy")
        .in_drawing()
        .doc_only()
        .contract(&COPY_CONTRACT)
        .output(output_schema_for::<ToSheetResult>)
        .params(concat!(
            "view: a saved view's id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); ",
            "sheet: id or name; ",
            "position_mm?: [x, y] for the copy's centre (default the sheet's centre); ",
            "with_linked?: the views lined up with it copied too, lined up with the copy (true), or not (false); ",
            "needed when it has any → {view: the copy, sheet, views: [the copies, its first], outside?: [those whose boundary leaves the sheet's drawing space or lies over its title block]}. A copy follows none of the views it was copied from: a projected view copied alone becomes a base view, looking the way it did, with the settings it had. Each view's dimensions, balloons, notes, sketches, centre marks, centre lines, feature control frames and manual weld annotations are copied with it, with ids of their own. Datum features are not: a datum letter names one feature. One undo step.",
        )),
    CommandSpec::new(BASE, "Base View", crate::checked!("drawing.view.base", base)).begins_edit()
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&BASE_CONTRACT)
        .output(output_schema_for::<CreateResult>)
        .params(concat!(
            "sheet: id or name; ",
            "view?: as drawing.view.snapshot's (front by default); ",
            "scale?: \"paper:model\" (default: the sheet's scale when it has one, which the view then follows, else the largest preset scale at which it keeps the room two rows of dimensions take to the sheet's drawing border and title block, centred where it goes, or 1:1 with nothing to measure, and saved); ",
            "position_mm?: [x, y] for its centre (default the sheet's centre; with its scale fitted, the middle of the room above, below or beside the title block when that holds it at a larger preset); ",
            "visual_style?, reference_style?, reference_hides_model?, reference_shown_percent?, tangent_edges?, source?: {occurrences: [[ids…]]}, hide?: [[ids…]], hide_bodies?: [{path, body}], shows?: all|design (as drawing.view.snapshot's), exploded?: \"assembled\" (default) or an exploded view of the design by its name or id, pose?: \"designed\" (default), [{joint: id or name, values: [as joint.drive takes them]}] or {study: id or name, step: a whole step of its timeline}, overlays?: up to 8 other positions, each as pose takes one, drawn over its own in narrow phantom lines (the parts each moves, visible lines only), configuration?: \"active\" (default) or a row of the design's configuration table by its name or id: settings it sets itself (each left out follows the default) → {view, sheet, scale: {text, factor, fitted}, boundary_mm, outside?: [it, when its boundary leaves the sheet's drawing space or lies over its title block]}. A view of the drawing's design. One undo step; ",
            "a view of another configuration evaluates a copy of the design; ",
            "the design is unchanged.",
        )),
    CommandSpec::new(PROJECTED, "Projected View", crate::checked!("drawing.view.projected", projected)).begins_edit()
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&PROJECTED_CONTRACT)
        .output(output_schema_for::<CreateResult>)
        .params(concat!(
            "parent: a saved view's id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); ",
            "side: left, right, above or below, where it sits (the drawing's projection says which side of the model it shows), or above_right, above_left, below_right or below_left for a pictorial view on that diagonal, which shows what its two neighbours show and is never lined up; ",
            "place?: {at: [x, y]} or {aligned: n}, n the view centre's own x (left, right) or y (above, below) on the sheet in mm, not a distance from the parent, with a warning when it lands on the other side (a side's default: lined up with its parent, its boundary 20 mm past the parent's; a diagonal's: at the point that puts its boundary 20 mm past the parent's on both axes; a diagonal takes {at} only); ",
            "axonometry?: a pictorial view's (ISO 5456-3): \"isometric\" (default), \"dimetric\" (its depth at half: for a parent of main importance) or {scales: [x, y, depth]}, its parent's paper x, paper y and depth in that proportion (a trimetric view; each squared at most the other two squared together), refused with a side → {view, sheet: its parent's, scale: its parent's, boundary_mm, outside?, warnings?}. Its scale and display settings follow its parent; ",
            "drawing.view.edit sets its own. No view is made from a pictorial or flat pattern view yet. One undo step; ",
            "a view of another configuration evaluates a copy of the design; ",
            "the design is unchanged.",
        )),
    CommandSpec::new(PROJECTION_FOR, "Projected View at Point", crate::checked!("drawing.view.projection_for", projection_for))
        .icon("inspect")
        .in_drawing()
        .noundo()
        .doc_only()
        .contract(&PROJECTION_FOR_CONTRACT)
        .output(output_schema_for::<ProjectionForResult>)
        .params(concat!(
            "parent: a saved view's id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); ",
            "offset_mm: [dx, dy], paper mm from the parent's centre, each at most 10000 either way; ",
            "axonometry?: a diagonal's pictorial view's, as drawing.view.projected takes it (isometric by default; a side's view has none) → {kind: orthographic|pictorial|none, side? (as drawing.view.projected takes it), lined_up, direction? (as drawing.view.inspect gives it), scale? (the parent's), projection: first|third, why? (for none: on the parent's centre, or why no view is made from that parent)}: which view drawing.view.projected would make there, the nearest of eight directions (sides within 22.5° of an axis, diagonals between), under the drawing's projection. Read-only; ",
            "no model is evaluated.",
        )),
    CommandSpec::new(AUXILIARY, "Auxiliary View", crate::checked!("drawing.view.auxiliary", auxiliary)).begins_edit()
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&AUXILIARY_CONTRACT)
        .output(output_schema_for::<CreateResult>)
        .params(concat!(
            "parent: a saved view's id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); ",
            "mode?: folded (default) or along_reference: the view looks along the edge (seen end-on) or square onto the face (at its true shape, whichever way the parent sees them) and saves the direction it looks; toward? then defaults to the side of the parent the view is seen from, and is refused when the view looks along the parent's own axis; ",
            "edge?: a straight edge the parent shows as a line, as drawing.dimension.add takes one (a point on it [x, y, z], {point} or {body, index}, with path?): the view looks square to it, so it shows at its true length; ",
            "face?: a flat face the parent shows edge-on, given as an edge is: the view looks along its normal, so it shows at its true shape (give one of edge and face); ",
            "toward?: [dx, dy], the side of the parent it sits on, a direction on the parent's paper (default: the side away from the middle of what the parent shows); ",
            "place?: {at: [x, y]} (default: unfolded from its parent, so each point lines up with the parent across the fold line, and moved along its side until its boundary is 20 mm past the parent's; where that shares paper with another view on the sheet or leaves its drawing space, moved on along its side, away from the parent and never along the fold line, past the views in its way, 20 mm past each; with no clear place that way it stays where it unfolds, for drawing.check to list) → {view, sheet: its parent's, scale: its parent's, boundary_mm, outside?}. It saves only its side, not the edge or face; ",
            "its scale and display settings follow its parent. Refused: an edge that isn't straight or that the parent shows end-on, a face that isn't flat or that the parent doesn't show edge-on (with its angle), a side along the fold line, a pictorial or flat pattern parent. One undo step; ",
            "a view of another configuration evaluates a copy of the design; ",
            "the design is unchanged.",
        )),
    CommandSpec::new(FLAT, "Flat Pattern View", crate::checked!("drawing.view.flat", flat)).begins_edit()
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&FLAT_CONTRACT)
        .output(output_schema_for::<CreateResult>)
        .params(concat!(
            "sheet: id or name; ",
            "body?: a sheet-metal body's name (default the last one made); ",
            "scale?: \"paper:model\" (default: the largest preset scale at which it keeps the room two rows of dimensions take to the sheet's drawing border and title block; saved either way); ",
            "position_mm?: [x, y] for its centre (default the sheet's centre; with its scale fitted, the middle of the room above, below or beside the title block when that holds it at a larger preset); ",
            "align?: {bend: number, to: horizontal|vertical} or longest_edge: resolve the current numbered bend or longest exact straight outer edge once, choosing the nearest half-turn-equivalent pose; saves ordinary rotation only, and cannot accompany turn; ",
            "turn?: 0 (default), 90, 180 or 270 degrees counter-clockwise → {view, sheet, scale: {text, factor, fitted}, boundary_mm, outside?}. The flat pattern as sheet.flat_pattern reports it: its outlines, cut-outs and pockets (engraved text) as visible lines, pockets not in its top face as hidden lines, bends up as chain lines (long dash, dot) and bends down as double-chain lines (long dash, two dots), narrow. Refused as sheet.flat_pattern refuses the body. One undo step; ",
            "no model is evaluated.",
            " Its slits (cuts with no width, such as a tear relief's) are drawn as visible lines, its roll_lines as narrow solid lines, and its beads' centre lines and footprints as narrow dashed lines, whichever side they stand out of.",
            " Its perforations' holes are drawn as visible circles too, cut into the solid or not. They join the sheet after everything else on it, 3 records each, view by view from the top of the sheet down: a view whose holes don't all fit in what is left of the sheet's 100000 records leaves out all of its own, and drawing.check and the view's reason in drawing.scene and drawing.export then say how many, as do this reply's warnings when no sheet could take them.",
        )),
    CommandSpec::new(DETAIL, "Detail View", crate::checked!("drawing.view.detail", detail))
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&DETAIL_CONTRACT)
        .output(output_schema_for::<CreateResult>)
        .params(concat!(
            "parent: a saved view's id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); ",
            "boundary: {circle: {centre: [x, y], radius}} or {rectangle: {min: [x, y], max: [x, y]}}, the region on the parent's plane in model mm, or boundary_mm: the same drawn round the parent on its sheet, in paper mm (give one); ",
            "scale?: \"paper:model\" (default twice the parent's); ",
            "place?: {at: [x, y]} (default right of the parent, a gap past its boundary) → {view, sheet, scale: {text, factor, fitted}, boundary_mm, letter, outside?}. A detail view: the parent's region drawn again at its own scale, its lines cut to the region, labelled DETAIL and its letter; ",
            "the parent shows the region's outline, thin, and the letter beside it. Its parent's settings except its scale; ",
            "a view made from it, and a shaded one, are not supported yet. One undo step; ",
            "no model is evaluated.",
        )),
    CommandSpec::new(SECTION, "Section View", crate::checked!("drawing.view.section", section)).begins_edit()
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&SECTION_CONTRACT)
        .output(output_schema_for::<CreateResult>)
        .params(concat!(
            "parent: a saved view's id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); ",
            "line: {kind: full|half|offset|aligned, points: 2 to 32 [x, y] on the parent's plane in model mm (full 2, half and aligned 3, offset an even number from 4), arrows: left|right, the side of the line walked from its first point that is kept and seen}, ",
            "or line_mm: the same line drawn across the parent on its sheet, its points in paper mm (give one); ",
            "place?: {at: [x, y]} (default: where the projected view looking its way would sit, lined up with its parent, its boundary 20 mm past the parent's: away from the arrows in third angle, towards them in first; where that shares paper with another view on the sheet or leaves its drawing space, moved on along that side, away from the parent and still lined up with it, past the views in its way, 20 mm past each; with no clear place that way it stays at the first, for drawing.check to list); cut_only?: revolved|removed, to show only the hatched cut faces and nothing behind them, for a line of kind full: revolved turns them into the parent view at the line (no letter, no line drawn, no place: they stay at the line as the parent moves and the part changes), removed puts them at place and names them with the line's letter → {view, sheet: its parent's, scale: its parent's, boundary_mm, letter?, outside?}. A view of the parent's model cut along the line, looking the arrows' way; ",
            "its scale and display settings follow its parent. Full, half and offset sections are supported so far; ",
            "aligned and shaded section views are refused as \"not supported yet\". The line is saved with this view, on the parent, so it moves and scales with the parent: this is the way to draw a section line, never a free line, sketch or text on the sheet; ",
            "drawing.view.edit's set.line moves the cut, checked for kind and shape as a new line is, but kept when it misses the part: the view then shows its placeholder (provenance cut_away, or not_cut for one of its cut faces alone) until the line crosses the part again. One undo step; ",
            "the design is unchanged. drawing.view.edit's set.crop crops the view to a circle or a rectangle.",
        )),
    CommandSpec::new(STANDARD, "Standard Views", crate::checked!("drawing.view.standard", standard)).begins_edit()
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&STANDARD_CONTRACT)
        .output(output_schema_for::<StandardResult>)
        .params(concat!(
            "sheet: id or name; ",
            "view?: the main view's direction, as drawing.view.base takes it (front by default); ",
            "scale?: \"paper:model\" for all of them (default: the largest preset scale at which they keep gap_mm to the sheet's border and title block and twice it between them); ",
            "gap_mm?: the least paper gap from each view to the border and the title block, 0 to 1000 (default: the room one row of dimensions takes, at the largest preset at which the main view is at most a third of the sheet's width, down to two thirds of the scale at which they fit 20 mm apart; else 20 mm apart, centred, with no room round them); views keep twice it between them, and spare room is shared out evenly; ",
            "iso?: an isometric view in the fourth corner (default true) → {view, top, right, iso?, sheet, scale: {text, factor, fitted}, outside?: [those that leave the sheet's drawing space or lie over its title block at a given scale]}. The main view as a base view, its top and right views projected from it and lined up with it on the sides the drawing's projection puts them (above and right in third angle, below and left in first), and an isometric view projected from the main view in the corner between them, so it follows the main view's orientation. Laid out together. One undo step; ",
            "no model is evaluated.",
        )),
];

fn snapshot(s: &mut Session, p: &Value) -> Result<Value> {
    let request: SnapshotParams = crate::schema::read(CMD, p)?;
    let settings = request.settings(direction_of(s, &request.view, CMD)?);
    let basis = settings.validate().map_err(|e| bad(CMD, e.to_string()))?;
    if !(request.sheet.dpi.is_finite() && DPI_RANGE.contains(&request.sheet.dpi)) {
        return Err(bad(CMD, format!("sheet.dpi is a number from {} to {}", DPI_RANGE.start(), DPI_RANGE.end())));
    }
    let chord_mm = request.chord_mm.0;
    if !(chord_mm.is_finite() && CHORD_RANGE.contains(&chord_mm)) {
        return Err(bad(CMD, format!("chord_mm is a number from {} to {} (paper mm)", CHORD_RANGE.start(), CHORD_RANGE.end())));
    }
    if request.max_error_mm.is_some_and(|e| !(e.is_finite() && e > 0.0)) {
        return Err(bad(CMD, "max_error_mm is a number above 0 (paper mm)"));
    }
    let sheet = Sheet { size: request.sheet.size, orientation: request.sheet.orientation };
    let paper = sheet.size_mm().map_err(|e| bad(CMD, e.to_string()))?;
    let border = DrawingBorderProfile::iso().layout(&sheet).map_err(|e| bad(CMD, e.to_string()))?.drawing_border;

    let source = request.source.as_ref().map(|chosen| chosen.occurrences.as_slice());
    check_paths(s, source, &request.hide, &[], CMD)?;
    let hide_bodies: Vec<HiddenBody> = request.hide_bodies.iter().map(HiddenBody::from).collect();
    let all = crate::drawing_view::shown(s);
    check_bodies(&all, &hide_bodies, &[], CMD)?;
    // With `shows: "design"`, what the browser hides is left out too (#22107).
    let design = (request.shows.0 == Shows::Design).then(|| s.design_hidden());
    let own = Filter::new(source, &request.hide, &hide_bodies);
    let all = all.map_err(|why| bad(CMD, why.to_string()))?;
    if all.clone().keep(&own).bodies.is_empty() {
        return Err(bad(CMD, NOTHING_CHOSEN));
    }
    let set = all.keep(&own.with_design(design.as_deref()));
    if set.bodies.is_empty() {
        return Err(bad(CMD, "the design hides every body the view would draw: show one in the browser, or give shows: all"));
    }
    let extents = crate::drawing_view::measure(&set, &basis).map_err(|why| bad(CMD, why.to_string()))?;
    let shown = crate::drawing_view::shows(&set, &basis, &extents, settings.reference_shown_percent);
    let position = request.position_mm.map_or(paper * 0.5, |p| p.0);
    let (scale, fitted) = match settings.scale {
        Some(scale) => (scale, false),
        None => (fit(&extents, shown, position, Room { space: border, block: None }, CMD)?, true),
    };
    let frame = crate::drawing_view::frame(basis, scale, &extents.model, position, CMD)?;
    let boundary = frame.boundary(&shown).map_err(|e| bad(CMD, e.to_string()))?;
    let on_paper = [boundary.min, boundary.max].iter().all(|c| c.is_finite() && c.x.abs() <= MAX_COORDINATE_MM && c.y.abs() <= MAX_COORDINATE_MM);
    if !on_paper {
        return Err(bad(CMD, format!("at scale {scale} the view reaches past ±{MAX_COORDINATE_MM} mm on paper: choose a smaller scale")));
    }
    let styles =
        Styles { display: settings.visual_style, reference: settings.reference_style, reference_hides_model: settings.reference_hides_model };
    let measurements = measurements(s, &request, &basis, scale)?;
    let asked = LineRequest {
        shows: shown,
        hidden: settings.visual_style == VisualStyle::VisibleHidden,
        reference_hidden: settings.reference_style == VisualStyle::VisibleHidden,
        reference_hides_model: settings.reference_hides_model,
        tangent_edges: settings.tangent_edges == TangentEdges::Show,
        chord_mm,
    };
    let mut drawn = crate::drawing_view::lines(s, &set, &frame, &asked, &PreparedBodies::default(), CMD)?;
    styles.leave_shaded_to_pictures(&mut drawn);
    if let Some(max) = request.max_error_mm {
        certify(&drawn, max, scale)?;
    }
    let parts = crate::drawing_picture::view_parts(&set, styles);
    let scene = if request.scene {
        let mut group = crate::drawing_view::paper_group(&drawn, 0, solidcraft_geom::paper::line::LineGroup::DEFAULT);
        group.items.splice(0..0, crate::drawing_picture::picture_items(0, &parts, boundary, None));
        let scene = solidcraft_geom::paper::Scene::new(paper, vec![group]);
        scene.validate().map_err(|e| bad(CMD, format!("{e}: raise chord_mm, or choose a smaller view")))?;
        Some(SceneResult(scene))
    } else {
        None
    };
    let picture = if parts.is_empty() { None } else { Some(picture(boundary, request.sheet.dpi)?) };

    let named = match settings.view {
        ViewDirection::Named(view) => Some(snake_name(view)),
        ViewDirection::Looking(_) => None,
    };
    let reply = SnapshotResult {
        view: ViewResult {
            named,
            // The line of sight, -(x × y), written so no component reads -0.
            direction: basis.y.cross(basis.x).into(),
            x: basis.x.into(),
            y: basis.y.into(),
            origin: basis.origin.into(),
        },
        scale: ScaleResult { text: scale.to_string(), factor: scale.factor(), fitted },
        position_mm: position.into(),
        sheet: request.sheet,
        visual_style: snake_name(settings.visual_style),
        reference_style: snake_name(settings.reference_style),
        extents: extents_result(&extents, None, MeasuredOn::Mesh),
        boundary_mm: BoxResult { min: boundary.min.into(), max: boundary.max.into() },
        lines: line_results(&set, &drawn),
        threads: thread_results(&set, &drawn),
        status: LinesStatusResult {
            lines: if drawn.lines.iter().flat_map(|l| &l.pieces).any(|p| matches!(p.accuracy, CurveAccuracy::Sampled { .. })) {
                "approximate"
            } else {
                "exact"
            },
            provenance: drawn.made.provenance(),
            chord_mm,
            model_chord_mm: drawn.model_chord_mm,
            uncertain_pieces: drawn.made.uncertain,
            covered_pieces: drawn.covered,
        },
        stats: drawn.stats.into(),
        scene,
        picture,
        measurements,
        source: SourceResult { bodies: set.bodies.len(), timeline_at_end: s.doc.marker.is_none() },
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// The most values one snapshot reads.
const MAX_MEASUREMENTS: usize = 100;
/// The decimals of a measurement's label unless told.
const DEFAULT_DECIMALS: u8 = 2;

/// `source` and `hide` checked as `cmd` asks for them: the record's rule
/// ([`check_occurrence_paths`]), and each a path `occurrence_placement` takes. A `hide` path in `kept`
/// is not checked against the design, because a component delete leaves it saved (#30331).
fn check_paths(s: &Session, source: Option<&[Vec<u64>]>, hide: &[Vec<u64>], kept: &[Vec<u64>], cmd: &str) -> Result<()> {
    let source = source.unwrap_or_default();
    check_occurrence_paths(source, hide).map_err(|e| bad(cmd, e.to_string()))?;
    for (name, paths) in [("source.occurrences", source), ("hide", hide)] {
        for path in paths.iter().filter(|path| !path.is_empty() && !(name == "hide" && kept.contains(path))) {
            s.occurrence_placement(path).map_err(|e| bad(cmd, format!("{name} path {path:?}: {e}")))?;
        }
    }
    Ok(())
}

/// `hide_bodies` checked as `cmd` asks for them: the record's rule ([`check_hidden_bodies`]), and
/// each a body that `all`, every body the view's session places, has at its path. The first that
/// isn't is refused by name. An entry in `kept` is not checked, because a body rename leaves it saved (#30331).
fn check_bodies(all: &std::result::Result<ShownSet, Unmeasured>, hide_bodies: &[HiddenBody], kept: &[HiddenBody], cmd: &str) -> Result<()> {
    check_hidden_bodies(hide_bodies).map_err(|e| bad(cmd, e.to_string()))?;
    let unmatched = crate::drawing_view::unmatched(all, hide_bodies);
    match unmatched.into_iter().find(|missing| !kept.contains(missing)) {
        Some(missing) if missing.path.is_empty() => Err(bad(cmd, format!("hide_bodies: no body `{}` among the design's own bodies", missing.body))),
        Some(missing) => Err(bad(cmd, format!("hide_bodies: no body `{}` at occurrence path {:?}", missing.body, missing.path))),
        None => Ok(()),
    }
}

/// What `request.measure` reads on the view through `basis` at `scale`, in its order. The first that
/// can't be read refuses the call, by its place in the list.
fn measurements(s: &Session, request: &SnapshotParams, basis: &Plane, scale: Scale) -> Result<Vec<MeasurementResult>> {
    if request.measure.len() > MAX_MEASUREMENTS {
        return Err(bad(CMD, format!("at most {MAX_MEASUREMENTS} measurements in measure")));
    }
    let decimals = request.decimals.unwrap_or(DEFAULT_DECIMALS);
    if decimals > MAX_DECIMALS {
        return Err(bad(CMD, format!("decimals is 0 to {MAX_DECIMALS}")));
    }
    let units = request.units.as_deref().unwrap_or(s.doc.units.as_str());
    let length = units.trim() == units && solidcraft_doc::expr::unit_info(units).is_some_and(|(kind, _)| kind == solidcraft_doc::expr::Kind::Length);
    if !length {
        return Err(bad(CMD, "units is mm, cm, m, in or ft"));
    }
    let length = |kind, reading: Measured, label: LabelKind| MeasurementResult {
        kind,
        value_mm: Some(reading.value),
        paper_mm: Some(reading.value * scale.factor()),
        value_rad: None,
        label: reading_label(label, reading.value, units, decimals),
        meaning: "projected",
        foreshortened: reading.foreshortened,
        status: "exact",
    };
    let one = |m: &MeasureParam| -> std::result::Result<MeasurementResult, String> {
        let invalid = |e: Invalid| e.0.to_string();
        Ok(match m {
            MeasureParam::Linear { along, from, to } => {
                let direction = if *along == AlongParam::X { LinearDirection::Horizontal } else { LinearDirection::Vertical };
                let reading = measure::linear(basis, from.0, to.0, direction, Reading::Projected).map_err(invalid)?;
                length("linear", reading, LabelKind::Length)
            }
            MeasureParam::Aligned { from, to } => {
                let reading = measure::linear(basis, from.0, to.0, LinearDirection::Aligned, Reading::Projected).map_err(invalid)?;
                length("aligned", reading, LabelKind::Length)
            }
            MeasureParam::Angle { edge: [a, b], from } => {
                let line = match from {
                    AngleFromParam::View(ViewLineParam::Horizontal) => AngleFrom::Horizontal,
                    AngleFromParam::View(ViewLineParam::Vertical) => AngleFrom::Vertical,
                    AngleFromParam::Line([c, d]) => AngleFrom::Edge(c.0, d.0),
                };
                let reading = measure::angle(basis, (a.0, b.0), line, Reading::Projected).map_err(invalid)?;
                MeasurementResult { value_mm: None, paper_mm: None, value_rad: Some(reading.value), ..length("angle", reading, LabelKind::Angle) }
            }
            MeasureParam::Radius { edge } => {
                let named = s.doc.edge_reference(&s.model, &edge.pick, &edge.path).map_err(|e| e.to_string())?;
                let (radius, exact) = s.doc.radius_on_view(&s.model, &named, basis).map_err(|status| {
                    let (word, why, _) = super::drawing_dimension::status_words(status);
                    why.unwrap_or_else(|| word.to_string())
                })?;
                let reading = Measured { value: radius, foreshortened: false };
                MeasurementResult { status: if exact { "exact" } else { "approximate" }, ..length("radius", reading, LabelKind::Radius) }
            }
        })
    };
    let read = request.measure.iter().enumerate().map(|(at, m)| one(m).map_err(|why| bad(CMD, format!("measure[{at}]: {why}"))));
    read.collect()
}

/// Refused when saved view `view` of `record` doesn't draw a body one of `references` points at: an
/// annotation attaches only to what its view draws. With any reference, refused too on a view that
/// draws none of the model's edges ([`crate::drawing_view::no_model_edges`]).
pub(super) fn check_drawn<'a>(
    s: &Session,
    record: &Drawing,
    view: u64,
    references: impl IntoIterator<Item = Reference<'a>>,
    cmd: &str,
) -> Result<()> {
    let mut references = references.into_iter().peekable();
    if references.peek().is_some()
        && let Some(why) = record.view(view).and_then(crate::drawing_view::no_model_edges)
    {
        return Err(bad(cmd, why));
    }
    match not_drawn(s, record, view, references) {
        Some(why) => Err(bad(cmd, format!("view {} doesn't draw that part: {why}", ids::encode(view)))),
        None => Ok(()),
    }
}

/// Why view `view` of `record` doesn't draw the first body of `references` it leaves out, in words
/// ([`left_out`]); nothing when it draws them all, or for a view that can't be resolved, which its own
/// reply reports. The view is resolved once, however many references there are.
fn not_drawn<'a>(s: &Session, record: &Drawing, view: u64, references: impl IntoIterator<Item = Reference<'a>>) -> Option<String> {
    let resolved = crate::drawing_view::drawn_view(s, record, view).ok()?;
    let left = references.into_iter().find_map(|r| crate::drawing_view::left_out(&resolved, r.path(), r.body()))?;
    Some(match left {
        LeftOut::Hidden { by, set_by } => format!("its hide leaves out occurrence path {by:?}{}", set_on(set_by)),
        LeftOut::NotChosen { set_by } => format!("its source draws only the occurrences it chose{}", set_on(set_by)),
        LeftOut::BodyHidden { body, path, set_by } => format!("its hide leaves out body `{body}`{}{}", at_path(&path), set_on(set_by)),
        LeftOut::InDesign { set_by } => {
            format!("it's hidden in the design and the view shows only what the design shows{}", set_on(set_by))
        }
    })
}

/// Where a body is placed, in words: nothing for the design's own bodies.
fn at_path(path: &[u64]) -> String {
    if path.is_empty() { String::new() } else { format!(" at occurrence path {path:?}") }
}

/// Where a setting that leaves a part out was set, in words for [`not_drawn`]: nothing when the view
/// itself or the default set it. Hide and the chosen occurrences come from a view's chain today, but
/// a sheet and a drawing can set other settings (its line group), so each says where.
fn set_on(set_by: SetBy) -> String {
    match set_by {
        SetBy::Parent(parent) => format!(" (set on view {})", ids::encode(parent)),
        SetBy::Sheet => " (set on its sheet)".to_string(),
        SetBy::Drawing => " (set on the drawing)".to_string(),
        SetBy::This | SetBy::Default => String::new(),
    }
}

/// The warning for an annotation on view `view` that points through `references`, when the view's
/// settings were changed to leave one of them out after it was added: it stays, and says so.
pub(super) fn drawn_warning<'a>(s: &Session, record: &Drawing, view: u64, references: impl IntoIterator<Item = Reference<'a>>) -> Vec<String> {
    not_drawn(s, record, view, references).map(|why| format!("view {} doesn't draw this part now: {why}", ids::encode(view))).into_iter().collect()
}

/// Warnings for centre references read from the active design.
pub(super) fn centre_warning<'a>(s: &Session, record: &Drawing, view: u64, references: impl IntoIterator<Item = Reference<'a>>) -> Vec<String> {
    let mut warnings = drawn_warning(s, record, view, references);
    if let Some(apart) = crate::drawing_view::unsupported_centre_view(record, view) {
        warnings.push(format!("centre annotations are not drawn on {apart}; a held sheet may show its last accepted frame"));
    }
    warnings
}

/// Refused when view `id` of `d` draws a linked design (#22107): `shows: "design"` follows the eyes of
/// the design the drawing is in, and a linked design's can't be read yet (#3890).
fn check_follows_design(s: &Session, d: &Drawing, id: u64, cmd: &str) -> Result<()> {
    let view = d.resolve_view(id).map_err(|e| bad(cmd, e.to_string()))?;
    match s.drawn(d, view.source) {
        Err(crate::Undrawn::Linked) => Err(bad(cmd, "not supported yet: following the eyes of a linked design")),
        _ => Ok(()),
    }
}

/// Refused when `view`'s own choices would show nothing of a design that has bodies to show. One with
/// nothing to measure anyway isn't the choice's fault, and gets its placeholder; so does one that
/// shows only what the design shows while the browser hides everything (#22107): the design is never
/// held by its drawings.
fn check_shows_bodies(shown: &std::result::Result<ShownSet, Unmeasured>, view: &ResolvedView, cmd: &str) -> Result<()> {
    match shown {
        Ok(set) if set.keep_own(view).bodies.is_empty() => Err(bad(cmd, NOTHING_CHOSEN)),
        _ => Ok(()),
    }
}

/// Occurrence paths as the record keeps them.
fn occurrence_paths(paths: &[Vec<u64>]) -> OccurrencePaths {
    OccurrencePaths::from(paths)
}

/// Occurrence paths as inspect answers them.
fn path_lists(paths: Option<OccurrencePaths>) -> Option<Vec<Vec<u64>>> {
    paths.map(|paths| paths.to_vec())
}

/// Hidden bodies as the record keeps them.
fn hidden_bodies(bodies: &[HiddenBodyParam]) -> HiddenBodies {
    bodies.iter().map(HiddenBody::from).collect()
}

/// Hidden bodies as inspect answers them.
fn body_lists(bodies: Option<HiddenBodies>) -> Option<Vec<HiddenBodyParam>> {
    bodies.map(|bodies| bodies.iter().map(HiddenBodyParam::from).collect())
}

/// Refused unless every piece of `drawn` certifies `max` paper mm at `scale` (the accuracy rule on
/// #5866): an analytic piece meets any, a bounded one its bound, a sampled one none.
fn certify(drawn: &Lines, max: f64, scale: Scale) -> Result<()> {
    let (mut bounded, mut sampled) = (0usize, 0usize);
    for piece in drawn.lines.iter().flat_map(|l| &l.pieces) {
        match piece.accuracy {
            CurveAccuracy::Analytic => {}
            CurveAccuracy::Bounded { max_deviation_mm } if max_deviation_mm <= max => {}
            CurveAccuracy::Bounded { .. } => bounded += 1,
            CurveAccuracy::Sampled { .. } => sampled += 1,
        }
    }
    if bounded + sampled == 0 {
        return Ok(());
    }
    let why: Vec<String> = drawn.made.from_mesh.iter().map(|(why, bodies)| format!("{bodies} for {}", why.name())).collect();
    let mut from_mesh = if why.is_empty() { String::new() } else { format!("; bodies drawn from the mesh: {}", why.join(", ")) };
    if drawn.made.split_edges > 0 {
        from_mesh += &format!("; edges drawn from the mesh: {} for split faces", drawn.made.split_edges);
    }
    Err(bad(
        CMD,
        format!("accuracy not met: {bounded} bounded and {sampled} sampled pieces can't certify max_error_mm {max} at scale {scale}{from_mesh}"),
    ))
}

/// `drawn`'s lines as the reply gives them, each named by the shown body it is of.
fn line_results(shown: &ShownSet, drawn: &Lines) -> Vec<LineResult> {
    let line = |l: &crate::drawing_view::ViewLine| {
        let body = shown.bodies.get(l.shown);
        LineResult {
            occurrence: body.map(|b| b.path.clone()).unwrap_or_default(),
            body: body.map(|b| b.body.clone()).unwrap_or_default(),
            reference: l.reference,
            source: l.source.into(),
            pieces: l
                .pieces
                .iter()
                .map(|p| PieceResult {
                    visibility: if p.visibility == Visibility::Hidden { "hidden" } else { "visible" },
                    path: p.path.iter().copied().map(PathSegResult).collect(),
                    accuracy: AccuracyResult(p.accuracy),
                })
                .collect(),
        }
    };
    drawn.lines.iter().map(line).collect()
}

fn thread_results(shown: &ShownSet, drawn: &Lines) -> Vec<ThreadResult> {
    let thread = |t: &crate::drawing_view::ThreadLine| {
        let body = shown.bodies.get(t.shown);
        let piece = |p: &ThreadPiece| ThreadPieceResult {
            stroke: if p.stroke == ThreadStroke::Limit { "limit" } else { "root" },
            visibility: if p.visibility == Visibility::Hidden { "hidden" } else { "visible" },
            path: vec![PathSegResult(p.seg)],
        };
        ThreadResult {
            occurrence: body.map(|b| b.path.clone()).unwrap_or_default(),
            body: body.map(|b| b.body.clone()).unwrap_or_default(),
            reference: t.reference,
            pieces: t.pieces.iter().map(piece).collect(),
        }
    };
    drawn.threads.iter().map(thread).collect()
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let request: InspectParams = crate::schema::read(INSPECT, p)?;
    let d = s.drawing(INSPECT)?;
    let view = find(d, request.view.resolve(s, INSPECT)?, INSPECT)?;
    let resolved = d.resolve_view(view.id).map_err(|e| bad(INSPECT, e.to_string()))?;
    // With shows: design, a body the design hides isn't drawn either: the set the sheet draws from,
    // the design as it places its parts, as for every view of a configuration of its own.
    let drawn = crate::drawing_view::DrawnView::new(s, resolved.clone());
    let mut sessions = ViewSessions::new(s);
    let placed = crate::drawing_view::on_sheet_from(&mut sessions, d, view.id, INSPECT)?;
    let pose = pose_result(s, &mut sessions, &resolved, view.settings.pose.clone());
    let overlays = overlays_result(s, &mut sessions, &resolved, view.settings.overlays.clone());
    let configuration = configuration_result(&mut sessions, &resolved, view.settings.configuration);
    // Every body its session places, before what it leaves out: one pass, one filter look-up a body.
    let all = crate::drawing_view::shown_by(&mut sessions, &resolved);
    let filter = Filter::of_view(&drawn);
    let bodies: Vec<ViewBodyResult> = all
        .as_ref()
        .map(|set| {
            set.bodies.iter().map(|b| ViewBodyResult { path: b.path.clone(), body: b.body.clone(), drawn: filter.keeps(&b.path, &b.body) }).collect()
        })
        .unwrap_or_default();
    let hidden = resolved.hide_bodies.value.as_deref().unwrap_or_default();
    let unmatched = crate::drawing_view::unmatched(&all, hidden).into_iter().map(HiddenBodyParam::from).collect();
    let own = &view.settings;
    let reply = InspectResult {
        view: ids::encode(view.id),
        sheet: ids::encode(view.sheet),
        breaks: view.breaks.as_ref().map(Into::into),
        kind: view.kind.name(),
        hatch_thin_faces: d.hatch_thin_faces(view.id),
        cut_only: d.cut_only(view.id).map(CutOnlyParam),
        crop: d.section_crop(view.id).map(|crop| crop.region.into()),
        source: ids::encode(resolved.source),
        parent: view.kind.parent().map(ids::encode),
        side: view.kind.beside().map(snake_name),
        toward: match &view.kind {
            ViewKind::Auxiliary { toward, .. } | ViewKind::Looking { toward, .. } => Some(*toward),
            _ => None,
        },
        axonometry: match &view.kind {
            ViewKind::Pictorial { axonometry, .. } => Some(AxonometryParam(*axonometry)),
            _ => None,
        },
        boundary: match &view.kind {
            ViewKind::Detail { boundary, .. } => Some((*boundary).into()),
            _ => None,
        },
        border: match &view.kind {
            ViewKind::Detail { border, .. } => Some(*border),
            _ => d.section_crop(view.id).map(|crop| crop.border),
        },
        direction: direction(&resolved.basis),
        place: PlaceParam(match d.is_revolved(view.id) {
            // Where it sits, not where it was made: it goes with its parent.
            true => ViewPlace::At(d.view_centre(view.id).map_err(|e| bad(INSPECT, e.to_string()))?.into()),
            false => view.place,
        }),
        settings: SettingsResult {
            scale: setting(resolved.scale, own.scale, |s| s.to_string()),
            visual_style: setting(resolved.visual_style, own.visual_style, snake_name),
            reference_style: setting(resolved.reference_style, own.reference_style, snake_name),
            reference_hides_model: setting(resolved.reference_hides_model, own.reference_hides_model, |b| b),
            tangent_edges: setting(resolved.tangent_edges, own.tangent_edges, snake_name),
            line_group: setting(resolved.line_group, own.line_group, snake_name),
            occurrences: setting(resolved.occurrences, own.occurrences.clone().map(Some), path_lists),
            hide: setting(resolved.hide, own.hide.clone().map(Some), path_lists),
            hide_bodies: setting(resolved.hide_bodies.clone(), own.hide_bodies.clone().map(Some), body_lists),
            shows: setting(resolved.shows, own.shows, snake_name),
            exploded: setting(resolved.exploded, own.exploded, exploded_value),
            pose,
            overlays,
            configuration,
        },
        unmatched,
        bodies,
        reference_shown_percent: view.reference_shown_percent,
        rotation: view.rotation,
        boundary_mm: BoxResult { min: placed.boundary.min.into(), max: placed.boundary.max.into() },
        extents: extents_result(
            &placed.extents,
            placed.unmeasured,
            match &resolved.cut {
                _ if resolved.flat.is_some() => MeasuredOn::Flat,
                Some(cut) if cut.faces_only.is_some() => MeasuredOn::CutFaces,
                _ => MeasuredOn::Mesh,
            },
        ),
        linked: view.kind.parent().is_some().then(|| match display_set(own) {
            0 => Value::Bool(true),
            DISPLAY_GROUP => Value::Bool(false),
            _ => Value::String("partly".into()),
        }),
        dimensions: d.dimensions.iter().filter(|dimension| dimension.view == view.id).map(|dimension| ids::encode(dimension.id)).collect(),
        balloons: d.balloons.iter().filter(|balloon| balloon.view == view.id).map(|balloon| ids::encode(balloon.id)).collect(),
        centre_marks: d.centre_marks.iter().filter(|mark| mark.view == view.id).map(|mark| ids::encode(mark.id)).collect(),
        centre_lines: d.centre_lines.iter().filter(|line| line.view == view.id).map(|line| ids::encode(line.id)).collect(),
        centre_circles: d.centre_circles.iter().filter(|circle| circle.view == view.id).map(|circle| ids::encode(circle.id)).collect(),
        name: (!view.name.is_empty()).then(|| view.name.clone()),
        label: view.label.as_ref().map(|label| LabelResult {
            letter: label.letter.clone(),
            words: crate::paper_words::resolve(&d.language, &label.words).into_owned(),
            scale_words: crate::paper_words::resolve(&d.language, &label.scale_words).into_owned(),
            name: label.name.clone(),
            show_letter: label.show_letter,
            show_cutting_line: matches!(view.kind, ViewKind::Section { .. }).then_some(label.show_cutting_line),
            show_scale: label.show_scale,
            shown: label.shown,
            offset: label.offset,
            needed: d.needs_letter(view),
            text: d.label_text(view.id, &|words| crate::paper_words::resolve(&d.language, words)),
            box_mm: crate::drawing_scene::label_box(s, &mut sessions, d, view.id, &placed)
                .map(|label| BoxResult { min: label.min.into(), max: label.max.into() }),
        }),
        choices: ChoicesResult {
            visual_style: VisualStyle::ALL.iter().map(|s| snake_name(*s)).collect(),
            scale: PRESETS.iter().map(ToString::to_string).collect(),
        },
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let mut request: EditParams = crate::schema::read(EDIT, p)?;
    let id = request.view.resolve(s, EDIT)?;
    if let Some(align) = request.set.align.take() {
        if request.set.rotation.is_some() {
            return Err(bad(EDIT, "give `align` or `rotation`, not both"));
        }
        let view = find(s.drawing(EDIT)?, id, EDIT)?;
        let ViewKind::Flat { body, turn, .. } = &view.kind else {
            return Err(bad(EDIT, "alignment belongs to a flat pattern view"));
        };
        let shown = super::sheet::flat_sheet(s, Some(body), EDIT)?;
        request.set.rotation = Some(flat_alignment(&shown, align, *turn, view.rotation, EDIT)?);
    }
    if let Some(to) = request.set.line_align.take() {
        if request.set.line.is_some() {
            return Err(bad(EDIT, "give `line_align` or `line`, not both"));
        }
        request.set.line = Some(aligned_line(s, id, to)?);
    }
    if let Some(Some(shows)) = request.set.shows
        && shows.0 == Shows::Design
    {
        check_follows_design(s, s.drawing(EDIT)?, id, EDIT)?;
    }
    // A crop given on the sheet goes onto the section's own plane, as the sheet shows the view now.
    let crop = match (&request.set.crop, request.set.crop_mm) {
        (None, None) => None,
        (Some(_), Some(_)) => return Err(bad(EDIT, "give `crop` or `crop_mm`, not both")),
        (Some(None), None) => Some(None),
        (on_plane, on_sheet) => {
            let record = s.drawing(EDIT)?.clone();
            if !matches!(find(&record, id, EDIT)?.kind, ViewKind::Section { .. }) {
                return Err(bad(EDIT, ONLY_SECTION));
            }
            Some(Some(detail_region(on_plane.flatten(), on_sheet, || paper_map_of(s, &record, id, EDIT), "a section view's crop", EDIT)?))
        }
    };
    if request.set.source.is_some() || request.set.hide.is_some() || request.set.hide_bodies.is_some() {
        let source = request.set.source.as_ref().and_then(Option::as_ref).map(|chosen| chosen.occurrences.as_slice());
        // What the view leaves out before this edit stays saved even when the design no longer has it (#30331).
        let before = s.drawing(EDIT)?.resolve_view(id).ok();
        let kept_hide: Vec<Vec<u64>> = before.as_ref().and_then(|v| v.hide.value.as_deref()).unwrap_or_default().to_vec();
        let kept_bodies: Vec<HiddenBody> = before.as_ref().and_then(|v| v.hide_bodies.value.as_deref()).unwrap_or_default().to_vec();
        check_paths(s, source, request.set.hide.as_ref().and_then(Option::as_deref).unwrap_or_default(), &kept_hide, EDIT)?;
        let mut staged = Drawing::clone(s.drawing(EDIT)?);
        // With its crop: the edit may give a border too, which only a cropped section has.
        change(&mut staged, id, &request.set, &Found { crop, ..Found::default() })?;
        let resolved = staged.resolve_view(id).map_err(|e| bad(EDIT, e.to_string()))?;
        let all = crate::drawing_view::shown_by(&mut ViewSessions::new(s), &resolved);
        // The bodies it names now, in the session the view draws from: a configuration row's own.
        if let Some(Some(bodies)) = &request.set.hide_bodies {
            check_bodies(&all, &hidden_bodies(bodies), &kept_bodies, EDIT)?;
        }
        check_shows_bodies(&all, &resolved, EDIT)?;
    }
    let set = &request.set;
    // A detail's region given on the sheet goes onto its parent's plane through the parent's map.
    let boundary = if set.boundary.is_some() || set.boundary_mm.is_some() {
        let record = s.drawing(EDIT)?.clone();
        let ViewKind::Detail { parent, .. } = find(&record, id, EDIT)?.kind else { return Err(bad(EDIT, ONLY_DETAIL)) };
        Some(detail_region(set.boundary, set.boundary_mm, || paper_map_of(s, &record, parent, EDIT), DETAIL_REGION, EDIT)?)
    } else {
        None
    };
    let found = Found {
        view: set.view.as_ref().map(|view| direction_of(s, view, EDIT)).transpose()?,
        boundary,
        crop,
        exploded: set.exploded.as_ref().map(|chosen| chosen.as_ref().map(|chosen| exploded_of(s, chosen, EDIT)).transpose()).transpose()?,
        pose: set.pose.as_ref().map(|chosen| chosen.as_ref().map(|chosen| pose_of(s, chosen, EDIT)).transpose()).transpose()?,
        overlays: set.overlays.as_ref().map(|chosen| chosen.as_deref().map(|chosen| overlays_of(s, chosen, EDIT)).transpose()).transpose()?,
        configuration: set
            .configuration
            .as_ref()
            .map(|chosen| chosen.as_ref().map(|chosen| configuration_of(s, chosen, EDIT)).transpose())
            .transpose()?,
    };
    // A detail's or a crop's new region or scale keeps the least window the sheet draws, as placing one does.
    if found.boundary.is_some() || found.crop.is_some() || set.scale.is_some() {
        let mut staged = Drawing::clone(s.drawing(EDIT)?);
        change(&mut staged, id, set, &found)?;
        if let Some(ViewKind::Detail { boundary, .. }) = staged.view(id).map(|v| &v.kind) {
            let scale = staged.resolve_view(id).map_err(|e| bad(EDIT, e.to_string()))?.scale.value;
            let region = boundary.geometry().map_err(|e| bad(EDIT, e.to_string()))?;
            if !window_fits(region, scale) {
                return Err(bad(EDIT, format!("a detail is at least {MIN_WINDOW_MM} mm across on its paper: make the region or the scale larger")));
            }
        }
        check_crops_drawn(s.drawing(EDIT)?, &staged, EDIT)?;
        if let Some(crop) = staged.section_crop(id) {
            check_crop_shows(s, staged, id, &crop)?;
        }
    }
    let descendants: Vec<u64> = s.drawing(EDIT)?.with_projected(&BTreeSet::from([id])).into_iter().filter(|v| *v != id).collect();
    let apart = found.exploded.is_some() || found.pose.is_some() || found.overlays.is_some() || found.configuration.is_some();
    if apart || set.visual_style.is_some() || set.reference_style.is_some() || set.linked.is_some() || set.shows.is_some() {
        let mut staged = Drawing::clone(s.drawing(EDIT)?);
        change(&mut staged, id, set, &found)?;
        check_apart(&staged, std::iter::once(id).chain(descendants.iter().copied()), EDIT)?;
    }
    // What changes a view's size or place can take it, or the views lined up with it, off the sheet: a
    // turn changes its box.
    let resized = set.rotation.is_some()
        || set.scale.is_some()
        || set.place.is_some()
        || set.view.is_some()
        || set.line.is_some()
        || set.source.is_some()
        || set.hide.is_some()
        || set.hide_bodies.is_some()
        || set.shows.is_some()
        || set.reference_shown_percent.is_some()
        || set.axonometry.is_some()
        || found.boundary.is_some()
        || found.crop.is_some()
        || apart;
    let resolve = |d: &Drawing, ids: &[u64]| ids.iter().map(|id| d.resolve_view(*id).ok()).collect::<Vec<Option<ResolvedView>>>();
    let before = resolve(s.drawing(EDIT)?, &descendants);
    let slide = if set.line.is_some() { picture_slid(s, id, |d| change(d, id, set, &found).map(drop))? } else { None };
    let changed = s.edit_drawing(EDIT, |d| {
        let changed = d.keeping_children(id, |d| change(d, id, &request.set, &found))?;
        if let Some(by) = slide {
            d.slide_placed_on(id, by);
        }
        Ok(changed)
    })?;
    let after = resolve(s.drawing(EDIT)?, &descendants);
    let followers = descendants.iter().zip(before.iter().zip(&after)).filter(|(_, (b, a))| b != a).map(|(id, _)| ids::encode(*id)).collect();
    // It and the views lined up with it, when it moved or changed size, as the other commands that
    // place a view list them: none is moved back in.
    let outside = if resized {
        let views: Vec<u64> = std::iter::once(id).chain(s.drawing(EDIT)?.lined_up_with(id)).collect();
        outside_results(crate::drawing_view::outside(s, s.drawing(EDIT)?, &views, EDIT)?)
    } else {
        Vec::new()
    };
    let reply = EditResult { view: ids::encode(id), changed, followers, outside, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// Refuses `after`, an edited copy of `before`, when a cropped section would now be drawn smaller than
/// a window the sheet draws: one that follows the scale of its parent or its sheet shrinks with it.
pub(super) fn check_crops_drawn(before: &Drawing, after: &Drawing, cmd: &str) -> Result<()> {
    let fits = |d: &Drawing, id: u64| {
        let region = d.section_crop(id)?.geometry().ok()?;
        Some(window_fits(region, d.resolve_view(id).ok()?.scale.value))
    };
    match after.section_crops.keys().find(|view| fits(after, view.0) == Some(false) && fits(before, view.0) != Some(false)) {
        Some(view) => Err(bad(
            cmd,
            format!(
                "the cropped view {} would be less than {MIN_WINDOW_MM} mm across on its paper: make its crop or the scale larger",
                ids::encode(view.0)
            ),
        )),
        None => Ok(()),
    }
}

/// Whether section view `id` of `staged`, an edited copy of `s`'s drawing, still shows something once
/// cropped to `crop`: a window the sheet draws, over a part of what the whole view shows.
fn check_crop_shows(s: &Session, mut staged: Drawing, id: u64, crop: &SectionCrop) -> Result<()> {
    // What the drawing refuses in the edit is said first: the crop is read on an unturned view.
    staged.validate().map_err(|e| bad(EDIT, e.to_string()))?;
    let region = crop.geometry().map_err(|e| bad(EDIT, e.to_string()))?;
    staged.section_crops.remove(&HatchedSection(id));
    let whole = staged.resolve_view(id).map_err(|e| bad(EDIT, e.to_string()))?;
    if !window_fits(region, whole.scale.value) {
        return Err(bad(EDIT, format!("a cropped view is at least {MIN_WINDOW_MM} mm across on its paper: make the crop or the scale larger")));
    }
    let on = crate::drawing_view::on_sheet(s, &staged, id, EDIT)?;
    let centre = staged.view_centre(id).map_err(|e| bad(EDIT, e.to_string()))?;
    let frame = crate::drawing_view::view_frame(&whole, &on.extents, centre, EDIT)?;
    // With nothing to measure there is nothing to miss: the view shows its placeholder.
    // A circle beside a corner of the view reaches over it with its own box only, so it is measured itself.
    let meets = match crate::drawing_view::detail_window(&region, &frame) {
        Shape::Circle { centre, radius } => on.boundary.distance_to(centre) < radius,
        Shape::Rectangle(window) => window.overlaps(&on.boundary),
    };
    if on.unmeasured.is_none() && !meets {
        return Err(bad(EDIT, "the crop lies beside the view, so it would show nothing: put it over the section"));
    }
    Ok(())
}

/// How far `edit`, a new cutting line, slides the picture of section view `id` on the sheet: the cut
/// picture's middle stays on the view's place, so a line slid past a part of the model leaves the rest of
/// the picture somewhere else, and what is placed on it must go with it ([`Drawing::slide_placed_on`],
/// #32741). It stays by the same point of the model: a flip mirrors it with the picture
/// ([`Drawing::keeping_children`]) about the view's centre, and a revolved section's picture is at its
/// cutting line instead, so the way starts where the turn has put that point. A section turned to look
/// along another line shows other points: what is placed on it keeps its place from the picture's middle,
/// which only a revolved section's picture moves. The view keeps its place, as whoever put it there left
/// it. None when nothing is placed on the view, there is nothing to measure before or after, or the picture
/// stays. It cuts the section twice, so only when something would move.
fn picture_slid(s: &Session, id: u64, edit: impl FnOnce(&mut Drawing) -> Result<()>) -> Result<Option<Vec2>> {
    let was = s.drawing(EDIT)?;
    let mut now = Drawing::clone(was);
    if !now.slide_placed_on(id, Vec2::ZERO) {
        return Ok(None);
    }
    edit(&mut now)?;
    let on = |d: &Drawing| crate::drawing_view::view_on_sheet(s, d, id, false, EDIT).ok();
    let Some((was, now)) = on(was).zip(on(&now)) else { return Ok(None) };
    let (before, after) = (was.frame.basis(), now.frame.basis());
    let turned_round = |p: Vec2| after.dir_to_local(before.dir_to_world(p));
    let middle = before.to_world(was.middle);
    let stood = was.frame.to_paper(middle);
    let same_way = cad_geom::affine::directions_parallel(before.normal().into(), after.normal().into(), cad_geom::affine::PARALLEL_ANGLE);
    let by = if same_way { now.frame.to_paper(middle) - turned_round(stood) } else { now.frame.to_paper(after.to_world(now.middle)) - stood };
    Ok((by.len() > EPS).then_some(by))
}

/// The display settings a linked view takes from its parent: every inheritable one but the scale,
/// which keeps its own switch.
const DISPLAY_GROUP: usize = 5;

/// How many of the display settings `own` sets itself.
fn display_set(own: &ViewOverrides) -> usize {
    [
        own.visual_style.is_some(),
        own.reference_style.is_some(),
        own.reference_hides_model.is_some(),
        own.tangent_edges.is_some(),
        own.line_group.is_some(),
    ]
    .into_iter()
    .filter(|set| *set)
    .count()
}

/// View `id` of `d`, for `cmd`.
fn find<'a>(d: &'a Drawing, id: u64, cmd: &str) -> Result<&'a View> {
    d.view(id).ok_or_else(|| bad(cmd, format!("the drawing has no view {}", ids::encode(id))))
}

/// What an edit's choices name in the design, found there before it changes anything: a base view's
/// direction ([`direction_of`]), its exploded view ([`exploded_of`]), its position ([`pose_of`]), its
/// overlays ([`overlays_of`]) and its configuration ([`configuration_of`]), each `None` when the
/// edit leaves it.
#[derive(Default)]
struct Found {
    view: Option<ViewDirection>,
    /// A detail's region, on its parent's plane ([`detail_region`]).
    boundary: Option<DetailBoundary>,
    /// A section's crop, on its own plane; none within it takes the crop off.
    crop: Option<Option<DetailBoundary>>,
    exploded: Option<Option<Exploded>>,
    pose: Option<Option<Pose>>,
    overlays: Option<Option<Arc<[Pose]>>>,
    configuration: Option<Option<ViewConfiguration>>,
}

/// `set` made on view `id` of `d`, with what it names in the design as `found`: the fields it changes,
/// by name.
fn change(d: &mut Drawing, id: u64, set: &ViewSet, found: &Found) -> Result<Vec<String>> {
    let resolved = d.resolve_view(id).map_err(|e| bad(EDIT, e.to_string()))?;
    let at = d.view_index(id).ok_or_else(|| bad(EDIT, format!("the drawing has no view {}", ids::encode(id))))?;
    // A letter names one view: the drawing's own rule lets a hand edit double one, an edit never does.
    if let Some(letter) = set.label.as_ref().and_then(|parts| parts.letter.as_ref())
        && let Some(holder) = d.views.iter().find(|v| v.id != id && v.label.as_ref().is_some_and(|label| label.letter == *letter))
    {
        return Err(bad(EDIT, format!("view {} has the letter {letter}", ids::encode(holder.id))));
    }
    let sheet_scale = d.views.get(at).and_then(|view| d.own_scale(view.sheet));
    let revolved = d.is_revolved(id);
    let Some(view) = d.views.get_mut(at).map(std::sync::Arc::make_mut) else { return Ok(Vec::new()) };
    let before = view.clone();
    let unparented = view.kind.unparented();
    let own_direction = match view.kind {
        ViewKind::Flat { .. } => "a flat pattern view looks straight at its flat: only a base view's direction changes",
        _ => "a projected view looks from its side of its parent: only a base view's direction changes",
    };
    let own = &mut view.settings;
    if let Some(linked) = set.linked {
        if let Some(what) = unparented {
            return Err(bad(EDIT, format!("{what} has no parent to follow: `linked` is a projected view's")));
        }
        // Following: the display settings cleared. Its own: each at the value it has now.
        own.visual_style = (!linked).then_some(resolved.visual_style.value);
        own.reference_style = (!linked).then_some(resolved.reference_style.value);
        own.reference_hides_model = (!linked).then_some(resolved.reference_hides_model.value);
        own.tangent_edges = (!linked).then_some(resolved.tangent_edges.value);
        own.line_group = (!linked).then_some(resolved.line_group.value);
    }
    if let Some(scale) = set.scale {
        if let Some(what) = unparented.filter(|_| scale.is_none() && sheet_scale.is_none()) {
            return Err(bad(EDIT, format!("{what} has no parent to follow, and its sheet has no scale: it keeps a scale")));
        }
        own.scale = scale.map(|s| s.0);
    }
    if let Some(style) = set.visual_style {
        own.visual_style = style.map(|s| s.0);
    }
    if let Some(style) = set.reference_style {
        own.reference_style = style.map(|s| s.0);
    }
    if let Some(hides) = set.reference_hides_model {
        own.reference_hides_model = hides;
    }
    if let Some(edges) = set.tangent_edges {
        own.tangent_edges = edges.map(|e| e.0);
    }
    if let Some(group) = set.line_group {
        own.line_group = group.map(|g| g.0);
    }
    if let Some(source) = &set.source {
        own.occurrences = source.as_ref().map(|chosen| occurrence_paths(&chosen.occurrences));
    }
    if let Some(hide) = &set.hide {
        own.hide = hide.as_deref().map(occurrence_paths);
    }
    if let Some(bodies) = &set.hide_bodies {
        own.hide_bodies = bodies.as_deref().map(hidden_bodies);
    }
    if let Some(shows) = set.shows {
        own.shows = shows.map(|shows| shows.0);
    }
    if let Some(exploded) = found.exploded {
        own.exploded = exploded;
    }
    if let Some(pose) = &found.pose {
        own.pose = pose.clone();
    }
    if let Some(overlays) = &found.overlays {
        own.overlays = overlays.clone();
    }
    if let Some(configuration) = found.configuration {
        own.configuration = configuration;
    }
    if let Some(percent) = set.reference_shown_percent {
        view.reference_shown_percent = percent;
    }
    if let Some(name) = &set.name {
        view.name = name.trim().to_string();
    }
    if let Some(direction) = found.view {
        let ViewKind::Base { view: looking, .. } = &mut view.kind else { return Err(bad(EDIT, own_direction)) };
        *looking = direction;
    }
    if let Some(line) = &set.line {
        let what = before.kind.name();
        let ViewKind::Section { line: cut, .. } = &mut view.kind else {
            return Err(bad(EDIT, format!("only a section view has a cutting line, and this {what} view has none")));
        };
        *cut = line.line().map_err(|e| bad(EDIT, e))?;
    }
    if let Some(given) = set.axonometry {
        let ViewKind::Pictorial { axonometry, .. } = &mut view.kind else { return Err(bad(EDIT, ONLY_PICTORIAL)) };
        *axonometry = given.0;
    }
    // A section view's border is its crop's, set with it below.
    let of_crop = found.boundary.is_none() && matches!(view.kind, ViewKind::Section { .. });
    if !of_crop && (found.boundary.is_some() || set.border.is_some()) {
        let ViewKind::Detail { boundary, border, .. } = &mut view.kind else { return Err(bad(EDIT, ONLY_DETAIL)) };
        if let Some(region) = found.boundary {
            *boundary = region;
        }
        if let Some(on) = set.border {
            *border = on;
        }
    }
    if let Some(place) = set.place {
        if revolved {
            return Err(bad(EDIT, "a revolved section stays at its cutting line: move its parent view, or the line itself"));
        }
        view.place = place.0;
    }
    if let Some(degrees) = set.rotation {
        let was = view.rotation;
        view.rotation = kept_turn(degrees);
        // Both kept to 0.01°, so their difference kept is exact: a quarter turn stays exact.
        let by = kept_turn(view.rotation - was);
        turn_placed_on(d, id, by);
        turned_apart(d, id)?;
    }
    // Placed apart, it needs a letter; then its label is typed over.
    d.give_letter(id).map_err(|e| bad(EDIT, e.to_string()))?;
    if let Some(parts) = &set.label {
        if parts.show_cutting_line.is_some() && !d.view(id).is_some_and(|view| matches!(view.kind, ViewKind::Section { .. })) {
            return Err(bad(EDIT, "`show_cutting_line` is a section view's: no other view has a cutting line"));
        }
        let label = d.views.get_mut(at).map(Arc::make_mut).and_then(|view| view.label.as_mut());
        type_over(label.ok_or_else(|| bad(EDIT, "it has no label: a view placed apart from its projection place has one"))?, parts);
    }
    let mut changed = d.view(id).map(|after| changed_fields(&before, after)).unwrap_or_default();
    if let Some(hatch) = set.hatch_thin_faces {
        let current = d.hatch_thin_faces(id).ok_or_else(|| bad(EDIT, "only a non-offset section view can choose how to hatch thin faces"))?;
        if current != hatch {
            let section = HatchedSection(id);
            if hatch {
                d.thin_section_hatches.insert(section);
            } else {
                d.thin_section_hatches.remove(&section);
            }
            changed.push("hatch_thin_faces".into());
        }
    }
    if found.crop.is_some() || (of_crop && set.border.is_some()) {
        let before = d.section_crop(id);
        let mut after = match found.crop {
            Some(region) => region.map(|region| SectionCrop { region, border: before.is_some_and(|crop| crop.border) }),
            None => before,
        };
        if let Some(border) = set.border {
            after.as_mut().ok_or_else(|| bad(EDIT, "a section view has a border only while it is cropped: give `crop` too"))?.border = border;
        }
        for (name, differs) in [
            ("crop", before.map(|crop| crop.region) != after.map(|crop| crop.region)),
            ("border", before.is_some_and(|crop| crop.border) != after.is_some_and(|crop| crop.border)),
        ] {
            if differs {
                changed.push(name.into());
            }
        }
        match after {
            Some(crop) => d.section_crops.insert(HatchedSection(id), crop),
            None => d.section_crops.remove(&HatchedSection(id)),
        };
    }
    Ok(changed)
}

/// What is placed on view `id` of `d`, turned `degrees` anticlockwise about its centre with it, so it
/// stays where it was on its picture ([`Drawing::move_placed_on`]).
fn turn_placed_on(d: &mut Drawing, id: u64, degrees: f64) {
    if degrees != 0.0 {
        let (sin, cos) = turn_sin_cos(degrees);
        d.move_placed_on(id, |[x, y]| [x * cos - y * sin, x * sin + y * cos]);
    }
}

/// View `id` of `d`, when turned, and the views lined up with it, each placed apart where it is, with
/// its letter: a turned view's box middle isn't the line the two shared.
fn turned_apart(d: &mut Drawing, id: u64) -> Result<()> {
    if d.view(id).is_none_or(|view| view.rotation == 0.0) {
        return Ok(());
    }
    let lined_up = |view: &View| matches!((view.place, &view.kind), (ViewPlace::Aligned(_), ViewKind::Projected { parent, .. }) if *parent == id);
    // The turned view first, so it takes the first free letter: it is the one turned.
    let apart: Vec<u64> = std::iter::once(id).chain(d.views.iter().filter(|view| lined_up(view)).map(|view| view.id)).collect();
    for view in apart {
        let centre = d.view_centre(view).map_err(|e| bad(EDIT, e.to_string()))?;
        d.move_view(view, centre, true).map_err(|e| bad(EDIT, e.to_string()))?;
    }
    Ok(())
}

/// `parts` typed over `label`, each part only when given: words given are typed text from then on.
fn type_over(label: &mut ViewLabel, parts: &LabelSet) {
    for (text, given) in [(&mut label.letter, &parts.letter), (&mut label.name, &parts.name)] {
        if let Some(given) = given {
            text.clone_from(given);
        }
    }
    for (words, given) in [(&mut label.words, &parts.words), (&mut label.scale_words, &parts.scale_words)] {
        if let Some(given) = given {
            *words = PaperText::typed(given);
        }
    }
    let flags = [
        (&mut label.show_letter, parts.show_letter),
        (&mut label.show_cutting_line, parts.show_cutting_line),
        (&mut label.show_scale, parts.show_scale),
        (&mut label.shown, parts.shown),
    ];
    for (flag, given) in flags {
        if let Some(given) = given {
            *flag = given;
        }
    }
    if let Some(offset) = parts.offset {
        label.offset = offset;
    }
}

/// The names of the fields that differ between `a` and `b`, two states of one view.
fn changed_fields(a: &View, b: &View) -> Vec<String> {
    let (x, y) = (&a.settings, &b.settings);
    // A section's kind holds its line: a new line is `line`, not a new direction.
    let line = |view: &View| match &view.kind {
        ViewKind::Section { line, .. } => Some(line.clone()),
        _ => None,
    };
    let new_line = line(a) != line(b);
    let axonometry = |view: &View| match view.kind {
        ViewKind::Pictorial { axonometry, .. } => Some(axonometry),
        _ => None,
    };
    let new_axonometry = axonometry(a) != axonometry(b);
    let detail = |view: &View| match view.kind {
        ViewKind::Detail { boundary, border, .. } => Some((boundary, border)),
        _ => None,
    };
    let new_boundary = detail(a).map(|d| d.0) != detail(b).map(|d| d.0);
    let new_border = detail(a).map(|d| d.1) != detail(b).map(|d| d.1);
    let fields = [
        ("scale", x.scale != y.scale),
        ("visual_style", x.visual_style != y.visual_style),
        ("reference_style", x.reference_style != y.reference_style),
        ("reference_hides_model", x.reference_hides_model != y.reference_hides_model),
        ("tangent_edges", x.tangent_edges != y.tangent_edges),
        ("line_group", x.line_group != y.line_group),
        ("source", x.occurrences != y.occurrences),
        ("hide", x.hide != y.hide),
        ("hide_bodies", x.hide_bodies != y.hide_bodies),
        ("shows", x.shows != y.shows),
        ("exploded", x.exploded != y.exploded),
        ("pose", x.pose != y.pose),
        ("overlays", x.overlays != y.overlays),
        ("configuration", x.configuration != y.configuration),
        ("reference_shown_percent", a.reference_shown_percent != b.reference_shown_percent),
        ("view", a.kind != b.kind && !new_line && !new_axonometry && !new_boundary && !new_border),
        ("line", new_line),
        ("axonometry", new_axonometry),
        ("boundary", new_boundary),
        ("border", new_border),
        ("place", a.place != b.place),
        ("label", a.label != b.label),
        ("rotation", a.rotation != b.rotation),
        ("name", a.name != b.name),
    ];
    fields.into_iter().filter(|(_, changed)| *changed).map(|(name, _)| name.to_string()).collect()
}

/// Extents as the replies give them: measured on the display mesh, or a placeholder's and why.
/// The views [`crate::drawing_view::outside`] lists, as the commands answer them.
pub(super) fn outside_results(outside: Vec<(u64, OnSheet)>) -> Vec<OutsideResult> {
    let result = |(id, placed): (u64, OnSheet)| OutsideResult {
        view: ids::encode(id),
        boundary_mm: BoxResult { min: placed.boundary.min.into(), max: placed.boundary.max.into() },
        unmeasured: placed.unmeasured.map(Unmeasured::name),
    };
    outside.into_iter().map(result).collect()
}

/// What a view's extents were read from.
#[derive(Clone, Copy)]
enum MeasuredOn {
    Mesh,
    /// A flat pattern view's flat: its exact box.
    Flat,
    /// The outlines of a section's cut faces, for one that shows them alone: exact unless an edge is
    /// a free-form curve.
    CutFaces,
}

fn extents_result(extents: &Extents, unmeasured: Option<Unmeasured>, on: MeasuredOn) -> ExtentsResult {
    let (status, measured_on) = match on {
        MeasuredOn::Mesh => ("approximate", "display_mesh"),
        MeasuredOn::Flat => ("exact", "flat_pattern"),
        MeasuredOn::CutFaces => (if extents.error_mm > 0.0 { "approximate" } else { "exact" }, "cut_faces"),
    };
    ExtentsResult {
        min: extents.model.min.into(),
        max: extents.model.max.into(),
        error_mm: extents.error_mm,
        status: if unmeasured.is_some() { "placeholder" } else { status },
        provenance: unmeasured.map_or(measured_on, Unmeasured::name),
    }
}

/// An exploded choice as inspect shows it and a view saves it: `"assembled"`, or `{"view": id}`.
fn exploded_value(exploded: Exploded) -> Value {
    serde_json::to_value(exploded).unwrap_or(Value::Null)
}

/// A configuration as inspect shows it and a view saves it: `"active"`, or `{"row": id}`.
fn configuration_value(configuration: ViewConfiguration) -> Value {
    serde_json::to_value(configuration).unwrap_or(Value::Null)
}

/// Saved view `view`'s configuration as inspect shows it, where `own` is what the view sets itself, and
/// what it draws from `sessions`: the row its copy is put in, or else the design's active row while the
/// design is still in it, and the features the row fails to build that the design builds
/// ([`crate::drawing_view::ViewCopy`]).
fn configuration_result(sessions: &mut ViewSessions, view: &ResolvedView, own: Option<ViewConfiguration>) -> ConfigurationResult {
    let setting = setting(view.configuration, own, configuration_value);
    let choice = sessions.choice(view);
    // The answer the key already holds for a view of the active row: the design isn't compared again.
    let in_active = choice.row().is_none() && sessions.matches();
    let (drawn, errors) = match sessions.drawing(&choice) {
        Ok((from, failing)) => {
            let row = match choice.row() {
                Some(row) => from.doc.configs.row(RowKey::Id(row)),
                None => from.doc.configs.active_row().filter(|_| in_active),
            };
            (row.map(|row| DrawnRowResult { id: row.id, name: row.name.clone() }), failing.to_vec())
        }
        Err(_) => (None, Vec::new()),
    };
    ConfigurationResult { setting, drawn, errors }
}

/// `chosen` as a view saves it, for `cmd`: active, or a row of the design's configuration table found
/// by its id or its name, as `config.activate` finds one, saved by its id.
fn configuration_of(s: &Session, chosen: &ConfigurationParam, cmd: &str) -> Result<ViewConfiguration> {
    let key = match chosen {
        ConfigurationParam::Active => return Ok(ViewConfiguration::Active),
        ConfigurationParam::Id(id) => RowKey::Id(*id),
        ConfigurationParam::Name(name) => RowKey::Name(name),
    };
    let row = s.doc.configs.row(key).ok_or_else(|| bad(cmd, format!("no configuration `{key}` in the design")))?;
    Ok(ViewConfiguration::Row(row.id))
}

/// `chosen` as a view saves it, for `cmd`: assembled, or an exploded view of the design found by its
/// id or name, as `explode.show` finds one: a name several views share is refused with their ids.
fn exploded_of(s: &Session, chosen: &ExplodedParam, cmd: &str) -> Result<Exploded> {
    let views = &s.doc.assembly.exploded;
    let found = match chosen {
        ExplodedParam::Assembled => return Ok(Exploded::Assembled),
        ExplodedParam::Id(id) => views.iter().find(|v| v.id == *id).ok_or_else(|| id.to_string()),
        ExplodedParam::Name(name) => {
            let named = views.iter().filter(|v| v.name == *name || v.id.to_string() == *name).map(|v| (v.id, v));
            crate::params::unique_reference(cmd, "exploded view", name, named)?.ok_or_else(|| name.clone())
        }
    };
    found.map(|v| Exploded::View(v.id)).map_err(|key| bad(cmd, format!("no exploded view `{key}` in the design")))
}

/// `chosen` as a view saves it, for `cmd`: designed; each joint found by its id or name with its
/// values read as `joint.drive` reads them, then held to the record's limits ([`check_pose`]); or a
/// study found as `motion.play` finds it, at a whole step of its timeline.
fn pose_of(s: &Session, chosen: &PoseParam, cmd: &str) -> Result<Pose> {
    let given = match chosen {
        PoseParam::Designed => return Ok(Pose::Designed),
        PoseParam::Study(at) => return study_step_of(s, at, cmd).map(Pose::Study),
        PoseParam::Joints(given) => given,
    };
    // Bounded before any joint is looked up.
    if given.len() > MAX_POSE_JOINTS {
        return Err(bad(cmd, format!("a position sets at most {MAX_POSE_JOINTS} joints")));
    }
    let mut joints = Vec::with_capacity(given.len());
    for one in given {
        let id = super::joints::joint_id(s, Some(&one.joint), cmd)?;
        let joint = s.doc.assembly.joints.iter().find(|j| j.id == id).ok_or_else(|| bad(cmd, format!("no joint {id}")))?;
        let takes = joint.kind.dofs().len();
        if one.values.len() != takes {
            return Err(bad(cmd, format!("joint `{}` takes {takes} value{}", joint.name, if takes == 1 { "" } else { "s" })));
        }
        // A value's reason, said of its joint.
        let named = |e| match e {
            crate::EngineError::BadParams { msg, .. } => bad(cmd, format!("joint `{}`: {msg}", joint.name)),
            other => other,
        };
        let value = |(i, v)| {
            let x = super::joints::value(s, v, joint.kind.is_angle(i), cmd)?;
            if x.is_finite() { Ok(x) } else { Err(bad(cmd, "a value must be a finite number")) }
        };
        let values = one.values.iter().enumerate().map(|one| value(one).map_err(named));
        joints.push(JointPose { joint: id, values: values.collect::<Result<_>>()? });
    }
    let pose = Pose::Joints(joints.into());
    check_pose(&pose).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(pose)
}

/// `chosen` as a view saves its overlays, for `cmd`: at most [`MAX_OVERLAYS`] positions, counted before
/// any is looked up, each as [`pose_of`] reads one.
fn overlays_of(s: &Session, chosen: &[PoseParam], cmd: &str) -> Result<Arc<[Pose]>> {
    if chosen.len() > MAX_OVERLAYS {
        return Err(bad(cmd, format!("a view has at most {MAX_OVERLAYS} overlays")));
    }
    let overlays: Arc<[Pose]> = chosen.iter().map(|one| pose_of(s, one, cmd)).collect::<Result<_>>()?;
    check_overlays(&overlays).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(overlays)
}

/// `at` as a view saves it, for `cmd`: the study by its id, and a whole step of its timeline.
fn study_step_of(s: &Session, at: &StudyPoseParam, cmd: &str) -> Result<StudyStep> {
    let index = super::motion::study_index(s, &json!({"study": at.study}), cmd)?;
    let study = s.doc.assembly.studies.get(index).ok_or_else(|| bad(cmd, "no such motion study"))?;
    let step = at.step.as_u64().and_then(|step| u32::try_from(step).ok()).filter(|step| *step <= study.steps);
    let step = step.ok_or_else(|| bad(cmd, format!("`step` is a whole step of motion study `{}`: 0 to {}", study.name, study.steps)))?;
    Ok(StudyStep { id: study.id, step })
}

/// A position as inspect shows it and a view saves it: `"designed"`, `{"joints": [...]}`, or
/// `{"study": {"id": .., "step": ..}}`.
fn pose_value(pose: Pose) -> Value {
    serde_json::to_value(pose).unwrap_or(Value::Null)
}

/// Saved view `view`'s position as inspect shows it, where `own` is what the view sets itself; for a
/// position of its own, also what it draws from `sessions`: the joints it sets, or a study keys, at
/// the values they take, the joints `s`'s design no longer has, and the study step it draws.
fn pose_result(s: &Session, sessions: &mut ViewSessions, view: &ResolvedView, own: Option<Pose>) -> PoseResult {
    let choice = sessions.choice(view);
    PoseResult { drawn: position_result(s, sessions, &choice, &view.pose.value), setting: setting(view.pose.clone(), own, pose_value) }
}

/// Saved view `view`'s overlays as inspect shows them (#13048), where `own` is what the view sets
/// itself: each as [`pose_result`] shows a position, drawn as the view's own choice in it.
fn overlays_result(s: &Session, sessions: &mut ViewSessions, view: &ResolvedView, own: Option<Arc<[Pose]>>) -> OverlaysResult {
    let base = sessions.choice(view);
    let drawn = view.overlays.value.iter().map(|pose| position_result(s, sessions, &base.with_pose(pose), pose)).collect();
    let show = |overlays: Arc<[Pose]>| Value::Array(overlays.iter().cloned().map(pose_value).collect());
    OverlaysResult { setting: setting(view.overlays.clone(), own, show), drawn }
}

/// What position `pose` draws from `sessions` as the session keyed `choice`, for inspect: for one other
/// than the design's placement, the joints it sets, or a study keys, at the values they take, the
/// joints `s`'s design no longer has, and the study step it draws.
fn position_result(s: &Session, sessions: &mut ViewSessions, choice: &Choice, pose: &Pose) -> PositionResult {
    let (joints, study): (Vec<u64>, Option<StudyStepResult>) = match pose {
        Pose::Designed => return PositionResult::default(),
        Pose::Joints(joints) => (joints.iter().map(|j| j.joint).collect(), None),
        Pose::Study(at) => match at.drawn(&s.doc.assembly.studies) {
            Some((m, step)) => {
                // Each joint it keys once, as `motion.play` lists them.
                let keyed: BTreeSet<u64> = m.keys.iter().map(|k| k.joint).collect();
                (keyed.into_iter().collect(), Some(StudyStepResult { id: m.id, name: m.name.clone(), step }))
            }
            None => (Vec::new(), None),
        },
    };
    let skipped = crate::drawing_view::gone_joints(s, pose);
    let drawn = match sessions.drawing(choice) {
        Ok((posed, _)) => {
            // As the solver places them, after motion links: a screw's travel follows its turn.
            let active = posed.doc.active_assembly();
            let placed = solidcraft_doc::joints::joint_values(&active.assembly);
            joints
                .iter()
                .filter_map(|joint| active.assembly.joints.iter().find(|driven| driven.id == *joint))
                .map(|driven| DrawnJointResult {
                    joint: driven.id,
                    name: driven.name.clone(),
                    values: placed
                        .get(&driven.id)
                        .unwrap_or(&driven.values)
                        .iter()
                        .enumerate()
                        .map(|(i, v)| if driven.kind.is_angle(i) { v.to_degrees() } else { *v })
                        .collect(),
                })
                .collect()
        }
        Err(_) => Vec::new(),
    };
    PositionResult { drawn: Some(drawn), skipped: Some(skipped), study }
}

/// Refuses a drawing in which one of `views` draws its parts apart in a way it can't draw: a flat
/// pattern view exploded, posed or configured ([`crate::drawing_view::not_drawable_flat`]), or a
/// shaded view drawn apart ([`crate::drawing_view::not_drawable_apart`]).
fn check_apart(d: &Drawing, views: impl Iterator<Item = u64>, cmd: &str) -> Result<()> {
    for view in views {
        let Ok(resolved) = d.resolve_view(view) else { continue };
        let why = crate::drawing_view::not_drawable_flat(&resolved).or_else(|| crate::drawing_view::not_drawable_apart(&resolved));
        if let Some(why) = why {
            return Err(bad(cmd, why));
        }
        if let Some(apart) = crate::drawing_view::unsupported_centre_view(d, view)
            && (d.centre_marks.iter().any(|mark| mark.view == view)
                || d.centre_lines.iter().any(|line| line.view == view)
                || d.centre_circles.iter().any(|circle| circle.view == view))
        {
            return Err(bad(cmd, format!("not supported yet: {apart} with centre annotations")));
        }
        if let Some(apart) = crate::drawing_view::unsupported_centre_view(d, view)
            && d.view(view).is_some_and(|record| record.centre_marks.is_some())
        {
            return Err(bad(cmd, format!("not supported yet: {apart} with automatic centre marks enabled")));
        }
    }
    Ok(())
}

/// A resolved setting as inspect shows it: its value, where it comes from and what the view sets.
fn setting<T, U>(resolved: Setting<T>, own: Option<T>, show: impl Fn(T) -> U) -> SettingResult<U> {
    let (from, parent) = match resolved.set_by {
        SetBy::This => (FromResult::This, None),
        SetBy::Parent(id) => (FromResult::Parent, Some(ids::encode(id))),
        SetBy::Sheet => (FromResult::Sheet, None),
        SetBy::Drawing => (FromResult::Drawing, None),
        SetBy::Default => (FromResult::Default, None),
    };
    SettingResult { value: show(resolved.value), from, parent, set: own.map(&show) }
}

/// The sheet `named` names in `d` (its id or its one name), and its centre.
fn sheet_named(d: &Drawing, named: &str, cmd: &str) -> Result<(u64, Vec2)> {
    let at = d.sheet_index(named).map_err(|e| bad(cmd, e.to_string()))?;
    let sheet = d.sheets.get(at).ok_or_else(|| bad(cmd, format!("no sheet `{named}`")))?;
    Ok((sheet.id, sheet.sheet.size_mm().map_err(|e| bad(cmd, e.to_string()))? * 0.5))
}

fn move_view(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ViewMoveParams = crate::schema::read(DRAG, p)?;
    let id = request.view.resolve(s, DRAG)?;
    let moved = s.edit_drawing(DRAG, |d| d.move_view(id, request.to_mm.0, request.break_alignment).map_err(|e| bad(DRAG, e.to_string())))?;
    let d = s.drawing(DRAG)?;
    let place = PlaceParam(find(d, id, DRAG)?.place);
    let centre = d.view_centre(id).map_err(|e| bad(DRAG, e.to_string()))?;
    let outside = outside_results(crate::drawing_view::outside(s, d, &moved, DRAG)?);
    let followers = moved.iter().skip(1).map(|v| ids::encode(*v)).collect();
    let reply = ViewMoveResult { view: ids::encode(id), place, centre_mm: [centre.x, centre.y], followers, outside, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// The scale of the sheet view `id` is on, when it is a base or flat pattern view with none of its own:
/// the one it would lose on another sheet.
fn sheet_scale_of(d: &Drawing, id: u64) -> Option<Scale> {
    let view = d.view(id).filter(|view| view.kind.unparented().is_some() && view.settings.scale.is_none())?;
    d.own_scale(view.sheet)
}

fn move_to_sheet(s: &mut Session, p: &Value) -> Result<Value> {
    let request: MoveParams = crate::schema::read(MOVE, p)?;
    let id = request.view.resolve(s, MOVE)?;
    let (sheet, views) = s.edit_drawing(MOVE, |d| {
        let (sheet, middle) = sheet_named(d, &request.sheet, MOVE)?;
        let view = find(d, id, MOVE)?;
        if view.sheet == sheet {
            // Already on it: a position is a move on its sheet, by the one rule.
            return match request.position_mm {
                Some(to) => Ok((sheet, d.move_view(id, to.0, request.break_alignment).map_err(|e| bad(MOVE, e.to_string()))?)),
                None => Ok((sheet, Vec::new())),
            };
        }
        let lined = matches!(view.place, ViewPlace::Aligned(_));
        if lined && !request.break_alignment {
            return Err(bad(MOVE, "it is lined up with its parent, which stays on its sheet: give `break_alignment: true` to place it apart"));
        }
        let from = d.view_centre(id).map_err(|e| bad(MOVE, e.to_string()))?;
        let to = match request.position_mm {
            Some(p) => p.0,
            None if lined => middle,
            None => from,
        };
        let places = d.places_beside(id, to).map_err(|e| bad(MOVE, e.to_string()))?;
        // A move resizes nothing: a view at its sheet's scale keeps it as its own.
        let kept = sheet_scale_of(d, id);
        for (moved, place) in &places {
            if let Some(view) = d.view_index(*moved).and_then(|at| d.views.get_mut(at)) {
                let view = Arc::make_mut(view);
                view.sheet = sheet;
                view.place = *place;
                if *moved == id && kept.is_some() {
                    view.settings.scale = kept;
                }
            }
        }
        d.give_letter(id).map_err(|e| bad(MOVE, e.to_string()))?;
        Ok((sheet, places.into_iter().map(|(moved, _)| moved).collect()))
    })?;
    let outside = crate::drawing_view::outside(s, s.drawing(MOVE)?, &views, MOVE)?;
    to_sheet_answer(id, sheet, &views, outside)
}

fn copy_to_sheet(s: &mut Session, p: &Value) -> Result<Value> {
    let request: CopyParams = crate::schema::read(COPY, p)?;
    let id = request.view.resolve(s, COPY)?;
    let record = s.drawing(COPY)?.clone();
    let view = find(&record, id, COPY)?;
    if let Some(parent) = view.kind.parent().filter(|_| record.is_revolved(id)) {
        let parent = ids::encode(parent);
        let why = format!("a revolved section is drawn in its parent view: copy view {parent} with `with_linked: true`, and it is copied too");
        return Err(bad(COPY, why));
    }
    let linked = record.lined_up_with(id);
    let with_linked = match request.with_linked {
        Some(with) => with,
        None if linked.is_empty() => false,
        None => {
            let names = linked.iter().map(|v| ids::encode(*v)).collect::<Vec<_>>().join(", ");
            return Err(bad(COPY, format!("views {names} are lined up with it: give `with_linked` (true to copy them too, false for it alone)")));
        }
    };
    let originals: Vec<u64> = std::iter::once(id).chain(linked.into_iter().filter(|_| with_linked)).collect();
    // Each view's dimensions, balloons, notes, centre marks, centre lines, sketches, placed symbols,
    // feature control frames and manual weld annotations are part of what it shows, so they are
    // copied with it. Its datum features stay: a second one with the same letter would name a second
    // feature.
    let measured: Vec<u64> = record.dimensions.iter().filter(|d| originals.contains(&d.view)).map(|d| d.id).collect();
    let ballooned: Vec<u64> = record.balloons.iter().filter(|b| originals.contains(&b.view)).map(|b| b.id).collect();
    let marked: Vec<u64> = record.centre_marks.iter().filter(|m| originals.contains(&m.view)).map(|m| m.id).collect();
    let lined: Vec<u64> = record.centre_lines.iter().filter(|line| originals.contains(&line.view)).map(|line| line.id).collect();
    let circled: Vec<u64> = record.centre_circles.iter().filter(|circle| originals.contains(&circle.view)).map(|circle| circle.id).collect();
    let noted: Vec<u64> = record.notes.iter().filter(|n| n.anchor.view().is_some_and(|v| originals.contains(&v))).map(|n| n.id).collect();
    let sketched: Vec<u64> = record.sketches.iter().filter(|k| k.owner.view().is_some_and(|v| originals.contains(&v))).map(|k| k.id).collect();
    let placed: Vec<u64> = record.placed_symbols.iter().filter(|p| p.anchor.view().is_some_and(|v| originals.contains(&v))).map(|p| p.id).collect();
    let framed: Vec<u64> = record.feature_frames.iter().filter(|f| originals.contains(&f.view)).map(|f| f.id).collect();
    let welded: Vec<u64> = record.weld_annotations.iter().filter(|w| originals.contains(&w.view)).map(|w| w.id).collect();
    let mut copies = (0..originals.len()
        + measured.len()
        + ballooned.len()
        + marked.len()
        + lined.len()
        + circled.len()
        + noted.len()
        + sketched.len()
        + placed.len()
        + framed.len()
        + welded.len())
        .map(|_| record.allocate_id(&mut s.ids))
        .collect::<solidcraft_doc::Result<Vec<u64>>>()
        .map_err(|e| bad(COPY, e.to_string()))?;
    let mut dimension_copies = copies.split_off(originals.len());
    let mut balloon_copies = dimension_copies.split_off(measured.len());
    let mut mark_copies = balloon_copies.split_off(ballooned.len());
    let mut line_copies = mark_copies.split_off(marked.len());
    let mut circle_copies = line_copies.split_off(lined.len());
    let mut note_copies = circle_copies.split_off(circled.len());
    let mut sketch_copies = note_copies.split_off(noted.len());
    let mut placed_copies = sketch_copies.split_off(sketched.len());
    let mut frame_copies = placed_copies.split_off(placed.len());
    let weld_copies = frame_copies.split_off(framed.len());
    let copy_of = |old: u64| originals.iter().position(|o| *o == old).and_then(|i| copies.get(i)).copied();
    let sheet = s.edit_drawing(COPY, |d| {
        let (sheet, middle) = sheet_named(d, &request.sheet, COPY)?;
        let places = d.places_beside(id, request.position_mm.map_or(middle, |p| p.0)).map_err(|e| bad(COPY, e.to_string()))?;
        let resolved = d.resolve_view(id).map_err(|e| bad(COPY, e.to_string()))?;
        let mut made = Vec::with_capacity(copies.len());
        for (old, new) in originals.iter().zip(&copies) {
            let original = find(d, *old, COPY)?;
            let place = places.iter().find(|(v, _)| v == old).map_or(original.place, |(_, place)| *place);
            let mut view = View { id: *new, sheet, place, ..original.clone() };
            match &original.kind {
                // The copy follows none of the views it came from: a projected, pictorial or auxiliary
                // view copied alone is a base view, looking the way it did, with the settings it had as
                // its own. Its line group is its own only when its chain gave it: else it follows its
                // new sheet, as a base view copied does. Its tangent edges likewise: else it follows the
                // drawing's choice. A section view copied alone stays a section of its parent: its cut is
                // what it shows.
                ViewKind::Projected { .. } | ViewKind::Pictorial { .. } | ViewKind::Auxiliary { .. } | ViewKind::Looking { .. } if *old == id => {
                    view.kind = ViewKind::Base { source: resolved.source, view: looking(&resolved.basis) };
                    view.settings = ViewOverrides {
                        scale: Some(resolved.scale.value),
                        visual_style: Some(resolved.visual_style.value),
                        reference_style: Some(resolved.reference_style.value),
                        reference_hides_model: Some(resolved.reference_hides_model.value),
                        tangent_edges: matches!(resolved.tangent_edges.set_by, SetBy::This | SetBy::Parent(_))
                            .then_some(resolved.tangent_edges.value),
                        occurrences: resolved.occurrences.value.clone(),
                        hide: resolved.hide.value.clone(),
                        hide_bodies: resolved.hide_bodies.value.clone(),
                        shows: Some(resolved.shows.value).filter(|shows| *shows != Shows::All),
                        line_group: matches!(resolved.line_group.set_by, SetBy::This | SetBy::Parent(_)).then_some(resolved.line_group.value),
                        exploded: Some(resolved.exploded.value).filter(|exploded| *exploded != Exploded::Assembled),
                        pose: Some(resolved.pose.value.clone()).filter(|pose| *pose != Pose::Designed),
                        overlays: Some(resolved.overlays.value.clone()).filter(|overlays| !overlays.is_empty()),
                        configuration: Some(resolved.configuration.value).filter(|row| *row != ViewConfiguration::Active),
                    };
                    // Its automatic marks keep the kinds its parents gave them, as their own.
                    if let Some(rule) = view.centre_marks.as_mut().filter(|rule| rule.kinds.is_none()) {
                        rule.kinds = d.inherited_kinds(*old);
                    }
                }
                ViewKind::Projected { parent, side } => view.kind = ViewKind::Projected { parent: copy_of(*parent).unwrap_or(*parent), side: *side },
                ViewKind::Section { parent, line } => {
                    view.kind = ViewKind::Section { parent: copy_of(*parent).unwrap_or(*parent), line: line.clone() }
                }
                ViewKind::Pictorial { parent, diagonal, axonometry } => {
                    view.kind = ViewKind::Pictorial { parent: copy_of(*parent).unwrap_or(*parent), diagonal: *diagonal, axonometry: *axonometry }
                }
                ViewKind::Auxiliary { parent, toward } => {
                    view.kind = ViewKind::Auxiliary { parent: copy_of(*parent).unwrap_or(*parent), toward: *toward }
                }
                ViewKind::Looking { parent, toward, look } => {
                    view.kind = ViewKind::Looking { parent: copy_of(*parent).unwrap_or(*parent), toward: *toward, look: *look }
                }
                // A detail copied stays a detail of its parent, as a section does: its region is what
                // it shows.
                ViewKind::Detail { parent, boundary, border } => {
                    view.kind = ViewKind::Detail { parent: copy_of(*parent).unwrap_or(*parent), boundary: *boundary, border: *border }
                }
                // On another sheet, a copy of a view at its sheet's scale keeps that as its own.
                ViewKind::Base { .. } | ViewKind::Flat { .. } if original.sheet != sheet => {
                    view.settings.scale = sheet_scale_of(d, *old).or(original.settings.scale);
                }
                ViewKind::Base { .. } | ViewKind::Flat { .. } => {}
            }
            // A copy never shares its original's letter: one that needs a letter is given its own below.
            if !view.needs_letter() || d.is_revolved(*old) {
                view.label = None;
            }
            made.push(Arc::new(view));
        }
        d.add_views(made);
        for (original, copy) in originals.iter().zip(&copies) {
            if d.hatch_thin_faces(*original) == Some(true) {
                d.thin_section_hatches.insert(HatchedSection(*copy));
            }
            if let Some(only) = d.cut_only(*original) {
                d.cut_only_sections.insert(HatchedSection(*copy), only);
            }
            if let Some(crop) = d.section_crop(*original) {
                d.section_crops.insert(HatchedSection(*copy), crop);
            }
            d.give_letter(*copy).map_err(|e| bad(COPY, e.to_string()))?;
        }
        // A dimension, a note's leader or a placed symbol copied names the copies of the centre annotations
        // it names, made with it.
        let renamed = |originals: &[u64], copies: &[u64], id: &mut u64| match originals.iter().position(|c| c == id) {
            Some(at) => copies.get(at).map(|copy| *id = *copy),
            None => Some(()),
        };
        let renamed_end = |end: &mut CentreEnd| match end {
            CentreEnd::Mark(mark) => renamed(&marked, &mark_copies, mark),
            CentreEnd::LineEnd { line, .. } | CentreEnd::Line(line) => renamed(&lined, &line_copies, line),
            CentreEnd::Circle(circle) => renamed(&circled, &circle_copies, circle),
            CentreEnd::Point(_) | CentreEnd::Edge(_) => Some(()),
        };
        let copied: Vec<Arc<Dimension>> = measured
            .iter()
            .zip(&dimension_copies)
            .filter_map(|(old, new)| {
                let original = d.dimension(*old)?;
                // A chain's or a set's centre point, as a distance between centres names the same end.
                let renamed_point = |point: &mut ModelPoint| match point {
                    ModelPoint::Centre(CentrePoint::Mark(mark)) => renamed(&marked, &mark_copies, mark),
                    ModelPoint::Centre(CentrePoint::LineEnd { line, .. }) => renamed(&lined, &line_copies, line),
                    ModelPoint::Centre(CentrePoint::Circle(circle)) => renamed(&circled, &circle_copies, circle),
                    ModelPoint::Body(_) | ModelPoint::Intersection(_) | ModelPoint::Crossing(_) => Some(()),
                };
                let mut kind = original.kind.clone();
                match &mut kind {
                    DimensionKind::Pitch { circle, .. } => renamed(&circled, &circle_copies, circle)?,
                    DimensionKind::Centres { a, b, .. } => {
                        renamed_end(a)?;
                        renamed_end(b)?;
                    }
                    DimensionKind::CentreAngle { a, b, .. } => {
                        for line in [a, b] {
                            match line {
                                AngleLine::Line(line) => renamed(&lined, &line_copies, line)?,
                                AngleLine::Radius { circle, .. } => renamed(&circled, &circle_copies, circle)?,
                                AngleLine::Edge(_) => {}
                            }
                        }
                    }
                    DimensionKind::Chain { points, .. } => {
                        for point in points {
                            renamed_point(point)?;
                        }
                    }
                    DimensionKind::Baseline { origin, targets, .. } | DimensionKind::Ordinate { origin, targets, .. } => {
                        for point in std::iter::once(origin).chain(targets) {
                            renamed_point(point)?;
                        }
                    }
                    _ => {}
                }
                // A copy shows no model dimension: its original still does, and each shows once.
                Some(Arc::new(Dimension { id: *new, view: copy_of(original.view)?, kind, from_model: None, ..original.clone() }))
            })
            .collect();
        d.add_dimensions(copied);
        let copied: Vec<Arc<Balloon>> = ballooned
            .iter()
            .zip(&balloon_copies)
            .filter_map(|(old, new)| {
                let original = d.balloons.by_id(*old)?;
                Some(Arc::new(Balloon { id: *new, view: copy_of(original.view)?, ..original.clone() }))
            })
            .collect();
        d.balloons.add(copied);
        let copied: Vec<Arc<Note>> = noted
            .iter()
            .zip(&note_copies)
            .filter_map(|(old, new)| {
                let original = d.notes.by_id(*old)?;
                let mut note = Note { id: *new, anchor: original.anchor.on_view(copy_of(original.anchor.view()?)?), ..original.clone() };
                note.centre_ends_mut().try_for_each(renamed_end)?;
                Some(Arc::new(note))
            })
            .collect();
        d.notes.add(copied);
        let copied: Vec<Arc<CentreMark>> = marked
            .iter()
            .zip(&mark_copies)
            .filter_map(|(old, new)| {
                let original = d.centre_mark(*old)?;
                Some(Arc::new(CentreMark { id: *new, view: copy_of(original.view)?, ..original.clone() }))
            })
            .collect();
        d.add_centre_marks(copied);
        let copied: Vec<Arc<CentreLine>> = lined
            .iter()
            .zip(&line_copies)
            .filter_map(|(old, new)| {
                let original = d.centre_line(*old)?;
                Some(Arc::new(CentreLine { id: *new, view: copy_of(original.view)?, ..original.clone() }))
            })
            .collect();
        d.add_centre_lines(copied);
        let copied: Vec<Arc<CentreCircle>> = circled
            .iter()
            .zip(&circle_copies)
            .filter_map(|(old, new)| {
                let original = d.centre_circle(*old)?;
                Some(Arc::new(CentreCircle { id: *new, view: copy_of(original.view)?, ..original.clone() }))
            })
            .collect();
        d.add_centre_circles(copied);
        let copied: Vec<Arc<SheetSketch>> = sketched
            .iter()
            .zip(&sketch_copies)
            .filter_map(|(old, new)| {
                let original = d.sheet_sketch(*old)?;
                Some(Arc::new(SheetSketch { id: *new, owner: Owner::View(copy_of(original.owner.view()?)?), ..(**original).clone() }))
            })
            .collect();
        d.sketches.extend(copied);
        let copied: Vec<Arc<PlacedSymbol>> = placed
            .iter()
            .zip(&placed_copies)
            .filter_map(|(old, new)| {
                let original = d.placed_symbols.by_id(*old)?;
                let mut anchor = original.anchor.on_view(copy_of(original.anchor.view()?)?);
                anchor.centre_mut().map_or(Some(()), renamed_end)?;
                Some(Arc::new(PlacedSymbol { id: *new, anchor, ..original.clone() }))
            })
            .collect();
        d.placed_symbols.add(copied);
        let copied: Vec<Arc<FeatureFrame>> = framed
            .iter()
            .zip(&frame_copies)
            .filter_map(|(old, new)| {
                let original = d.feature_frame(*old)?;
                // A frame on a size goes on the copy of its dimension.
                let controls = match original.controls {
                    Controls::Dimension(size) => Controls::Dimension(*dimension_copies.get(measured.iter().position(|m| *m == size)?)?),
                    ref line => line.clone(),
                };
                Some(Arc::new(FeatureFrame { id: *new, view: copy_of(original.view)?, controls, ..original.clone() }))
            })
            .collect();
        d.feature_frames.add(copied);
        let copied: Vec<Arc<WeldAnnotation>> = welded
            .iter()
            .zip(&weld_copies)
            .filter_map(|(old, new)| {
                let original = d.weld_annotation(*old)?;
                Some(Arc::new(WeldAnnotation { id: *new, view: copy_of(original.view)?, ..original.clone() }))
            })
            .collect();
        d.weld_annotations.add(copied);
        Ok(sheet)
    })?;
    let first = copies.first().copied().unwrap_or_default();
    let outside = crate::drawing_view::outside(s, s.drawing(COPY)?, &copies, COPY)?;
    to_sheet_answer(first, sheet, &copies, outside)
}

fn base(s: &mut Session, p: &Value) -> Result<Value> {
    let request: BaseParams = crate::schema::read(BASE, p)?;
    let record = s.drawing(BASE)?.clone();
    let (sheet, middle) = sheet_named(&record, &request.sheet, BASE)?;
    // The design it is in, else the first it draws: read through the one accessor.
    let source =
        record.own_source().or_else(|| record.sources.first().map(|source| source.id)).ok_or_else(|| bad(BASE, "the drawing draws no design"))?;
    s.drawn(&record, source).map_err(|why| bad(BASE, why.to_string()))?;
    let chosen = request.source.as_ref().map(|chosen| chosen.occurrences.as_slice());
    check_paths(s, chosen, request.hide.as_deref().unwrap_or_default(), &[], BASE)?;
    let direction = direction_of(s, &request.view.unwrap_or_default(), BASE)?;
    let mut position = request.position_mm.map_or(middle, |p| p.0);
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(BASE, e.to_string()))?;
    let settings = ViewOverrides {
        scale: request.scale.map(|scale| scale.0),
        visual_style: request.visual_style.map(|style| style.0),
        reference_style: request.reference_style.map(|style| style.0),
        reference_hides_model: request.reference_hides_model,
        tangent_edges: request.tangent_edges.map(|edges| edges.0),
        occurrences: chosen.map(occurrence_paths),
        hide: request.hide.as_deref().map(occurrence_paths),
        hide_bodies: request.hide_bodies.as_deref().map(hidden_bodies),
        shows: request.shows.map(|shows| shows.0),
        line_group: None,
        exploded: request.exploded.as_ref().map(|chosen| exploded_of(s, chosen, BASE)).transpose()?,
        pose: request.pose.as_ref().map(|chosen| pose_of(s, chosen, BASE)).transpose()?,
        overlays: request.overlays.as_deref().map(|chosen| overlays_of(s, chosen, BASE)).transpose()?,
        configuration: request.configuration.as_ref().map(|chosen| configuration_of(s, chosen, BASE)).transpose()?,
    };
    let place = ViewPlace::At([position.x, position.y]);
    let kind = ViewKind::Base { source, view: direction };
    let percent = request.reference_shown_percent.unwrap_or(0.0);
    let mut view = View {
        id,
        sheet,
        kind,
        place,
        settings,
        reference_shown_percent: percent,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    };
    // On a sheet with a scale, a view given none follows it, and nothing is fitted.
    let follows = view.settings.scale.is_none() && record.own_scale(sheet).is_some();
    // The record's rules first, at 1:1 unless it has a scale, so a bad direction, percent or place
    // is refused as the record says; then what it shows; then the fitted scale, which is saved. With
    // nothing to measure, 1:1.
    let one = Scale::new(1.0, 1.0).map_err(|e| bad(BASE, e.to_string()))?;
    let mut staged = Drawing::clone(&record);
    staged.add_views([Arc::new(View {
        settings: ViewOverrides { scale: view.settings.scale.or((!follows).then_some(one)), ..view.settings.clone() },
        ..view.clone()
    })]);
    staged.validate().map_err(|e| bad(BASE, e.to_string()))?;
    check_apart(&staged, std::iter::once(id), BASE)?;
    let resolved = staged.resolve_view(id).map_err(|e| bad(BASE, e.to_string()))?;
    let mut sessions = ViewSessions::new(s);
    let shown = crate::drawing_view::shown_by(&mut sessions, &resolved);
    check_bodies(&shown, view.settings.hide_bodies.as_deref().unwrap_or_default(), &[], BASE)?;
    check_shows_bodies(&shown, &resolved, BASE)?;
    let mut fitted = false;
    if view.settings.scale.is_none() && !follows {
        let room = Room::on(crate::drawing_view::paper(&staged, sheet, BASE)?.as_ref(), BASE)?;
        // Fitted to the box it is placed by, its overlays included.
        let drawn = crate::drawing_view::DrawnView::new(s, resolved.clone());
        let measured = crate::drawing_view::measured(&shown, &drawn).ok();
        fitted = measured.is_some();
        view.settings.scale = Some(match measured {
            Some((set, extents)) => {
                let shown = crate::drawing_view::drawn_box(&mut sessions, &drawn, &set, &extents);
                match request.position_mm {
                    Some(_) => fit(&extents, shown, position, room, BASE)?,
                    None => {
                        let (scale, at) = fit_unplaced(&extents, shown, middle, room, BASE)?;
                        position = at;
                        scale
                    }
                }
            }
            None => one,
        });
        view.place = ViewPlace::At([position.x, position.y]);
    }
    s.edit_drawing(BASE, |d| {
        d.add_views([Arc::new(view)]);
        super::drawing_auto_mark::start_new_views(d, &[id]);
        Ok(())
    })?;
    created(s, BASE, id, fitted)
}

fn projected(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ProjectedParams = crate::schema::read(PROJECTED, p)?;
    let record = s.drawing(PROJECTED)?.clone();
    let (parent, sheet) = find(&record, request.parent.resolve(s, PROJECTED)?, PROJECTED).map(|v| (v.id, v.sheet))?;
    let beside = request.side.0;
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(PROJECTED, e.to_string()))?;
    let parent_centre = record.view_centre(parent).map_err(|e| bad(PROJECTED, e.to_string()))?;
    let (kind, staged_place) = match (beside, request.axonometry) {
        (Beside::Side(side), None) => (ViewKind::Projected { parent, side }, ViewPlace::Aligned(side.along(parent_centre))),
        (Beside::Side(_), Some(_)) => return Err(bad(PROJECTED, ONLY_PICTORIAL)),
        (Beside::Diagonal(diagonal), axonometry) => {
            let axonometry = axonometry.unwrap_or_default().0;
            (ViewKind::Pictorial { parent, diagonal, axonometry }, ViewPlace::At([parent_centre.x, parent_centre.y]))
        }
    };
    let place = request.place.map_or(staged_place, |place| place.0);
    let mut view = View {
        id,
        sheet,
        kind,
        place,
        settings: ViewOverrides::default(),
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    };
    if request.place.is_none() {
        // Staged on its parent's centre to measure it, then moved until its boundary is the gap past
        // its parent's: along the free axis beside it, along both axes on a diagonal.
        let mut staged = Drawing::clone(&record);
        staged.add_views([Arc::new(view.clone())]);
        staged.validate().map_err(|e| bad(PROJECTED, e.to_string()))?;
        let centre = place_beside(s, &staged, parent, id, beside, PROJECTED)?;
        view.place = match beside {
            Beside::Side(side) => ViewPlace::Aligned(side.along(centre)),
            Beside::Diagonal(_) => ViewPlace::At([centre.x, centre.y]),
        };
    }
    // A view lined up on the wrong side of its parent reads as the other projection (#32894).
    let warning = match (beside, view.place) {
        (Beside::Side(side), ViewPlace::Aligned(along)) if request.place.is_some() => wrong_side(side, along, side.along(parent_centre)),
        _ => None,
    };
    s.edit_drawing(PROJECTED, |d| {
        d.add_views([Arc::new(view)]);
        super::drawing_auto_mark::start_new_views(d, &[id]);
        d.give_letter(id).map_err(|e| bad(PROJECTED, e.to_string()))
    })?;
    let mut reply = created(s, PROJECTED, id, false)?;
    if let Some(warning) = warning {
        reply["warnings"] = json!([warning]);
    }
    Ok(reply)
}

/// The warning when a view asked for on `side` is lined up at `along`, on or past its parent's
/// centre `parent` the other way; `along` is a place on the sheet, not a distance from the parent.
fn wrong_side(side: ProjectedSide, along: f64, parent: f64) -> Option<String> {
    let (past, axis, asked) = match side {
        ProjectedSide::Right => (along > parent, "x", "right of"),
        ProjectedSide::Left => (along < parent, "x", "left of"),
        ProjectedSide::Above => (along > parent, "y", "above"),
        ProjectedSide::Below => (along < parent, "y", "below"),
    };
    (!past).then(|| {
        format!(
            "`place.aligned` is the view centre's {axis} on the sheet, not a distance from its parent: {along} mm doesn't put it {asked} its parent, whose centre is at {axis} {parent} mm"
        )
    })
}

fn auxiliary(s: &mut Session, p: &Value) -> Result<Value> {
    let request: AuxiliaryParams = crate::schema::read(AUXILIARY, p)?;
    let record = s.drawing(AUXILIARY)?.clone();
    let (parent, sheet) = find(&record, request.parent.resolve(s, AUXILIARY)?, AUXILIARY).map(|v| (v.id, v.sheet))?;
    record.can_project_from(parent).map_err(|e| bad(AUXILIARY, e.to_string()))?;
    let basis = record.resolve_view(parent).map_err(|e| bad(AUXILIARY, e.to_string()))?.basis;
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(AUXILIARY, e.to_string()))?;
    // Every read draws from one set of sessions, so a parent of another configuration is copied once.
    if request.mode == Some(AuxiliaryMode::AlongReference) {
        return along_reference(s, &record, (parent, sheet, id), &basis, &request);
    }
    let mut sessions = ViewSessions::new(s);
    // The edge or the face, exactly, from the model: which way the view looks is a model decision.
    // Read on the session the parent draws from, as a dimension's pick is, so a posed, exploded or
    // configured parent gives it where it draws it (#13048).
    let what = {
        let on = sessions.of_view(&record, parent);
        match (&request.edge, &request.face) {
            (Some(edge), None) => {
                let named = on.doc.edge_reference(&on.model, &edge.pick, &edge.path).map_err(|why| bad(AUXILIARY, why.to_string()))?;
                check_drawn(s, &record, parent, [Reference::Edge(&named)], AUXILIARY)?;
                let [start, end] = on.doc.edge_line(&on.model, &edge.pick, &edge.path).map_err(|why| bad(AUXILIARY, why.to_string()))?;
                FoldFor::Line { start, end }
            }
            (None, Some(face)) => {
                let named = on.doc.face_reference(&on.model, &face.pick, &face.path).map_err(|why| bad(AUXILIARY, why.to_string()))?;
                check_drawn(s, &record, parent, [Reference::Face(&named)], AUXILIARY)?;
                let (point, normal) = on.doc.face_plane(&on.model, &face.pick, &face.path).map_err(|why| bad(AUXILIARY, why.to_string()))?;
                FoldFor::Face { point, normal }
            }
            _ => return Err(bad(AUXILIARY, "give the edge or the face to look square to: one of them")),
        }
    };
    // What the parent shows, measured once: its middle picks the side and its boundary the place.
    let theirs = crate::drawing_view::on_sheet_from(&mut sessions, &record, parent, AUXILIARY)?;
    let side = match request.toward {
        Some(toward) => FoldSide::Toward(Vec2::from(toward)),
        None => FoldSide::AwayFrom(theirs.extents.model.center()),
    };
    let toward = auxiliary_side(&basis, what, side).map_err(fold_refused)?;
    let parent_centre = record.view_centre(parent).map_err(|e| bad(AUXILIARY, e.to_string()))?;
    let place = request.place.map_or(ViewPlace::At([parent_centre.x, parent_centre.y]), |place| place.0);
    let kind = ViewKind::Auxiliary { parent, toward: [toward.x, toward.y] };
    let mut view = View {
        id,
        sheet,
        kind,
        place,
        settings: ViewOverrides::default(),
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    };
    // Staged (on its parent's centre unless placed): the record's rules, then measured to unfold it.
    let mut staged = Drawing::clone(&record);
    staged.add_views([Arc::new(view.clone())]);
    staged.validate().map_err(|e| bad(AUXILIARY, e.to_string()))?;
    if request.place.is_none() {
        view.place = ViewPlace::At(unfolded(&mut sessions, &staged, parent, &theirs, id, toward, true)?);
    }
    s.edit_drawing(AUXILIARY, |d| {
        d.add_views([Arc::new(view)]);
        super::drawing_auto_mark::start_new_views(d, &[id]);
        d.give_letter(id).map_err(|e| bad(AUXILIARY, e.to_string()))
    })?;
    created(s, AUXILIARY, id, false)
}

/// The auxiliary view of `drawing.view.auxiliary` in `along_reference` mode: its parent seen along
/// the picked edge or square onto the picked face, the direction read exactly from the model and
/// saved ([`ViewKind::Looking`]). It sits on the side of its parent it is seen from (`toward`, or the
/// image of the way the viewer stands on the parent's paper, flipped in first angle) with its
/// boundary [`DEFAULT_GAP_MM`] past the parent's, unless placed.
fn along_reference(
    s: &mut Session,
    record: &Drawing,
    (parent, sheet, id): (u64, u64, u64),
    basis: &Plane,
    request: &AuxiliaryParams,
) -> Result<Value> {
    let mut sessions = ViewSessions::new(s);
    let look = {
        let on = sessions.of_view(record, parent);
        match (&request.edge, &request.face) {
            (Some(edge), None) => {
                let named = on.doc.edge_reference(&on.model, &edge.pick, &edge.path).map_err(|why| bad(AUXILIARY, why.to_string()))?;
                check_drawn(s, record, parent, [Reference::Edge(&named)], AUXILIARY)?;
                let [start, end] = on.doc.edge_line(&on.model, &edge.pick, &edge.path).map_err(|why| bad(AUXILIARY, why.to_string()))?;
                affine::directed_unit([end.x - start.x, end.y - start.y, end.z - start.z])
            }
            (None, Some(face)) => {
                let named = on.doc.face_reference(&on.model, &face.pick, &face.path).map_err(|why| bad(AUXILIARY, why.to_string()))?;
                check_drawn(s, record, parent, [Reference::Face(&named)], AUXILIARY)?;
                let (_, normal) = on.doc.face_plane(&on.model, &face.pick, &face.path).map_err(|why| bad(AUXILIARY, why.to_string()))?;
                affine::directed_unit([-normal.x, -normal.y, -normal.z])
            }
            _ => return Err(bad(AUXILIARY, "give the edge or the face to look along: one of them")),
        }
    }
    .ok_or_else(|| bad(AUXILIARY, "the edge or the face has no direction to look along: it isn't finite, or has no length"))?;
    let theirs = crate::drawing_view::on_sheet_from(&mut sessions, record, parent, AUXILIARY)?;
    // The side it is seen from: the viewer stands on `-look`, which the parent's paper shows as
    // `(-look . x, -look . y)`; in first angle the view sits on the other side.
    let toward = match request.toward {
        Some(toward) => planar::unit_between([0.0, 0.0], toward),
        None => {
            let stands = [-look[0], -look[1], -look[2]];
            let sign = if record.projection == Projection::First { -1.0 } else { 1.0 };
            let image = [affine::distance_along([0.0; 3], basis.x.into(), stands), affine::distance_along([0.0; 3], basis.y.into(), stands)];
            planar::unit_between([0.0, 0.0], [sign * image[0], sign * image[1]])
        }
    }
    .ok_or_else(|| {
        bad(AUXILIARY, "the view looks along its parent's own axis, or toward has no length: give toward as a direction on the parent's paper")
    })?;
    let toward = Vec2::new(toward[0], toward[1]);
    let parent_centre = record.view_centre(parent).map_err(|e| bad(AUXILIARY, e.to_string()))?;
    let place = request.place.map_or(ViewPlace::At([parent_centre.x, parent_centre.y]), |place| place.0);
    let kind = ViewKind::Looking { parent, toward: [toward.x, toward.y], look };
    let mut view = View {
        id,
        sheet,
        kind,
        place,
        settings: ViewOverrides::default(),
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    };
    let mut staged = Drawing::clone(record);
    staged.add_views([Arc::new(view.clone())]);
    staged.validate().map_err(|e| bad(AUXILIARY, e.to_string()))?;
    if request.place.is_none() {
        view.place = ViewPlace::At(unfolded(&mut sessions, &staged, parent, &theirs, id, toward, false)?);
    }
    s.edit_drawing(AUXILIARY, |d| {
        d.add_views([Arc::new(view)]);
        super::drawing_auto_mark::start_new_views(d, &[id]);
        d.give_letter(id).map_err(|e| bad(AUXILIARY, e.to_string()))
    })?;
    created(s, AUXILIARY, id, false)
}

/// Where auxiliary view `id`, staged on its parent's centre in `staged`, goes: moved so the basis
/// origin the two views share is at one place on paper, so each point of the model keeps its place
/// along the fold line, as its parent unfolds; then along its side `toward` until its boundary is the
/// gap past its parent's (`theirs`, as [`crate::drawing_view::on_sheet`] gives it) on the first axis
/// it clears. [`default_view_shift`] can then slide it along the same projectors to fit the sheet.
fn unfolded(sessions: &mut ViewSessions, staged: &Drawing, parent: u64, theirs: &OnSheet, id: u64, toward: Vec2, lined_up: bool) -> Result<[f64; 2]> {
    let origin = staged.resolve_view(parent).map_err(|e| bad(AUXILIARY, e.to_string()))?.basis.origin;
    // Where a view placed as `placed` shows the shared origin.
    let shows_origin = |view: u64, placed: &OnSheet| -> Result<Vec2> {
        let resolved = staged.resolve_view(view).map_err(|e| bad(AUXILIARY, e.to_string()))?;
        let centre = staged.view_centre(view).map_err(|e| bad(AUXILIARY, e.to_string()))?;
        let frame = crate::drawing_view::frame(resolved.basis, resolved.scale.value, &placed.extents.model, centre, AUXILIARY)?;
        Ok(frame.to_paper(origin))
    };
    let ours = crate::drawing_view::on_sheet_from(sessions, staged, id, AUXILIARY)?;
    // A view that looks along a reference has no fold line to line up across: it is not shifted to
    // line up, and starts from its parent's centre before it slides along `toward` below.
    let shift = if lined_up { shows_origin(parent, theirs)? - shows_origin(id, &ours)? } else { Vec2::new(0.0, 0.0) };
    let (lo, hi) = (ours.boundary.min + shift, ours.boundary.max + shift);
    let (their_lo, their_hi) = (theirs.boundary.min, theirs.boundary.max);
    // How far along `toward` its box clears theirs by the gap on one axis: on an axis it doesn't
    // move along, never. It is clear for any distance past the least of the two.
    let clears = |q: f64, lo: f64, hi: f64, their_lo: f64, their_hi: f64| match q {
        q if q > 0.0 => (their_hi + DEFAULT_GAP_MM - lo) / q,
        q if q < 0.0 => (their_lo - DEFAULT_GAP_MM - hi) / q,
        _ => f64::INFINITY,
    };
    let default = toward * clears(toward.x, lo.x, hi.x, their_lo.x, their_hi.x).min(clears(toward.y, lo.y, hi.y, their_lo.y, their_hi.y));
    let centre = staged.view_centre(id).map_err(|e| bad(AUXILIARY, e.to_string()))? + shift + default;
    let (others, room) = others_on_sheet(sessions, staged, id, AUXILIARY)?;
    let at_default = Aabb2 { min: lo + default, max: hi + default };
    let centre = centre + default_view_shift(at_default, theirs.boundary, &others, &room, toward).unwrap_or(Vec2::ZERO);
    Ok([centre.x, centre.y])
}

/// Why no auxiliary view looks square to what was given, in words, with what fits: the one place a
/// [`FoldRefusal`] is worded.
fn fold_refused(why: FoldRefusal) -> crate::EngineError {
    let words = match why {
        FoldRefusal::Frame => "the parent view's basis isn't orthonormal".to_string(),
        FoldRefusal::Input => "toward has no length, or the edge or face isn't finite: give toward as a direction".to_string(),
        FoldRefusal::EndOn => "the parent view sees the edge end-on, as a point: give an edge it shows as a line".to_string(),
        FoldRefusal::NotEdgeOn { angle } => {
            format!(
                "the parent view doesn't see the face edge-on: it is turned {:.2}° from edge-on; give a face it shows as a line",
                angle.to_degrees()
            )
        }
        FoldRefusal::AlongFoldLine => "toward is along the fold line: give a side across it".to_string(),
    };
    bad(AUXILIARY, words)
}

/// Which view `drawing.view.projected` would make at a point `offset_mm` from its parent's centre:
/// the nearest of eight directions ([`Beside::of_offset`]), its basis by the record's one rule
/// ([`Beside::basis`]) and the parent's scale. A parent no view is made from answers `none` with the
/// record's reason, so a preview asking each frame never meets an error for it.
fn projection_for(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ProjectionForParams = crate::schema::read(PROJECTION_FOR, p)?;
    let d = s.drawing(PROJECTION_FOR)?;
    let parent = find(d, request.parent.resolve(s, PROJECTION_FOR)?, PROJECTION_FOR)?.id;
    let [dx, dy] = request.offset_mm;
    if ![dx, dy].iter().all(|v| v.is_finite() && v.abs() <= MAX_OFFSET_MM) {
        return Err(bad(PROJECTION_FOR, format!("offset_mm is two numbers, each at most {MAX_OFFSET_MM} mm either way")));
    }
    let projection = snake_name(d.projection);
    let none = |why: String| ProjectionForResult {
        kind: "none",
        side: None,
        lined_up: false,
        direction: None,
        scale: None,
        projection: projection.clone(),
        why: Some(why),
    };
    let reply = match (Beside::of_offset(Vec2::new(dx, dy)), d.can_project_from(parent)) {
        (_, Err(e)) => none(e.to_string()),
        (None, Ok(())) => none("on the parent's centre".into()),
        (Some(beside), Ok(())) => {
            let resolved = d.resolve_view(parent).map_err(|e| bad(PROJECTION_FOR, e.to_string()))?;
            let axonometry = request.axonometry.unwrap_or_default().0;
            let basis = beside.basis(&resolved.basis, d.projection, axonometry).map_err(|e| bad(PROJECTION_FOR, e.to_string()))?;
            let scale = resolved.scale.value;
            let lined_up = matches!(beside, Beside::Side(_));
            ProjectionForResult {
                kind: if lined_up { "orthographic" } else { "pictorial" },
                side: Some(snake_name(beside)),
                lined_up,
                direction: Some(direction(&basis)),
                scale: Some(ScaleResult { text: scale.to_string(), factor: scale.factor(), fitted: false }),
                projection: projection.clone(),
                why: None,
            }
        }
    };
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

fn standard(s: &mut Session, p: &Value) -> Result<Value> {
    let request: StandardParams = crate::schema::read(STANDARD, p)?;
    let record = s.drawing(STANDARD)?.clone();
    let (drawing, reply) = plan_standard(s, &record, request)?;
    s.edit_drawing(STANDARD, |d| {
        *d = drawing;
        Ok(())
    })?;
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

pub(super) fn first_standard_views(s: &mut Session, drawing: &Drawing) -> Result<Drawing> {
    let sheet = drawing.sheets.first().ok_or_else(|| bad(STANDARD, "the drawing has no sheet"))?;
    let request = StandardParams { sheet: ids::encode(sheet.id), view: None, scale: None, gap_mm: None, iso: None };
    plan_standard(s, drawing, request).map(|(drawing, _)| drawing)
}

fn plan_standard(s: &mut Session, record: &Drawing, request: StandardParams) -> Result<(Drawing, StandardResult)> {
    let floor = request.gap_mm.unwrap_or(ROW_MM);
    if !(floor.is_finite() && (0.0..=MAX_STANDARD_GAP_MM).contains(&floor)) {
        return Err(bad(STANDARD, format!("gap_mm is 0 to {MAX_STANDARD_GAP_MM} mm")));
    }
    let (sheet, middle) = sheet_named(record, &request.sheet, STANDARD)?;
    let source = record.sources.first().map(|source| source.id).ok_or_else(|| bad(STANDARD, "the drawing draws no design"))?;
    let direction = direction_of(s, &request.view.unwrap_or_default(), STANDARD)?;
    let with_iso = request.iso.unwrap_or(true);
    let (top_side, right_side) = match record.projection {
        Projection::Third => (ProjectedSide::Above, ProjectedSide::Right),
        Projection::First => (ProjectedSide::Below, ProjectedSide::Left),
    };
    // The corner the top and right views share. Of a front view this is iso front-right in either
    // projection: above right in third angle, below left in first.
    let iso_diagonal = match record.projection {
        Projection::Third => Diagonal::AboveRight,
        Projection::First => Diagonal::BelowLeft,
    };
    // Four ids the drawing doesn't have, each new: each staged as a stand-in while the next is found.
    let mut taken = record.clone();
    let mut ids = [0u64; 4];
    for id in &mut ids {
        *id = taken.allocate_id(&mut s.ids).map_err(|e| bad(STANDARD, e.to_string()))?;
        taken.add_views([Arc::new(View {
            id: *id,
            sheet,
            kind: ViewKind::Base { source, view: direction },
            place: ViewPlace::At([0.0, 0.0]),
            settings: ViewOverrides::default(),
            reference_shown_percent: 0.0,
            label: None,
            centre_marks: None,
            rotation: 0.0,
            breaks: None,
            name: String::new(),
        })]);
    }
    let [main, top, right, iso] = ids;
    let count = if with_iso { 4 } else { 3 };
    let made = &ids[..count];
    let one = Scale::new(1.0, 1.0).map_err(|e| bad(STANDARD, e.to_string()))?;
    let views = |scale: Scale, at: [Vec2; 4]| -> Vec<View> {
        let base = |id, view, at: Vec2| View {
            id,
            sheet,
            kind: ViewKind::Base { source, view },
            place: ViewPlace::At([at.x, at.y]),
            settings: ViewOverrides { scale: Some(scale), ..ViewOverrides::default() },
            reference_shown_percent: 0.0,
            label: None,
            centre_marks: None,
            rotation: 0.0,
            breaks: None,
            name: String::new(),
        };
        let projected = |id, side: ProjectedSide, at: Vec2| View {
            id,
            sheet,
            kind: ViewKind::Projected { parent: main, side },
            place: ViewPlace::Aligned(side.along(at)),
            settings: ViewOverrides::default(),
            reference_shown_percent: 0.0,
            label: None,
            centre_marks: None,
            rotation: 0.0,
            breaks: None,
            name: String::new(),
        };
        let mut views = vec![base(main, direction, at[0]), projected(top, top_side, at[1]), projected(right, right_side, at[2])];
        if with_iso {
            // A pictorial child of the main view, not a second base locked to iso front-right, so a
            // later change to the main view's orientation redraws it.
            views.push(View {
                id: iso,
                sheet,
                kind: ViewKind::Pictorial { parent: main, diagonal: iso_diagonal, axonometry: Axonometry::Isometric },
                place: ViewPlace::At([at[3].x, at[3].y]),
                settings: ViewOverrides::default(),
                reference_shown_percent: 0.0,
                label: None,
                centre_marks: None,
                rotation: 0.0,
                breaks: None,
                name: String::new(),
            });
        }
        views
    };
    let stage = |views: Vec<View>| -> Result<Drawing> {
        let mut staged = record.clone();
        staged.add_views(views.into_iter().map(Arc::new));
        staged.validate().map_err(|e| bad(STANDARD, e.to_string()))?;
        Ok(staged)
    };
    // Measured at 1:1 round the sheet's middle: each view's size, and how far its boundary's middle
    // is from its centre, both of which scale with it.
    let staged = stage(views(one, [middle; 4]))?;
    check_apart(&staged, made.iter().copied(), STANDARD)?;
    let resolved = staged.resolve_view(main).map_err(|e| bad(STANDARD, e.to_string()))?;
    check_shows_bodies(&crate::drawing_view::shown_by(&mut ViewSessions::new(s), &resolved), &resolved, STANDARD)?;
    let (mut size, mut off) = ([Vec2::ZERO; 4], [Vec2::ZERO; 4]);
    for (i, id) in made.iter().enumerate() {
        let boundary = crate::drawing_view::on_sheet(s, &staged, *id, STANDARD)?.boundary;
        let centre = staged.view_centre(*id).map_err(|e| bad(STANDARD, e.to_string()))?;
        size[i] = boundary.size();
        off[i] = boundary.center() - centre;
    }
    let paper = crate::drawing_view::sheet(&staged, sheet, STANDARD)?;
    let room = Room::on(crate::drawing_view::paper(&staged, sheet, STANDARD)?.as_ref(), STANDARD)?;
    let width = paper.sheet.size_mm().map_err(|e| bad(STANDARD, e.to_string()))?.x;
    let (side_left, side_below) = (matches!(right_side, ProjectedSide::Left), matches!(top_side, ProjectedSide::Below));
    let grid = |factor: f64| Grid { size: size.map(|s| s * factor), side_left, side_below };
    // Each view's centre for its boundary's middle: the boundary's middle is `off` from the centre.
    let centres = |factor: f64, middles: [Vec2; 4]| -> [Vec2; 4] { std::array::from_fn(|i| middles[i] - off[i] * factor) };
    let holds = |staged: &Drawing| -> Result<bool> {
        for id in made {
            if !room.holds(&crate::drawing_view::on_sheet(s, staged, *id, STANDARD)?.boundary) {
                return Ok(false);
            }
        }
        Ok(true)
    };
    let (scale, chosen, fitted) = match request.scale {
        Some(scale) => {
            let (factor, grid) = (scale.0.factor(), grid(scale.0.factor()));
            // A given scale that leaves no room at all is centred, as far apart as asked; `outside` lists it.
            let middles = spread(&grid, room, 0.0).map_or_else(|| grid.centred(room.space, floor * BETWEEN_PER_EDGE), |(middles, _)| middles);
            (scale.0, stage(views(scale.0, centres(factor, middles)))?, false)
        }
        None => {
            // The views at `scale` with their boundaries' middles at `middles`, staged, when they stay in the room. A
            // place past the record's limits at a large scale isn't one that fits.
            let place = |scale: Scale, middles: [Vec2; 4]| -> Result<Option<Drawing>> {
                let Ok(staged) = stage(views(scale, centres(scale.factor(), middles))) else { return Ok(None) };
                Ok(holds(&staged)?.then_some(staged))
            };
            let found = match request.gap_mm {
                // A caller's own gap_mm is kept or refused, with no cap.
                Some(_) => {
                    let mut found = None;
                    for scale in PRESETS.iter().copied() {
                        let Some((middles, _)) = spread(&grid(scale.factor()), room, floor) else { continue };
                        if let Some(staged) = place(scale, middles)? {
                            found = Some((scale, staged));
                            break;
                        }
                    }
                    found
                }
                None => self_scaled(grid, room, width, place)?,
            };
            let (scale, staged) = found.ok_or_else(|| {
                let presets = format!("from {} to {}", PRESETS.first().map(Scale::to_string).unwrap_or_default(), PRESETS.last().map(Scale::to_string).unwrap_or_default());
                let kept = match request.gap_mm {
                    Some(gap) => format!("{gap} mm from its border and title block and twice that apart"),
                    None => format!("even {DEFAULT_GAP_MM} mm apart with no room round them"),
                };
                bad(STANDARD, format!("the views fit the sheet's drawing area, {kept}, at no preset scale {presets}: give a scale, a smaller gap_mm or a larger sheet"))
            })?;
            (scale, staged, true)
        }
    };
    let outside = crate::drawing_view::outside(s, &chosen, made, STANDARD)?;
    let reply = StandardResult {
        view: ids::encode(main),
        top: ids::encode(top),
        right: ids::encode(right),
        iso: with_iso.then(|| ids::encode(iso)),
        sheet: ids::encode(sheet),
        scale: ScaleResult { text: scale.to_string(), factor: scale.factor(), fitted },
        outside: outside_results(outside),
        param_warnings: Vec::new(),
    };
    // The main view first, so its children start as it does.
    let mut chosen = chosen;
    super::drawing_auto_mark::start_new_views(&mut chosen, made);
    Ok((chosen, reply))
}

/// The standard views at one scale: each one's boundary size on paper, in the order main, top, right and
/// isometric, and the sides the drawing's projection puts the top and right views on. They sit in two
/// columns and two rows: the main view's and the sides'.
struct Grid {
    size: [Vec2; 4],
    /// The side column (the right view's) is left of the main view's: first angle.
    side_left: bool,
    /// The side row (the top view's) is below the main view's: first angle.
    side_below: bool,
}

impl Grid {
    /// The main column's and the side column's widths.
    fn widths(&self) -> (f64, f64) {
        (self.size[0].x.max(self.size[1].x), self.size[2].x.max(self.size[3].x))
    }

    /// The main row's and the side row's heights.
    fn heights(&self) -> (f64, f64) {
        (self.size[0].y.max(self.size[2].y), self.size[1].y.max(self.size[3].y))
    }

    /// The columns' widths, left to right.
    fn cols(&self) -> [f64; 2] {
        let (main, side) = self.widths();
        if self.side_left { [side, main] } else { [main, side] }
    }

    /// The rows' heights, bottom to top.
    fn rows(&self) -> [f64; 2] {
        let (main, side) = self.heights();
        if self.side_below { [side, main] } else { [main, side] }
    }

    /// Each view's boundary middle with the gaps `gx` (left, between, right) and `gy` (bottom, between, top)
    /// from `origin`. The top and right views sit on the gap next to the main view, whatever the isometric
    /// view beside them takes; the isometric view sits in the middle of its corner.
    fn middles(&self, origin: Vec2, gx: [f64; 3], gy: [f64; 3]) -> [Vec2; 4] {
        let ((main_col, side_col), (main_row, side_row)) = (self.widths(), self.heights());
        let (x0, y0) = (origin.x + gx[0], origin.y + gy[0]);
        let (x1, y1) = (x0 + self.cols()[0] + gx[1], y0 + self.rows()[0] + gy[1]);
        let (main_x0, side_x0) = if self.side_left { (x1, x0) } else { (x0, x1) };
        let (main_y0, side_y0) = if self.side_below { (y1, y0) } else { (y0, y1) };
        let main = Vec2::new(main_x0 + main_col / 2.0, main_y0 + main_row / 2.0);
        let top_y = if self.side_below { side_y0 + side_row - self.size[1].y / 2.0 } else { side_y0 + self.size[1].y / 2.0 };
        let right_x = if self.side_left { side_x0 + side_col - self.size[2].x / 2.0 } else { side_x0 + self.size[2].x / 2.0 };
        [main, Vec2::new(main.x, top_y), Vec2::new(right_x, main.y), Vec2::new(side_x0 + side_col / 2.0, side_y0 + side_row / 2.0)]
    }

    /// Each view's boundary for its middle.
    fn boxes(&self, middles: [Vec2; 4]) -> [Aabb2; 4] {
        std::array::from_fn(|i| Aabb2 { min: middles[i] - self.size[i] / 2.0, max: middles[i] + self.size[i] / 2.0 })
    }

    /// The views centred in `space`, `between` apart: where a given scale that fits nowhere puts them.
    fn centred(&self, space: Aabb2, between: f64) -> [Vec2; 4] {
        let total = Vec2::new(self.cols().iter().sum::<f64>() + between, self.rows().iter().sum::<f64>() + between);
        self.middles(space.center() - total / 2.0, [0.0, between, 0.0], [0.0, between, 0.0])
    }
}

/// The gaps (columns left to right, rows bottom to top) that keep `edge` from every view to `room`'s border
/// and title block and `BETWEEN_PER_EDGE` times it between the views, with the spare room shared out in the
/// same proportion; `None` when no gaps do. The views level with the title block move up or down away from
/// it until they clear it, or, when they can't, sideways away from it.
fn gaps_for(grid: &Grid, room: Room, edge: f64) -> Option<([f64; 3], [f64; 3])> {
    let r = BETWEEN_PER_EDGE;
    let share = |free: f64| -> [f64; 3] { [free / (2.0 + r), free * r / (2.0 + r), free / (2.0 + r)] };
    let space = room.space;
    let (free_x, free_y) = (space.size().x - grid.cols().iter().sum::<f64>(), space.size().y - grid.rows().iter().sum::<f64>());
    let (slack_x, slack_y) = (free_x - (2.0 + r) * edge, free_y - (2.0 + r) * edge);
    if !(slack_x >= 0.0 && slack_y >= 0.0) {
        return None;
    }
    let Some(clear) = room.inset(edge).block else { return Some((share(free_x), share(free_y))) };
    let (low, left) = (clear.center().y < space.center().y, clear.center().x < space.center().x);
    // The gaps with the views pressed to the low (left or bottom) side or the high side: `edge` there, `r * edge`
    // between, and the slack on the far side.
    let pressed = |slack: f64, to_low: bool| if to_low { [edge, r * edge, edge + slack] } else { [edge + slack, r * edge, edge] };
    // The gaps with at least `near` on the low or the high side, and the rest shared r : 1 between and beyond.
    let settled = |free: f64, near: f64, at_low: bool| {
        let near = share(free)[0].max(near);
        let rest = free - near;
        if at_low { [near, rest * r / (1.0 + r), rest / (1.0 + r)] } else { [rest / (1.0 + r), rest * r / (1.0 + r), near] }
    };
    let drawn = |b: &&Aabb2| b.size().x > 0.0 && b.size().y > 0.0;
    // Up or down: pressed to the block's side, the gap there grows until every view level with it clears it.
    let boxes = grid.boxes(grid.middles(space.min, share(free_x), pressed(slack_y, low)));
    let across = boxes.iter().filter(drawn).filter(|b| b.max.x > clear.min.x && b.min.x < clear.max.x);
    let short = across.map(|b| if low { clear.max.y - b.min.y } else { b.max.y - clear.min.y }).fold(0.0, f64::max);
    if short <= slack_y {
        return Some((share(free_x), settled(free_y, edge + short, low)));
    }
    // Or sideways: pressed away from the block, the gaps away from it grow only while every view level with it
    // still clears it.
    let boxes = grid.boxes(grid.middles(space.min, pressed(slack_x, !left), share(free_y)));
    let up = boxes.iter().filter(drawn).filter(|b| b.max.y > clear.min.y && b.min.y < clear.max.y);
    let past = up.map(|b| if left { clear.max.x - b.min.x } else { b.max.x - clear.min.x }).fold(f64::NEG_INFINITY, f64::max);
    (past <= 0.0).then(|| {
        let far = share(free_x)[0].min(edge - past / (1.0 + r));
        let near = free_x - (1.0 + r) * far;
        let gx = if left { [near, r * far, far] } else { [far, r * far, near] };
        (gx, share(free_y))
    })
}

/// The largest edge gap [`gaps_for`] can keep, and each view's boundary middle with it; `None` when it is
/// under `floor`. The gap is found by halving: a larger gap fits only where a smaller one does.
fn spread(grid: &Grid, room: Room, floor: f64) -> Option<([Vec2; 4], f64)> {
    let (mut fits, mut too_big) = (0.0, room.space.size().x.min(room.space.size().y));
    gaps_for(grid, room, fits)?;
    for _ in 0..50 {
        let mid = (fits + too_big) / 2.0;
        if gaps_for(grid, room, mid).is_some() {
            fits = mid;
        } else {
            too_big = mid;
        }
    }
    // Halving nears the largest gap from below, so it never lands on a floor that fits exactly: the floor itself
    // is tried, and refused just below when it doesn't fit.
    let fits = fits.max(floor);
    let (gx, gy) = gaps_for(grid, room, fits)?;
    let (gx, gy) = within_ratio(gx, gy, MAX_GAP_RATIO);
    Some((grid.middles(room.space.min, gx, gy), fits))
}

/// The gaps `gx` and `gy` (outside, between, outside) with the gap between the views on each axis at most `ratio`
/// times the other's. The room that frees on an axis goes to its two outside gaps in their proportion (evenly when
/// both are 0), so every view moves inward, away from the border and the title block.
fn within_ratio(gx: [f64; 3], gy: [f64; 3], ratio: f64) -> ([f64; 3], [f64; 3]) {
    let capped = |g: [f64; 3], between: f64| {
        let (freed, outside) = ((g[1] - between).max(0.0), g[0] + g[2]);
        let low = if outside > 0.0 { freed * g[0] / outside } else { freed / 2.0 };
        [g[0] + low, g[1] - freed, g[2] + freed - low]
    };
    (capped(gx, ratio * gy[1]), capped(gy, ratio * gx[1]))
}

/// The scale the standard views pick for themselves, and what `place` makes of the views at it (it stages them:
/// `None` when they leave the room or the record's limits). Only the presets at which the main view takes at most
/// [`MAX_VIEW_SHARE`] of the sheet's `width` are tried. The largest of them at which the views fit packed
/// [`DEFAULT_GAP_MM`] apart ([`packed`], where they went before they kept any room) sets how small they may go: a
/// row of dimensions' room ([`ROW_MM`]) round them is kept at the largest preset that holds it, down to
/// [`ALLOWED_SHRINK`] of that scale; below it they go packed. `None` when they fit nowhere. `grid` gives the views
/// at a scale factor.
fn self_scaled<T>(
    grid: impl Fn(f64) -> Grid,
    room: Room,
    width: f64,
    mut place: impl FnMut(Scale, [Vec2; 4]) -> Result<Option<T>>,
) -> Result<Option<(Scale, T)>> {
    let capped = || PRESETS.iter().copied().filter(|scale| grid(scale.factor()).size[0].x <= MAX_VIEW_SHARE * width);
    let mut tight = None;
    for scale in capped() {
        let Some(middles) = packed(&grid(scale.factor()), room, DEFAULT_GAP_MM) else { continue };
        if let Some(placed) = place(scale, middles)? {
            tight = Some((scale, placed));
            break;
        }
    }
    let least = tight.as_ref().map_or(0.0, |(scale, _)| ALLOWED_SHRINK * scale.factor());
    for scale in capped().take_while(|scale| scale.factor() + EPS >= least) {
        let Some((middles, _)) = spread(&grid(scale.factor()), room, ROW_MM) else { continue };
        if let Some(placed) = place(scale, middles)? {
            return Ok(Some((scale, placed)));
        }
    }
    Ok(tight)
}

/// The views `between` apart and centred, with no room round them: in the room above or below the title block,
/// else beside it, or in the whole room with no block; `None` when no such room holds them.
fn packed(grid: &Grid, room: Room, between: f64) -> Option<[Vec2; 4]> {
    let group = Vec2::new(grid.cols().iter().sum::<f64>() + between, grid.rows().iter().sum::<f64>() + between);
    let space = room.space;
    let rooms = match room.block {
        None => [Some(space), None],
        Some(block) => {
            let (low, left) = (block.center().y < space.center().y, block.center().x < space.center().x);
            let off_y = if low {
                Aabb2 { min: Vec2::new(space.min.x, block.max.y), max: space.max }
            } else {
                Aabb2 { min: space.min, max: Vec2::new(space.max.x, block.min.y) }
            };
            let off_x = if left {
                Aabb2 { min: Vec2::new(block.max.x, space.min.y), max: space.max }
            } else {
                Aabb2 { min: space.min, max: Vec2::new(block.min.x, space.max.y) }
            };
            [Some(off_y), Some(off_x)]
        }
    };
    rooms.into_iter().flatten().find(|r| r.size().x >= group.x && r.size().y >= group.y).map(|r| grid.centred(r, between))
}

/// Resolve only current exact flat geometry. The selection is never stored, so later model edits
/// retain the resulting ordinary rotation rather than silently attaching to a different bend row.
fn flat_alignment(
    sheet: &solidcraft_doc::SurfaceSheet,
    align: FlatAlignment,
    turn: solidcraft_doc::drawing::view::QuarterTurn,
    rotation: f64,
    cmd: &str,
) -> Result<f64> {
    use cad_geom::view_orientation::{aligned_rotation, longest_straight};
    use solidcraft_kernel::api::record::Seg2;

    let (edge, vertical) = match align {
        FlatAlignment::Bend(pick) => {
            let bends = sheet.bend_infos();
            let bend = bends
                .iter()
                .find(|bend| bend.index == pick.bend)
                .ok_or_else(|| bad(cmd, format!("the flat has no current bend numbered {}", pick.bend)))?;
            ([bend.start, bend.end], matches!(pick.to, FlatAlignmentAxis::Vertical))
        }
        FlatAlignment::Edge(_) => {
            let edges = sheet.regions.iter().flat_map(|region| &region.outer.segs).filter_map(|seg| match seg {
                Seg2::Line { a, b } => Some([*a, *b]),
                _ => None,
            });
            (longest_straight(edges).map_err(|why| bad(cmd, why.to_string()))?, false)
        }
    };
    aligned_rotation(edge, vertical, f64::from(u16::from(turn)), rotation).map(kept_turn).map_err(|why| bad(cmd, why.to_string()))
}

fn flat(s: &mut Session, p: &Value) -> Result<Value> {
    let request: FlatParams = crate::schema::read(FLAT, p)?;
    if request.align.is_some() && request.turn.is_some() {
        return Err(bad(FLAT, "give `align` or `turn`, not both"));
    }
    let record = s.drawing(FLAT)?.clone();
    let (sheet, middle) = sheet_named(&record, &request.sheet, FLAT)?;
    let source = record.sources.first().map(|source| source.id).ok_or_else(|| bad(FLAT, "the drawing draws no design"))?;
    // The body as sheet.flat_pattern finds it: the view saves its name, so it draws that body after
    // others are made.
    let shown = super::sheet::flat_sheet(s, request.body.as_deref(), FLAT)?;
    let rotation = request.align.map(|align| flat_alignment(&shown, align, Default::default(), 0.0, FLAT)).transpose()?.unwrap_or(0.0);
    let reply = super::sheet::at_design_rigor(s, || super::sheet::surface_flat_json_with_summary(&shown, false))?;
    let body = reply.get("body").and_then(Value::as_str).ok_or_else(|| bad(FLAT, "the flat pattern names no body"))?.to_string();
    let turn = request.turn.map(|turn| turn.0).unwrap_or_default();
    let position = request.position_mm.map_or(middle, |p| p.0);
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(FLAT, e.to_string()))?;
    let kind = ViewKind::Flat { source, body, turn };
    let one = Scale::new(1.0, 1.0).map_err(|e| bad(FLAT, e.to_string()))?;
    let settings = ViewOverrides { scale: Some(request.scale.map_or(one, |scale| scale.0)), ..ViewOverrides::default() };
    let mut view = View {
        id,
        sheet,
        kind,
        place: ViewPlace::At([position.x, position.y]),
        settings,
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation,
        name: String::new(),
    };
    // The record's rules first, at 1:1 unless a scale is given; then the fitted scale, which is saved.
    let mut staged = Drawing::clone(&record);
    staged.add_views([Arc::new(view.clone())]);
    staged.validate().map_err(|e| bad(FLAT, e.to_string()))?;
    // The flat is read once, for the fit and the reply both: a large flat takes seconds to read.
    let flat = crate::drawing_view::flat_from(&reply, turn, view.rotation, FLAT)?;
    if request.scale.is_none() {
        let model = flat.model;
        let room = Room::on(crate::drawing_view::paper(&staged, sheet, FLAT)?.as_ref(), FLAT)?;
        let extents = Extents { model, error_mm: 0.0, bodies: 1, about: None };
        let (scale, at) = match request.position_mm {
            Some(_) => (fit(&extents, model, position, room, FLAT)?, position),
            None => fit_unplaced(&extents, model, middle, room, FLAT)?,
        };
        view.settings.scale = Some(scale);
        view.place = ViewPlace::At([at.x, at.y]);
    }
    s.edit_drawing(FLAT, |d| {
        d.add_views([Arc::new(view)]);
        Ok(())
    })?;
    let placed = crate::drawing_view::flat_on_sheet(s.drawing(FLAT)?, id, &Ok(flat), FLAT)?;
    let mut made = created_at(s, FLAT, id, request.scale.is_none(), placed)?;
    // Too many holes for any sheet: said now, as the view is only drawn later.
    let holes = shown.perforation_circles().len();
    if !crate::drawing_view::holes_fit(0, holes) {
        made["warnings"] = json!([crate::drawing_view::holes_left_out(holes)]);
    }
    Ok(made)
}

/// Where view `id`, staged in `staged`, goes `beside` its parent, for `cmd`: its centre, moved from
/// its parent's until its boundary is [`DEFAULT_GAP_MM`] past the parent's, along the free axis
/// beside it, or along both axes on a diagonal.
fn place_beside(s: &Session, staged: &Drawing, parent: u64, id: u64, beside: Beside, cmd: &str) -> Result<Vec2> {
    let theirs = crate::drawing_view::on_sheet(s, staged, parent, cmd)?.boundary;
    let ours = crate::drawing_view::on_sheet(s, staged, id, cmd)?.boundary;
    let parent_centre = staged.view_centre(parent).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(beside_centre(beside, theirs, ours, parent_centre))
}

/// [`place_beside`]'s centre for a view whose boundary is `ours` beside a parent whose boundary is
/// `theirs` and whose centre is `parent_centre`. Layout arithmetic only.
fn beside_centre(beside: Beside, theirs: Aabb2, ours: Aabb2, parent_centre: Vec2) -> Vec2 {
    let half = (ours.max - ours.min) * 0.5;
    // Past their boundary on the side `sign` says (1: after its max, -1: before its min).
    let past = |sign: f64, min: f64, max: f64, half: f64| if sign > 0.0 { max + DEFAULT_GAP_MM + half } else { min - DEFAULT_GAP_MM - half };
    match beside {
        Beside::Side(side) => {
            let sign = if matches!(side, ProjectedSide::Right | ProjectedSide::Above) { 1.0 } else { -1.0 };
            side.on_free_axis(parent_centre, past(sign, side.along(theirs.min), side.along(theirs.max), side.along(half)))
        }
        Beside::Diagonal(diagonal) => {
            let (right, up) = diagonal.signs();
            Vec2::new(past(right, theirs.min.x, theirs.max.x, half.x), past(up, theirs.min.y, theirs.max.y, half.y))
        }
    }
}

/// Where section view `id`, staged on its parent's centre in `staged`, goes with no place given: on
/// `side` of its parent as [`place_beside`] puts it, adjusted by [`default_view_shift`] along the
/// projectors square to the cut. Its cutting line, `line` on the parent's plane, counts as the
/// parent's paper: a line drawn past the parent towards the section (a half line's last part, an
/// offset line's steps) is kept clear of as the parent is.
fn section_beside(
    sessions: &mut ViewSessions,
    staged: &Drawing,
    parent: u64,
    id: u64,
    side: ProjectedSide,
    line: &[Vec2],
    ours: Aabb2,
) -> Result<Vec2> {
    let parent_on = crate::drawing_view::on_sheet_from(sessions, staged, parent, SECTION)?;
    let parent_centre = staged.view_centre(parent).map_err(|e| bad(SECTION, e.to_string()))?;
    let resolved = staged.resolve_view(parent).map_err(|e| bad(SECTION, e.to_string()))?;
    let map = crate::drawing_view::view_frame(&resolved, &parent_on.extents, parent_centre, SECTION)?.paper_map();
    let mut theirs = parent_on.boundary;
    line.iter().for_each(|point| theirs.add(map.apply(*point)));
    let default = beside_centre(Beside::Side(side), theirs, ours, parent_centre);
    let (others, room) = others_on_sheet(sessions, staged, id, SECTION)?;
    let staged_centre = staged.view_centre(id).map_err(|e| bad(SECTION, e.to_string()))?;
    let at_default = shifted(ours, default - staged_centre);
    Ok(default + default_view_shift(at_default, theirs, &others, &room, side_unit(side)).unwrap_or(Vec2::ZERO))
}

/// The unit direction on paper from a parent toward its `side`.
fn side_unit(side: ProjectedSide) -> Vec2 {
    match side {
        ProjectedSide::Left => Vec2::new(-1.0, 0.0),
        ProjectedSide::Right => Vec2::new(1.0, 0.0),
        ProjectedSide::Above => Vec2::new(0.0, 1.0),
        ProjectedSide::Below => Vec2::new(0.0, -1.0),
    }
}

/// `b` moved by `by`.
fn shifted(b: Aabb2, by: Vec2) -> Aabb2 {
    Aabb2 { min: b.min + by, max: b.max + by }
}

/// The boundaries of the views on view `id`'s sheet in `staged`, apart from `id`'s own, and the
/// sheet's [`Room`]: what a view placed by default keeps clear of. A view that can't be measured is
/// left out: it takes no paper to keep clear of.
fn others_on_sheet(sessions: &mut ViewSessions, staged: &Drawing, id: u64, cmd: &str) -> Result<(Vec<Aabb2>, Room)> {
    let sheet = find(staged, id, cmd)?.sheet;
    let room = Room::on(crate::drawing_view::paper(staged, sheet, cmd)?.as_ref(), cmd)?;
    let ids: Vec<u64> = staged.views.iter().filter(|v| v.sheet == sheet && v.id != id).map(|v| v.id).collect();
    let others = ids.into_iter().filter_map(|other| crate::drawing_view::on_sheet_from(sessions, staged, other, cmd).ok()).map(|on| on.boundary);
    Ok((others.collect(), room))
}

/// Keep the default or clear it outward as before. If the default is outside the drawing space
/// and overlaps no view, also try closing the gap to the parent just enough to fit on the sheet.
fn default_view_shift(ours: Aabb2, parent: Aabb2, others: &[Aabb2], room: &Room, toward: Vec2) -> Option<Vec2> {
    if let Some(by) = clear_of(ours, others, room, &[(Vec2::ZERO, toward)]) {
        return Some(by);
    }
    if room.holds(&ours) || others.iter().any(|other| shares_area(&ours, other)) {
        return None;
    }
    let back = toward * -1.0;
    let to_border = into_space(back, &ours, &room.space)?;
    let inside_border = shifted(ours, back * to_border);
    let past_block = room.block.filter(|_| !room.clear_of_block(&inside_border)).map_or(0.0, |block| past_by_gap(back, &inside_border, &block, 0.0));
    let pull = to_border + past_block;
    // Stop at the parent even if the opposite side of it has room.
    let gap = -past_by_gap(toward, &ours, &parent, 0.0);
    if !pull.is_finite() || pull > gap + EPS {
        return None;
    }
    let by = back * pull;
    let at = shifted(ours, by);
    (room.holds(&at) && !others.iter().any(|other| shares_area(&at, other))).then_some(by)
}

fn shares_area(a: &Aabb2, b: &Aabb2) -> bool {
    let shared = a.intersection(b).size();
    shared.x > EPS && shared.y > EPS
}

/// Where a view placed by default, its boundary `ours` at its default place, goes so it shares no
/// paper with `others` (as `drawing.check` reads an overlap: edge and corner contact share none) and
/// lies where `room` says, off its title block: how far from its default place. Each of `ways` in
/// turn is a start, as far from the default place, and a unit direction: from the start the view is
/// moved along the direction until it is [`DEFAULT_GAP_MM`] past every view in its way, and taken
/// once it is clear and inside the room. Once moved, a view less than the gap behind it is in its way
/// too, so one it jumped over (between two it passed) is passed by the gap as well. Outside the room
/// with nothing in its way, it is moved on into the room where the direction leads there, and the way
/// is given up where it leads further out. None when no way is clear. Layout arithmetic only.
fn clear_of(ours: Aabb2, others: &[Aabb2], room: &Room, ways: &[(Vec2, Vec2)]) -> Option<Vec2> {
    clear_of_with_gap(ours, others, room, ways, DEFAULT_GAP_MM)
}

/// [`clear_of`] with a caller-chosen clearance `gap` in paper millimetres (used for both views and
/// tables placed by default).
pub(super) fn clear_of_with_gap(ours: Aabb2, others: &[Aabb2], room: &Room, ways: &[(Vec2, Vec2)], gap: f64) -> Option<Vec2> {
    for &(start, toward) in ways {
        let mut by = start;
        // Moved one way only, it passes each obstacle (and the title block) once: one step for
        // each, one into the room, and one to be taken.
        for _ in 0..others.len() + 3 {
            let at = shifted(ours, by);
            // At its default place edge contact is allowed; once moved, it keeps the gap behind it too.
            let reach = if by == start { at } else { behind(at, toward, gap) };
            let past =
                others.iter().chain(room.block.iter()).filter(|other| shares_area(&reach, other)).map(|other| past_by_gap(toward, &at, other, gap));
            let step = past.fold(None, |far: Option<f64>, d| Some(far.map_or(d, |far| far.max(d))));
            match step {
                None if room.holds(&at) => return Some(by),
                None => match into_space(toward, &at, &room.space) {
                    Some(step) if step > 0.0 => by += toward * step,
                    _ => break,
                },
                Some(step) if step.is_finite() && step > 0.0 => by += toward * step,
                Some(_) => break,
            }
        }
    }
    None
}

/// `at` grown by `gap` on the side it came from, moving along `toward`.
fn behind(at: Aabb2, toward: Vec2, gap: f64) -> Aabb2 {
    let grow = |q: f64, lo: f64, hi: f64| match q {
        q if q > EPS => (lo - gap, hi),
        q if q < -EPS => (lo, hi + gap),
        _ => (lo, hi),
    };
    let (x0, x1) = grow(toward.x, at.min.x, at.max.x);
    let (y0, y1) = grow(toward.y, at.min.y, at.max.y);
    Aabb2 { min: Vec2::new(x0, y0), max: Vec2::new(x1, y1) }
}

/// How far `at` has to move along `toward` to enter `space`, including zero if already inside.
/// None when a side outside `space` cannot move inward along `toward`.
fn into_space(toward: Vec2, at: &Aabb2, space: &Aabb2) -> Option<f64> {
    let enters = |q: f64, lo: f64, hi: f64, space_lo: f64, space_hi: f64| -> Option<f64> {
        let (under, over) = (lo < space_lo - EPS, hi > space_hi + EPS);
        match (under, over) {
            (false, false) => Some(0.0),
            (true, false) if q > EPS => Some((space_lo - lo) / q),
            (false, true) if q < -EPS => Some((space_hi - hi) / q),
            _ => None,
        }
    };
    let step = enters(toward.x, at.min.x, at.max.x, space.min.x, space.max.x)?.max(enters(toward.y, at.min.y, at.max.y, space.min.y, space.max.y)?);
    step.is_finite().then_some(step)
}

/// The signed distance along `toward` at which `at` clears `other` by `gap` on either axis.
fn past_by_gap(toward: Vec2, at: &Aabb2, other: &Aabb2, gap: f64) -> f64 {
    let clears = |q: f64, lo: f64, hi: f64, their_lo: f64, their_hi: f64| match q {
        q if q > EPS => (their_hi + gap - lo) / q,
        q if q < -EPS => (their_lo - gap - hi) / q,
        _ => f64::INFINITY,
    };
    clears(toward.x, at.min.x, at.max.x, other.min.x, other.max.x).min(clears(toward.y, at.min.y, at.max.y, other.min.y, other.max.y))
}

/// What a detail view's region is called when it is refused.
const DETAIL_REGION: &str = "a detail view's boundary";

/// The gap between a parent's boundary and its detail view placed beside it, in paper millimetres.
const DETAIL_GAP_MM: f64 = 20.0;

/// A detail's region, from `boundary` on its parent's plane or `boundary_mm` on the sheet, one of
/// the two, checked: the one rule `drawing.view.detail` and `drawing.view.edit` share. A region on
/// the sheet goes onto the plane through `map`, the parent's paper map, worked out only then: views
/// never turn on their map, so it is the map's scale and offset undone. A section view's crop is read
/// the same way, on its own plane. `what` names the region when it is refused.
fn detail_region(
    boundary: Option<DetailBoundaryParam>,
    boundary_mm: Option<DetailBoundaryParam>,
    map: impl FnOnce() -> Result<Similarity2>,
    what: &str,
    cmd: &str,
) -> Result<DetailBoundary> {
    let region = match (boundary, boundary_mm) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give `boundary` or `boundary_mm`, not both")),
        (None, None) => return Err(bad(cmd, "`boundary` or `boundary_mm` is needed: the region of the parent it shows")),
        (Some(DetailBoundaryParam::Circle { centre, radius }), None) => DetailBoundary::Circle { centre: centre.0.into(), radius },
        (Some(DetailBoundaryParam::Rectangle { min, max }), None) => DetailBoundary::Rectangle { min: min.0.into(), max: max.0.into() },
        (None, Some(on_sheet)) => {
            let map = map()?;
            // A region drawn on the sheet goes onto the parent's plane through its paper map undone.
            let to_plane = |p: Vec2| map.unapply(p);
            match on_sheet {
                DetailBoundaryParam::Circle { centre, radius } => {
                    DetailBoundary::Circle { centre: to_plane(centre.0).into(), radius: radius / map.scale() }
                }
                DetailBoundaryParam::Rectangle { min, max } => DetailBoundary::Rectangle { min: to_plane(min.0).into(), max: to_plane(max.0).into() },
            }
        }
    };
    region.geometry_of(what).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(region)
}

/// Section view `id`'s full cutting line lined up as `to` says on its parent's sheet
/// ([`section_line::lined_up`]), as `set.line` takes it.
fn aligned_line(s: &mut Session, id: u64, to: LineAlignment) -> Result<CuttingLineParam> {
    let record = s.drawing(EDIT)?.clone();
    let ViewKind::Section { parent, line } = &find(&record, id, EDIT)?.kind else {
        return Err(bad(EDIT, "only a section view has a cutting line to line up"));
    };
    let &[a, b] = line.points() else {
        return Err(bad(EDIT, "only a full section's straight cutting line can be lined up so far"));
    };
    let map = paper_map_of(s, &record, *parent, EDIT)?;
    let to = match to {
        LineAlignment::Horizontal => LineUp::Horizontal,
        LineAlignment::Vertical => LineUp::Vertical,
        LineAlignment::ParentCentre => LineUp::Through(record.view_centre(*parent).map_err(|e| bad(EDIT, e.to_string()))?),
    };
    let points = section_line::lined_up(&map, [a, b], to).map(Point2).to_vec();
    Ok(CuttingLineParam { kind: SectionKindParam(line.kind()), points, arrows: ArrowSideParam(line.arrows()) })
}

/// View `view` of `d`'s map from its plane to its sheet, as `s` measures it.
fn paper_map_of(s: &mut Session, d: &Drawing, view: u64, cmd: &str) -> Result<Similarity2> {
    let resolved = d.resolve_view(view).map_err(|e| bad(cmd, e.to_string()))?;
    let on = crate::drawing_view::on_sheet(s, d, view, cmd)?;
    let centre = d.view_centre(view).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(crate::drawing_view::view_frame(&resolved, &on.extents, centre, cmd)?.paper_map())
}

fn detail(s: &mut Session, p: &Value) -> Result<Value> {
    let request: DetailParams = crate::schema::read(DETAIL, p)?;
    let record = s.drawing(DETAIL)?.clone();
    let (parent, sheet) = find(&record, request.parent.resolve(s, DETAIL)?, DETAIL).map(|v| (v.id, v.sheet))?;
    record.can_detail(parent).map_err(|e| bad(DETAIL, e.to_string()))?;
    let resolved = record.resolve_view(parent).map_err(|e| bad(DETAIL, e.to_string()))?;
    let on = crate::drawing_view::on_sheet(s, &record, parent, DETAIL)?;
    let parent_centre = record.view_centre(parent).map_err(|e| bad(DETAIL, e.to_string()))?;
    let frame = crate::drawing_view::view_frame(&resolved, &on.extents, parent_centre, DETAIL)?;
    let boundary = detail_region(request.boundary, request.boundary_mm, || Ok(frame.paper_map()), DETAIL_REGION, DETAIL)?;
    let region = boundary.geometry().map_err(|e| bad(DETAIL, e.to_string()))?;
    let scale = match request.scale {
        Some(scale) => scale.0,
        None => resolved.scale.value.doubled().map_err(|e| bad(DETAIL, e.to_string()))?,
    };
    let half = |b: Aabb2| (b.max - b.min) * 0.5;
    let window = region.shape().bounds();
    let place = request.place.map_or_else(
        || {
            let along = half(on.boundary).x + DETAIL_GAP_MM + half(window).x * scale.factor();
            ViewPlace::At([on.boundary.center().x + along, on.boundary.center().y])
        },
        |place| place.0,
    );
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(DETAIL, e.to_string()))?;
    let kind = ViewKind::Detail { parent, boundary, border: false };
    let settings = ViewOverrides { scale: Some(scale), ..ViewOverrides::default() };
    let view = View {
        id,
        sheet,
        kind,
        place,
        settings,
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    };
    s.edit_drawing(DETAIL, |d| {
        d.add_views([Arc::new(view)]);
        super::drawing_auto_mark::start_new_views(d, &[id]);
        d.give_letter(id).map_err(|e| bad(DETAIL, e.to_string()))?;
        d.name_detail(id);
        Ok(())
    })?;
    created(s, DETAIL, id, request.scale.is_none())
}

fn section(s: &mut Session, p: &Value) -> Result<Value> {
    let request: SectionParams = crate::schema::read(SECTION, p)?;
    let record = s.drawing(SECTION)?.clone();
    let (parent, sheet) = find(&record, request.parent.resolve(s, SECTION)?, SECTION).map(|v| (v.id, v.sheet))?;
    record.can_section(parent).map_err(|e| bad(SECTION, e.to_string()))?;
    let line = match (request.line, request.line_mm) {
        (Some(_), Some(_)) => return Err(bad(SECTION, "give `line` or `line_mm`, not both")),
        (None, None) => return Err(bad(SECTION, "`line` or `line_mm` is needed: the cutting line across the parent")),
        (Some(line), None) => line,
        (None, Some(mut line)) => {
            // Drawn on the sheet: each point goes onto the parent's plane, as a detail's region does.
            let map = paper_map_of(s, &record, parent, SECTION)?;
            line.points.iter_mut().for_each(|point| point.0 = map.unapply(point.0));
            line
        }
    };
    let cut_only = request.cut_only.map(|only| only.0);
    let revolved = cut_only == Some(CutOnly::Revolved);
    if revolved && request.place.is_some() {
        return Err(bad(SECTION, "a revolved section sits at its cutting line: leave out `place`, or ask for a removed one"));
    }
    let line = line.line().map_err(|e| bad(SECTION, e))?;
    let side = line.side(record.projection);
    let points = line.points().to_vec();
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(SECTION, e.to_string()))?;
    let parent_centre = record.view_centre(parent).map_err(|e| bad(SECTION, e.to_string()))?;
    // A place lined up with the parent is passed on, for the drawing's own rule to refuse.
    let place = request.place.map_or(ViewPlace::At([parent_centre.x, parent_centre.y]), |place| place.0);
    let kind = ViewKind::Section { parent, line };
    let mut view = View {
        id,
        sheet,
        kind,
        place,
        settings: ViewOverrides::default(),
        reference_shown_percent: 0.0,
        label: None,
        centre_marks: None,
        rotation: 0.0,
        breaks: None,
        name: String::new(),
    };
    let mut staged = Drawing::clone(&record);
    staged.add_views([Arc::new(view.clone())]);
    let show_cut_only = |d: &mut Drawing| d.cut_only_sections.extend(cut_only.map(|only| (HatchedSection(id), only)));
    show_cut_only(&mut staged);
    staged.validate().map_err(|e| bad(SECTION, e.to_string()))?;
    let resolved = crate::drawing_view::drawn_view(s, &staged, id).map_err(|e| bad(SECTION, e.to_string()))?;
    if let Some(why) = crate::drawing_view::not_cut_yet(&resolved) {
        return Err(bad(SECTION, why));
    }

    // A new place only moves the paper origin. Measure once for the contact check, the default
    // place and the reply. Leave a failed or partial cut to the usual retries.
    let mut sessions = ViewSessions::new(s);
    let mut section = None;
    let retain =
        sessions.choice(&resolved).is_placed() && s.pending_moves.is_empty() && staged.updates == solidcraft_doc::drawing::Updates::Automatic;
    let shown = crate::drawing_view::shown_by(&mut sessions, &resolved);
    let measured = crate::drawing_view::measured_with_section(&shown, &resolved, retain.then_some(&mut section), |_| {});
    if let Some(why) = crate::drawing_view::cut_miss_reason(&measured) {
        return Err(bad(SECTION, why));
    }
    // A section of its cut faces alone draws nothing without one.
    if let Err(why @ Unmeasured::NoCutFaces) = &measured {
        return Err(bad(SECTION, why.to_string()));
    }
    let bounds = measured
        .ok()
        .filter(|(set, _)| set.uncut.is_none())
        .map(|(set, extents)| (extents, crate::drawing_view::drawn_box(&mut sessions, &resolved, &set, &extents)));
    // A revolved section stays at its parent's centre, where its cut faces fall on the line.
    if request.place.is_none() && !revolved {
        // Staged on its parent's centre to measure it, then moved along the free axis of the side a
        // projected view looking its way takes, as `projected` places one, unless another view is
        // there or it leaves the sheet.
        let ours = match bounds {
            Some(bounds) => crate::drawing_view::placed(&resolved, Ok(bounds), parent_centre, SECTION)?,
            None => crate::drawing_view::on_sheet_from(&mut sessions, &staged, id, SECTION)?,
        };
        let centre = section_beside(&mut sessions, &staged, parent, id, side, &points, ours.boundary)?;
        view.place = ViewPlace::At([centre.x, centre.y]);
    }
    s.edit_drawing(SECTION, |d| {
        d.add_views([Arc::new(view)]);
        show_cut_only(d);
        super::drawing_auto_mark::start_new_views(d, &[id]);
        d.give_letter(id).map_err(|e| bad(SECTION, e.to_string()))
    })?;
    let Some(bounds) = bounds else { return created(s, SECTION, id, false) };
    let centre = s.drawing(SECTION)?.view_centre(id).map_err(|e| bad(SECTION, e.to_string()))?;
    let placed = crate::drawing_view::placed(&resolved, Ok(bounds), centre, SECTION)?;
    let reply = created_at(s, SECTION, id, false, placed)?;
    if let (Some(cut), Some(section)) = (&resolved.cut, section) {
        crate::drawing_scene::stage_new_section(s, staged.id, id, cut, section);
    }
    Ok(reply)
}

/// The reply for view `id`, just made by `cmd`: its sheet, its scale (`fitted` when worked out),
/// its boundary, and itself when it leaves its sheet's drawing space.
fn created(s: &Session, cmd: &str, id: u64, fitted: bool) -> Result<Value> {
    let placed = crate::drawing_view::on_sheet(s, s.drawing(cmd)?, id, cmd)?;
    created_at(s, cmd, id, fitted, placed)
}

/// [`created`] with the view's place on its sheet already worked out.
fn created_at(s: &Session, cmd: &str, id: u64, fitted: bool, placed: OnSheet) -> Result<Value> {
    let d = s.drawing(cmd)?;
    let view = find(d, id, cmd)?;
    let (sheet_id, letter) = (view.sheet, view.label.as_ref().map(|label| label.letter.clone()));
    let sheet = crate::drawing_view::paper(d, sheet_id, cmd)?;
    let scale = d.resolve_view(id).map_err(|e| bad(cmd, e.to_string()))?.scale.value;
    let outside = if crate::drawing_view::leaves(&sheet, &placed, cmd)? { vec![(id, placed)] } else { Vec::new() };
    let reply = CreateResult {
        view: ids::encode(id),
        sheet: ids::encode(sheet_id),
        scale: ScaleResult { text: scale.to_string(), factor: scale.factor(), fitted },
        boundary_mm: BoxResult { min: placed.boundary.min.into(), max: placed.boundary.max.into() },
        letter,
        outside: outside_results(outside),
        warnings: Vec::new(),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

fn to_sheet_answer(view: u64, sheet: u64, views: &[u64], outside: Vec<(u64, OnSheet)>) -> Result<Value> {
    let reply = ToSheetResult {
        view: ids::encode(view),
        sheet: ids::encode(sheet),
        views: views.iter().map(|v| ids::encode(*v)).collect(),
        outside: outside_results(outside),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// The named view that is exactly `basis`, if one is.
fn named(basis: &Plane) -> Option<NamedView> {
    NamedView::ALL.iter().copied().find(|v| v.basis() == *basis)
}

/// The direction a command's `view` gives. A named view is read as it is now: the drawing keeps the
/// direction, so a later change to the named view leaves the drawing as it is.
fn direction_of(s: &Session, view: &ViewParam, cmd: &str) -> Result<ViewDirection> {
    match view {
        ViewParam::Toward(direction) => Ok(*direction),
        ViewParam::Saved(name) => {
            let saved = s.doc.named_views.iter().find(|v| v.name == *name).ok_or_else(|| bad(cmd, format!("no named view `{name}`")))?;
            seen_by(&super::browser::camera_of(saved)).map_err(|e| bad(cmd, format!("named view `{name}`: {e}")))
        }
    }
}

/// The direction `camera` looks along, its roll included. One within [`SAME_AXES`] of a named
/// direction, turned or not, is that direction exactly: a camera's angles round and stop just short
/// of the poles, and a view drawn that far off its axes would not be the standard view it was saved
/// from.
fn seen_by(camera: &solidcraft_viewport::Camera) -> std::result::Result<ViewDirection, Invalid> {
    use cad_geom::loop_flatten::within;

    let (_, up, back) = camera.basis();
    let seen = ViewDirection::Looking(Looking { direction: (back * -1.0).into(), up: up.into(), origin: [0.0; 3] });
    let basis = seen.basis()?;
    let same = |b: Plane| within(b.x, basis.x, SAME_AXES) && within(b.y, basis.y, SAME_AXES);
    let named = seen.named_and_angle().map(|(view, degrees)| ViewDirection::rotated(view, degrees));
    Ok(named.filter(|named| named.basis().is_ok_and(same)).unwrap_or(seen))
}

/// `basis` as a base view saves it: by name when it is exactly a named view's, so nothing rounds;
/// else its line of sight and up, which give the same basis back to within rounding.
fn looking(basis: &Plane) -> ViewDirection {
    named(basis).map_or_else(
        || ViewDirection::Looking(Looking { direction: basis.y.cross(basis.x).into(), up: basis.y.into(), origin: basis.origin.into() }),
        ViewDirection::Named,
    )
}

/// A basis as the replies give it: its name when it is exactly a named view's.
fn direction(basis: &Plane) -> ViewResult {
    ViewResult {
        named: named(basis).map(snake_name),
        // The line of sight, -(x × y), written so no component reads -0.
        direction: basis.y.cross(basis.x).into(),
        x: basis.x.into(),
        y: basis.y.into(),
        origin: basis.origin.into(),
    }
}

/// The largest preset scale at which what a view shows (model mm), placed by the middle of its model at
/// `position`, keeps the room its dimensions take ([`BAND_MM`]) to `room`'s border and title block: the
/// room inside the border, a band in, is twice the distance from the position to the nearer side, each way,
/// for the box round the model's middle that holds what shows; that box at a smaller preset, if need be, is
/// a band off the title block.
fn fit(extents: &Extents, shown: Aabb2, position: Vec2, room: Room, cmd: &str) -> Result<Scale> {
    let room = room.inset(BAND_MM);
    let border = room.space;
    let off = shown.center() - extents.model.center();
    let size = shown.size() + Vec2::new(off.x.abs(), off.y.abs()) * 2.0;
    let within =
        Vec2::new(2.0 * (position.x - border.min.x).min(border.max.x - position.x), 2.0 * (position.y - border.min.y).min(border.max.y - position.y));
    let clear = |scale: &Scale| {
        let half = size * scale.factor() / 2.0;
        room.clear_of_block(&Aabb2 { min: position - half, max: position + half })
    };
    let largest = Scale::fit(size, within);
    largest.and_then(|largest| PRESETS.iter().copied().filter(|s| s.factor() <= largest.factor()).find(clear)).ok_or_else(|| {
        let name = |s: Option<&Scale>| s.map(|s| s.to_string()).unwrap_or_default();
        let presets = format!("from {} to {}", name(PRESETS.first()), name(PRESETS.last()));
        let off_block = if room.block.is_some() { " and title block" } else { "" };
        bad(
            cmd,
            format!(
                "the view fits the sheet's drawing area, {BAND_MM} mm from its border{off_block}, at no preset scale {presets} here: give a scale, a position or a larger sheet"
            ),
        )
    })
}

/// Where a view given no position goes, and the scale [`fit`] gives it there: the sheet's `middle`, unless the
/// middle of the room above (or below) the title block, or of the room beside it, holds it at a larger preset
/// (#29386: on A4 the block reaches the middle). The first place at the largest scale wins, so a view the middle
/// holds as well as anywhere stays there. Refused as [`fit`] refuses at the middle when no place holds it.
fn fit_unplaced(extents: &Extents, shown: Aabb2, middle: Vec2, room: Room, cmd: &str) -> Result<(Scale, Vec2)> {
    let at_middle = fit(extents, shown, middle, room, cmd);
    let mut best = at_middle.as_ref().ok().map(|scale| (*scale, middle));
    for place in beside_block(room) {
        let Ok(scale) = fit(extents, shown, place, room, cmd) else { continue };
        if best.is_none_or(|(most, _)| scale.factor() > most.factor()) {
            best = Some((scale, place));
        }
    }
    best.map_or_else(|| at_middle.map(|scale| (scale, middle)), Ok)
}

/// The middles of the room above or below `room`'s title block, whichever side is away from it, across the whole
/// drawing space, then of the room beside it, its whole height: none with no block, or where the block leaves no room.
fn beside_block(room: Room) -> Vec<Vec2> {
    let (space, Some(block)) = (room.space, room.block) else { return Vec::new() };
    let (low, left) = (block.center().y < space.center().y, block.center().x < space.center().x);
    let off_y = if low {
        Aabb2 { min: Vec2::new(space.min.x, block.max.y), max: space.max }
    } else {
        Aabb2 { min: space.min, max: Vec2::new(space.max.x, block.min.y) }
    };
    let off_x = if left {
        Aabb2 { min: Vec2::new(block.max.x, space.min.y), max: space.max }
    } else {
        Aabb2 { min: space.min, max: Vec2::new(block.min.x, space.max.y) }
    };
    [off_y, off_x].into_iter().filter(|r| r.size().x > 0.0 && r.size().y > 0.0).map(|r| r.center()).collect()
}

/// The picture of a view whose boundary is `rect`, on its pixel grid at the sheet's `dpi` or the
/// most a picture is drawn at, the lower (lines may export finer); refused past the grid's side
/// limit.
fn picture(rect: Aabb2, dpi: f64) -> Result<PictureResult> {
    let dpi = dpi.min(MAX_PICTURE_DPI);
    let grid = Picture { source: 0, rect, opacity: 1.0, clip: None }.grid(dpi).map_err(|e| bad(CMD, e.to_string()))?;
    Ok(PictureResult { pixels: [grid.width, grid.height], dpi, rect_mm: BoxResult { min: rect.min.into(), max: rect.max.into() } })
}

/// A unit enum's name as it reads and writes (`iso_front_right`, `visible_hidden`).
pub(super) fn snake_name(value: impl Serialize) -> String {
    serde_json::to_value(value).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

#[cfg(test)]
#[path = "drawing_view_tests.rs"]
pub(super) mod tests;

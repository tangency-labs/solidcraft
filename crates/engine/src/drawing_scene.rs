//! The sheet scene (#4890 W10, #3890 W15): everything drawn on one sheet of a drawing as one paper
//! scene ([`Scene`]), for the sheet page and every export, so the screen and the files draw the
//! same thing. Each group paints in its kind's band ([`ObjectKind::band`]), each band over the ones
//! before it: the sheet's drawing border ([`SheetLayout::paper`]); the images placed on it
//! ([`groups`]), so a view's lines draw over a photo; each view on the sheet, its lines as
//! [`paper_group`] makes them; the labels of the views placed apart from their projection place
//! ([`Drawing::label_text`]), and the dimensions, notes and balloons of those views
//! ([`crate::drawing_dimension_paper`], [`crate::drawing_note_paper`], [`crate::drawing_balloon_paper`]); centre marks and lines; the sheet's parts lists and revision
//! tables, each where its record places it, with its words, read with the title block's text
//! ([`crate::drawing_table_paper`]); the notes and revision tags on the sheet itself
//! ([`crate::drawing_revision_paper`]); then its title block's logos, lines and projection symbol, in
//! the drawing's projection ([`title_block_paper`]), with its labels and values set on them
//! ([`title_block_text`]). Within a band, groups of one sort paint from the top of the sheet down
//! ([`in_paint_order`]), never by id. A shaded view's group holds its pictures under its lines;
//! [`build`] draws no pixels: each writer asks for them ([`crate::drawing_picture`]).
//!
//! [`build`] draws a sheet at once, each view the one way: its lines worked out centred on the view,
//! then moved to its centre, so the same lines on the same centre are the same bytes however they
//! got there. It reads the model as it is: no model is evaluated, but a view of another configuration
//! evaluates a copy of the design ([`copy_for`]); the design is unchanged.
//!
//! The sheet page draws through the provider instead, which keeps each view's lines between frames:
//! [`extract`] returns the last scene at once and says which views are out of date, and [`step`]
//! brings one of them up to date, a short piece of work for the UI's tick: a view's projection with
//! its dimensions in the same swap, so new lines never show under old dimensions, or, once the views
//! are, the dimensions of one view that changed. A view moved across its sheet is moved, never
//! projected again, and an edited dimension is read again alone. A view drawn from a world state that
//! showed the same bodies, where and as they are now (`SourceKey`), is up to date: an appearance,
//! or an edit taken back, draws nothing. The provider evaluates no model either, but in the job that
//! draws a view of another configuration ([`Job::run`]): nothing the window does each frame makes
//! that view's copy, so it stays out of date until its job draws it. Its cache is the
//! session's view state, beside the drawing: never saved, never an undo step, and dropped when its
//! drawing closes, all but its views' and dimensions' lines (`drawing_scene_kept.rs`), which the
//! drawing opened again starts from.
//!
//! A note on a view rides its view's dimensions' path ([`Annotation`]): read with them, kept with
//! them, and read again by the same rules, and also after any change to the document, as its text
//! reads the drawing's and the design's fields. A note or a revision tag on a sheet reads no model: it
//! is set with the sheet's title block ([`sheet_texts`]).
//! The provider also draws each shaded view's pictures for the page, once its lines and dimensions
//! are up to date: [`step`] draws one band of one picture at a time, on the grid the sheet's dpi
//! gives it, and keeps it in the view's entry, centred on the view as its lines are. So a move draws
//! nothing again. A picture is current while its view's drawing and the bodies' geometry and
//! appearance are as they were (`Looks`). Otherwise [`extract`] hands the last one on, marked stale,
//! until the new one is done: never a half-drawn one ([`SheetView::pictures`]). Each image on the
//! sheet, placed or a title block's logo, is handed on the same way, its file decoded beside the
//! window and its rows made a band a step (`drawing_scene_images.rs`).
//!
//! A balloon (#3874) rides the same path as one more kind: read with its view, kept and read again
//! by the same rules, and also after any change to the document, as its number reads a parts list and
//! the design's parts ([`balloon_rows`]). Its circle, number and leader are
//! [`crate::drawing_balloon_paper`]'s.
//!
//! A deferred drawing ([`Updates::Deferred`]) draws nothing once the model has moved on from its last
//! `drawing.update`, which isn't saved: its last lines show, its views listed in `stale`, and every command
//! that reads a sheet ([`as_shown`]) reads those and lists the views and their dimensions out of date.
//! A view's centre annotations, and the failures that omit them, are held with its lines the same
//! way, in view-local paper coordinates, until its next accepted frame; an inspect command reads
//! the model as it is now instead (`drawing.auto_center_mark.inspect`'s `reason`).
//!
//! [`hit_sheet`] says which object is under a point of the sheet, the one rule for picking there: the
//! sheet page's hover and clicks and `drawing.scene.hit`. It asks each way of [`HIT_ORDER`] in turn,
//! strokes then boxes, and [`hit_by`] says which way finds each kind of record.
//!
//! The provider's work comes in one order (`Next`): a view out of date, then dimensions, then the
//! sheet's fills and sketches, then a picture's setup, then its bands. The long kinds can also be
//! done beside the window (#4892 U3): [`begin`] asks for a view's lines or a picture's setup when
//! one is next, [`Job::run`] works it out on a copy of the session (on a worker thread), and
//! [`finish`] takes it only for the latest request, while nothing it was asked from has changed. A
//! result that comes too late changes nothing. [`step`] does whichever comes next, a long one run
//! at once.
//!
//! Lines stand where the design places its parts: an occurrence move not captured yet is left out,
//! as dimensions leave it out.
//!
//! [`SheetLayout::paper`]: solidcraft_geom::drawing_sheet::SheetLayout::paper
//! [`groups`]: crate::drawing_pictures::groups
//! [`title_block_paper`]: solidcraft_doc::drawing::projection_symbol::title_block_paper_in_line_group

use cad_geom::circle_points;
use cad_geom::ring::Ring;
use std::borrow::{Borrow, Cow};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use cad_values::{Loop2, Region2, Seg2, Vec2};
use solidcraft_doc::bom::{Tree, Unlisted};
use solidcraft_doc::drawing::balloon::{Balloon, RowRead, balloon_rows};
use solidcraft_doc::drawing::centre_mark::{CentreBreaks, CentreStyle};
use solidcraft_doc::drawing::cutting_line::CuttingLine;
use solidcraft_doc::drawing::dimension::{self, Dimension, DimensionKind};
use solidcraft_doc::drawing::flat_ref::{FlatFeatures, FlatKind, FlatRef, FlatShape};
use solidcraft_doc::drawing::note::{Anchor, Note};
use solidcraft_doc::drawing::symbol::{PlacedSymbol, Symbol};
use solidcraft_doc::drawing::view::{Cut, FlatOf, ResolvedView, View, ViewKind, ViewPlace};
use solidcraft_doc::drawing::{Drawing, FillRegionStatus, RecordKind, ResolvedSketchFill, Sheet, SheetSketch, SketchFill, Updates};
use solidcraft_doc::drawing_view::TangentEdges;
use solidcraft_doc::{DocError, Document, MissingReference, ModelState, ThreadInfo, expr::ParamDef, ids};
use solidcraft_feature_drawing::{detail_window, polyline_thin};
use solidcraft_geom::cell::{Part, Projection};
use solidcraft_geom::date::DateFormat;
use solidcraft_geom::drawing_detail::{Boundary, Shape};
use solidcraft_geom::drawing_sheet::{PaperSize, SheetSize};
use solidcraft_geom::drawing_view::{Scale, ViewFrame, is_paper_coordinate};
use solidcraft_geom::paper::annotate::EndStyle;
use solidcraft_geom::paper::line::{LineGroup, LineKind, Pen, Pens};
use solidcraft_geom::paper::text::{Font, TextRun, font_in};
use solidcraft_geom::paper::{Dashes, DrawnFor, Group, Item, MAX_COORDINATE_MM, MAX_RECORDS, ObjectKind, Picture, Scene, check_path};
use solidcraft_geom::pixel_grid::{GridWindow, PixelGrid, PixelGridError};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb2, ArcMap, Similarity2};
use solidcraft_kernel::api::Plane;
use solidcraft_kernel::hlr::Source;
use solidcraft_render::job::MAX_PICTURE_PIXEL_TESTS;
use solidcraft_render::transmission::Transmission;
use solidcraft_render::{FaceAppearance, ProductScene, VisualStyle};
use solidcraft_sketch::PaperFonts;
use solidcraft_viewport::surface::OpaqueSurface;

use crate::drawing_dimension_paper::{ViewShape, text_box};
use crate::drawing_picture::{PictureRows, PictureSource, over_budget, picture_items, view_parts, view_pictures};
use crate::drawing_table_paper::SheetTables;
use crate::drawing_view::{
    CHORD_MM, Choice, DrawnView, KeptKind, LineRequest, MIN_MODEL_CHORD_MM, MeasuredSection, PreparedBodies, Shown, ShownSet, Stats, Styles,
    Unmeasured, ViewSessions, copy_for, drawn_view, paper_lines,
};
use crate::occurrences::DesignHidden;
use crate::params::bad;
use crate::title_block_text::{self, CellText, Set};
use crate::{EngineError, Result, Session};

pub mod fill;
#[path = "drawing_scene_images.rs"]
mod images;
#[path = "drawing_scene_kept.rs"]
mod kept;
use kept::{Kept, KeptFill, KeptLines, KeptSketch};
pub mod sketch;
pub mod symbol;
pub use marks::CENTRE_MARK_OVERSHOOT_MM;
use marks::Mark;
#[path = "drawing_scene_gdt.rs"]
pub mod gdt;
#[path = "drawing_scene_manual_weld.rs"]
pub mod manual_weld;
#[path = "drawing_scene_marks.rs"]
mod marks;

/// Eligible automatic marks and centre lines on one view, before exclusions.
pub(crate) fn automatic_mark_candidates(
    s: &Session,
    view: u64,
) -> Result<(Vec<solidcraft_doc::drawing::auto_marks::MarkCandidate>, Vec<solidcraft_doc::drawing::auto_marks::LineCandidate>)> {
    marks::candidates(s, view)
}

/// The rims of each automatic mark and centre line view `view` can draw, whatever its kinds keep
/// and before exclusions: what an exclusion may name.
pub(crate) fn excludable_automatic_marks(s: &Session, view: u64) -> Result<Vec<Vec<solidcraft_doc::drawing::dimension::ModelEdge>>> {
    marks::excludable(s, view)
}

/// The widest band round a point that [`automatic_mark_at`] is asked to look in, on paper: what a
/// command or a click far zoomed out may ask for.
pub const MAX_AUTO_MARK_BAND_MM: f64 = 50.0;

/// The automatic mark or centre line of view `view` drawn nearest `point_mm` on its sheet, within
/// `band_mm` ([`auto_mark_hit`]). The sheet is drawn first where it isn't yet, as every command reads
/// it ([`as_shown`]). Refused while a deferred drawing holds the view: its marks may have moved.
pub(crate) fn automatic_mark_at(s: &mut Session, view: u64, point_mm: Vec2, band_mm: f64) -> Result<Option<AutoMarkState>> {
    let d = s.drawing(CMD)?.clone();
    let Some(sheet) = d.view(view).map(|record| record.sheet) else { return Ok(None) };
    let shown = as_shown(s, &d, sheet)?;
    if shown.out_of_date.contains(&(view, ObjectKind::View)) {
        return Err(bad(CMD, "the view is out of date in this deferred drawing: drawing.update draws it from the model as it is now"));
    }
    let marks: Vec<_> = shown.auto_marks.into_iter().filter(|mark| mark.view == view).collect();
    Ok(auto_mark_hit(&marks, point_mm, band_mm).and_then(|at| marks.get(at)).cloned())
}

/// View `view`'s automatic marks, lines and bolt circles as its sheet last drew them, centred on the
/// view, and where the view's centre is on the sheet: none while the view is out of date, failed or
/// has its automatic marks off. Read again from the model, as the sheet draws them: one click's work.
fn automatic_drawn(s: &mut Session, view: u64) -> Result<Option<(Vec2, Vec<marks::AutoDrawn>)>> {
    let d = s.drawing(CMD)?.clone();
    let Some(record) = d.view(view) else { return Ok(None) };
    if record.centre_marks.is_none() {
        return Ok(None);
    }
    let answer = extract(s, record.sheet)?;
    if answer.stale.contains(&view) || !answer.views.iter().any(|v| v.view == view && v.status == Status::Drawn) {
        return Ok(None);
    }
    let centre = views_on(s, &d, record.sheet)?.into_iter().find(|(id, ..)| *id == view).map(|(.., centre)| centre);
    let frame = s.drawing_scenes.views.get(&view).and_then(|entry| entry.drawn.frame);
    let (Some(centre), Some(frame)) = (centre, frame) else { return Ok(None) };
    // The bodies as placed, as the scan for candidates reads them.
    let copy = (!s.pending_moves.is_empty()).then(|| designed(s));
    let shown = crate::drawing_view::shown(copy.as_ref().unwrap_or(s));
    Ok(Some((centre, marks::view_automatic_drawn(s, &d, view, &frame, &shown)?)))
}

/// The command the sheet scene answers for, in its errors.
pub const CMD: &str = "drawing.scene";

/// Numbers every scene the provider assembles, in every session, so a page never sees one number
/// for two scenes, not even across closing and opening its drawing.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Numbers every view asked of [`begin`], in every session, so a result is only ever taken by the
/// cache that asked for it: not by the one a drawing gets when it is closed and opened again.
static REQUEST: AtomicU64 = AtomicU64::new(0);

/// The most pixels the page draws one picture with: 64 MB of rows. A finer one is drawn at the
/// sheet's dpi divided by the least whole number that keeps it within this, so it still lies on its
/// lines.
const WINDOW_PICTURE_PIXELS: u64 = 16 << 20;

/// What became of one view of a sheet scene.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Its lines are in the scene.
    Drawn,
    /// It has nothing to measure, so it draws nothing: the sheet page shows its placeholder.
    Placeholder(Unmeasured),
    /// It can't be drawn yet, or its lines are more than a paper scene holds: why. The sheet's
    /// other views are drawn all the same.
    Failed(String),
}

impl Status {
    /// Its name in replies.
    pub fn name(&self) -> &'static str {
        match self {
            Status::Drawn => "drawn",
            Status::Placeholder(_) => "placeholder",
            Status::Failed(_) => "failed",
        }
    }

    /// Why it has no lines: a placeholder's or a failed view's reason.
    pub fn reason(&self) -> Option<String> {
        match self {
            Status::Drawn => None,
            Status::Placeholder(why) => Some(why.to_string()),
            Status::Failed(why) => Some(why.clone()),
        }
    }
}

/// One view of a sheet scene.
#[derive(Clone, Debug)]
pub struct ViewState {
    pub view: u64,
    pub status: Status,
    /// What working out its lines cost, when they were.
    pub stats: Option<Stats>,
    /// What it says beside its lines, when its status doesn't say why, as a note does: the features its
    /// configuration row fails to build, and the joints or motion study its position names that are
    /// gone ([`crate::drawing_view::state_reason`]).
    pub why: Option<String>,
    /// Skipped cuts in the model lines actually shown. The sheet page translates this warning.
    pub uncut_bodies: Option<Arc<crate::drawing_view::UncutBodies>>,
    /// Its label, when it draws one ([`Drawing::label_text`]).
    pub label: Option<LabelState>,
    /// A section view's hatching, per body it hatches ([`crate::drawing_view::hatches`]).
    pub hatches: Vec<HatchState>,
    /// Each body a section view cuts but draws unhatched, with why ([`crate::drawing_view::Hatching::refused`]).
    pub unhatched: Vec<String>,
    /// The records its lines count toward the sheet's [`MAX_RECORDS`], when it has lines: whether
    /// they are on the sheet or were refused at that limit.
    pub records: Option<usize>,
    /// What a drawn view leaves out, independently of its other notes.
    pub left_out: Option<ViewOmission>,
    /// A drawn section view whose cutting line crosses none of its parts, as after a model change:
    /// it shows them uncut.
    pub cuts_nothing: bool,
}

/// Missing parts make a sheet unsafe to export. Perforation holes that do not
/// fit on the sheet are reported separately and keep their existing export policy.
#[derive(Clone, Debug)]
pub enum ViewOmission {
    Tessellation(String),
    PerforationLimit(usize),
    /// The hole outlines failed paper validation.
    Perforations(String),
}

impl ViewOmission {
    pub fn reason(&self) -> String {
        match self {
            Self::Tessellation(why) | Self::Perforations(why) => why.clone(),
            Self::PerforationLimit(count) => crate::drawing_view::holes_left_out(*count),
        }
    }
}

/// One body's hatching in a section view (#13046).
#[derive(Clone, Debug, PartialEq)]
pub struct HatchState {
    /// The body's name.
    pub body: String,
    /// Its lines' angle on paper, in radians.
    pub angle: f64,
    /// Its lines' spacing on paper, in millimetres.
    pub spacing_mm: f64,
    /// Painted solid: too thin to hatch.
    pub filled: bool,
    /// How many hatch lines it drew: in a detail of a section view, those its region kept.
    pub strokes: usize,
}

/// A view's label in a sheet scene (#13044).
#[derive(Clone, Debug, PartialEq)]
pub struct LabelState {
    /// Whether it is in the scene.
    pub drawn: bool,
    /// Why not, or why its text is left out.
    pub why: Option<String>,
}

/// One dimension of a sheet scene.
#[derive(Clone, Debug, PartialEq)]
pub struct DimensionState {
    pub dimension: u64,
    pub view: u64,
    /// Where it stands with the model.
    pub status: dimension::Status,
    /// Whether its lines are in the scene. A dimension that isn't found again has none, and neither
    /// has one whose view isn't drawn.
    pub drawn: bool,
    /// Why not, when its status doesn't say.
    pub why: Option<String>,
}

/// Whether `group` has nothing to draw because what it would draw is refused (`why`): a note whose
/// text can't be set. It is left out of the scene and isn't drawn, so its state never reads drawn
/// with nothing on paper.
fn left_blank(group: &Group, why: Option<&str>) -> bool {
    group.items.is_empty() && why.is_some()
}

/// One note of a sheet scene: on a view (or what it shows), or on the sheet itself.
#[derive(Clone, Debug, PartialEq)]
pub struct NoteState {
    pub note: u64,
    /// The view it moves with; none for a note on the sheet.
    pub view: Option<u64>,
    /// Where what it points at stands with the model: ok for a note that points at nothing.
    pub status: dimension::Status,
    /// Whether it is in the scene. A lost note keeps its text there, without a leader.
    pub drawn: bool,
    /// Why not, or why its text or leader is left out.
    pub why: Option<String>,
}

/// One centre annotation omitted from the paper scene and the reason it was omitted.
#[derive(Clone, Debug, PartialEq)]
pub struct AnnotationFailure {
    pub object: u64,
    pub view: u64,
    pub kind: ObjectKind,
    pub reason: String,
}

/// One automatic centre mark or centre line drawn on the sheet (#34859): the rim that names it to
/// `drawing.auto_center_mark.exclude` and `include`, and its strokes on paper, for picking it and
/// showing it picked. A bolt circle or a hole grid's line has none: it goes once all its holes'
/// marks are hidden.
#[derive(Clone, Debug, PartialEq)]
pub struct AutoMarkState {
    pub view: u64,
    /// Whether it is a centre line along a round feature's axis, not a mark across a circle.
    pub line: bool,
    pub reference: solidcraft_doc::drawing::dimension::ModelEdge,
    pub bounds_mm: Aabb2,
    /// Its strokes on the sheet, as drawn after their gaps were cut.
    pub items: Vec<Item>,
}

/// The automatic centre mark or centre line of `marks` whose stroke is nearest `point_mm`, within
/// `band_mm`, by its index: of two as near, the one drawn later. A point that isn't a finite number
/// is near nothing.
pub fn auto_mark_hit(marks: &[AutoMarkState], point_mm: Vec2, band_mm: f64) -> Option<usize> {
    if !point_mm.is_finite() || !band_mm.is_finite() || band_mm < 0.0 {
        return None;
    }
    let mut found: Option<(usize, f64)> = None;
    for (at, mark) in marks.iter().enumerate().filter(|(_, mark)| mark.bounds_mm.inflated(band_mm).contains(point_mm)) {
        if let Some((_, distance)) = nearest_stroke(&mark.items, point_mm, band_mm)
            && found.is_none_or(|(_, nearest)| distance <= nearest)
        {
            found = Some((at, distance));
        }
    }
    found.map(|(at, _)| at)
}

/// One table on the sheet: drawn, or why not.
#[derive(Clone, Debug, PartialEq)]
pub struct TableState {
    pub table: u64,
    /// Whether its lines are in the scene.
    pub drawn: bool,
    /// Whether it can't be read or laid out, rather than only left out for room.
    pub failed: bool,
    /// Why it isn't drawn.
    pub why: Option<String>,
}

/// One balloon of a view on a sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct BalloonState {
    pub balloon: u64,
    pub view: u64,
    /// Where the edge its arrow ends on stands with the model.
    pub status: dimension::Status,
    /// What it reads of its parts list: its number, or why it has none.
    pub row: RowRead,
    /// Whether it is in the scene. A lost balloon keeps its circle and number, without a leader.
    pub drawn: bool,
    /// Where its arrow tip sits on paper (sheet millimetres), when its view is drawn and it has a tip.
    pub tip_mm: Option<Vec2>,
    /// Why not, or why its number or leader is left out.
    pub why: Option<String>,
}

/// One end of a manual centre mark's arm or of a centre line, where the sheet drew it, for a grip
/// that drags it along its own line ([`CentreState`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CentreEnd {
    /// Which end, as the edit commands name it: a mark's arm `+x`, `+y`, `-x` or `-y` (along the
    /// sheet), or a line's `a` or `b`.
    pub key: &'static str,
    /// Where the end is drawn, on the sheet in millimetres.
    pub end_mm: Vec2,
    /// The other end of its stroke: the end runs out along the stroke from here.
    pub from_mm: Vec2,
}

/// A manual centre mark or centre line in the scene, with its ends in its record's order
/// ([`ARMS`](solidcraft_doc::drawing::centre_mark::ARMS), [`ENDS`](solidcraft_doc::drawing::centre_line::ENDS)),
/// read from its strokes before gaps are cut round what crosses them.
#[derive(Clone, Debug, PartialEq)]
pub struct CentreState {
    pub object: u64,
    pub kind: ObjectKind,
    pub ends: Vec<CentreEnd>,
    /// A pitch circle's radial lines, each one's unit way out from the circle's centre, in its
    /// holes' order: what names the hole of a radial piece once gaps are cut. Empty for the others.
    pub rays: Vec<Vec2>,
}

/// One revision tag on a sheet: whether it is in the scene, with why not, or why its text is left out.
#[derive(Clone, Debug, PartialEq)]
pub struct TagState {
    pub tag: u64,
    pub drawn: bool,
    pub why: Option<String>,
}

/// Where one object of a sheet's scene sits on paper, for picking and marking it. Beside the scene,
/// not in it, so no writer sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheetObject {
    pub object: u64,
    pub kind: ObjectKind,
    /// The box round what it draws, along its lines' paths; with no lines, its boundary. Never empty
    /// ([`SheetObject::on_paper`]).
    pub bounds_mm: Aabb2,
    /// A view's boundary ([`crate::drawing_view::on_sheet`]), so a view that can't be drawn can
    /// still be picked.
    pub boundary_mm: Option<Aabb2>,
}

impl SheetObject {
    /// `object` where it sits on paper: round what it draws (`drawn`), else at its boundary. What
    /// draws nothing and has no boundary, such as a note whose one field has no value, isn't on the
    /// paper or off it, so it is no object: nothing picks it, marks it or finds it off the sheet.
    fn on_paper(object: u64, kind: ObjectKind, drawn: Aabb2, boundary_mm: Option<Aabb2>) -> Option<Self> {
        let bounds_mm = Some(drawn).filter(|b| !b.is_empty()).or(boundary_mm)?;
        Some(Self { object, kind, bounds_mm, boundary_mm })
    }
}

/// What became of one authored sheet sketch. Writer support is checked separately.
#[derive(Clone, Debug, PartialEq)]
pub enum SketchStatus {
    Drawn,
    Failed(String),
}

impl SketchStatus {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Drawn => "drawn",
            Self::Failed(_) => "failed",
        }
    }
}

/// One sheet sketch, independently of projected-view status.
#[derive(Clone, Debug)]
pub struct SketchState {
    pub sketch: u64,
    pub status: SketchStatus,
}

/// What became of a drawing-owned fill. A lost association retains visible
/// geometry but is refused by exports, independently of its sketch's strokes.
#[derive(Clone, Debug, PartialEq)]
pub enum FillStatus {
    Drawn,
    LostBoundary(String),
    Failed(String),
}

impl FillStatus {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Drawn => "drawn",
            Self::LostBoundary(_) => "lost_boundary",
            Self::Failed(_) => "failed",
        }
    }
}

#[derive(Clone, Debug)]
pub struct FillState {
    pub fill: u64,
    pub sketch: u64,
    pub status: FillStatus,
}

/// One sheet drawn at once ([`build`]).
#[derive(Clone, Debug)]
pub struct SheetScene {
    pub scene: Scene,
    /// Each view on the sheet, in id order.
    pub views: Vec<ViewState>,
    /// The sheet's border, then each view on it, then each dimension, note, balloon and table drawn, in paint order:
    /// each that is on paper ([`SheetObject::on_paper`]).
    pub objects: Vec<SheetObject>,
    /// Each dimension of a view on the sheet, by view and id.
    pub dimensions: Vec<DimensionState>,
    /// Each sketch on the sheet, in id order.
    pub sketches: Vec<SketchState>,
    /// Sheet-owned fills, by drawing-global id.
    pub fills: Vec<FillState>,
    /// Each note of a view on the sheet, by view and id, then each note on the sheet, by id.
    pub notes: Vec<NoteState>,
    /// Centre annotations omitted and why.
    pub annotation_failures: Vec<AnnotationFailure>,
    /// Each automatic centre mark and centre line drawn, in paint order.
    pub auto_marks: Vec<AutoMarkState>,
    /// Each manual centre mark and centre line drawn, with its ends.
    pub centres: Vec<CentreState>,
    /// The middle of each centre mark drawn, manual and automatic, on the sheet in millimetres.
    pub mark_middles: Vec<Vec2>,
    /// Each balloon of a view on the sheet, by view and id.
    pub balloons: Vec<BalloonState>,
    /// Each table on the sheet, by id.
    pub tables: Vec<TableState>,
    /// Each revision tag on the sheet, in the drawing's order.
    pub tags: Vec<TagState>,
    /// The views, dimensions, notes, balloons, sketches and fills a deferred drawing shows as they last
    /// were ([`as_shown`]), each with its kind as the scene knew it, so no reader works the kind out again
    /// from the id.
    pub out_of_date: Vec<(u64, ObjectKind)>,
    /// Each section view's cutting line drawn on its parent on the sheet ([`cut_at`] picks them).
    pub cuts: Vec<CutState>,
    /// What each view whose lines are in the scene drew them from: its world state and its bodies.
    drawn: Vec<(Arc<ModelState>, Arc<Owners>)>,
}

impl SheetScene {
    /// Each body the views in the scene draw, with the world state it was drawn from: what the sheet
    /// shows of the model, a deferred drawing's as it last was.
    pub fn bodies_drawn(&self) -> impl Iterator<Item = (&Arc<ModelState>, &Shown)> {
        self.drawn.iter().flat_map(|(state, owners)| owners.bodies.iter().map(move |shown| (state, shown)))
    }

    /// Only views whose pictures were accepted into this scene, with the model
    /// and body choices that drew them, even while the drawing is deferred.
    pub(crate) fn picture_sources(&self) -> impl Iterator<Item = (&PictureSource, &Arc<ModelState>, &[Shown])> {
        self.drawn.iter().filter_map(|(state, owners)| Some((owners.picture.as_ref()?, state, owners.bodies.as_slice())))
    }
}

/// Whether view `id` is one of `views` whose lines are in the scene.
fn in_scene(views: &[ViewState], id: u64) -> bool {
    views.iter().any(|view| view.view == id && view.status == Status::Drawn)
}

/// One sheet as the provider last drew it ([`extract`]).
#[derive(Clone, Debug)]
pub struct SheetView {
    pub scene: Arc<Scene>,
    /// Goes up each time `scene` changes, so the page redraws only then.
    pub generation: u64,
    /// Each view on the sheet drawn so far, in id order, as it was last drawn.
    pub views: Vec<ViewState>,
    /// The views out of date, in id order: not drawn yet, or drawn from another model or with other
    /// settings than they have now. Their last lines stay in the scene until [`step`] draws them.
    pub stale: Vec<u64>,
    /// The sheet's border, then each view and dimension drawn so far, where it was last drawn.
    pub objects: Arc<[SheetObject]>,
    /// Each dimension of a view on the sheet read so far, by view and id, as it last was.
    pub dimensions: Vec<DimensionState>,
    /// The dimensions out of date whose views aren't: [`step`] reads them once the views are done.
    pub stale_dimensions: Vec<u64>,
    /// Each sketch drawn so far, in id order.
    pub sketches: Vec<SketchState>,
    /// Sketches not solved from their current records and source definitions yet.
    pub stale_sketches: Vec<u64>,
    /// Sheet-owned fills, by drawing-global id.
    pub fills: Vec<FillState>,
    pub stale_fills: Vec<u64>,
    /// Each note of a view on the sheet read so far, then each note on the sheet, as it last was.
    pub notes: Vec<NoteState>,
    /// The notes of views up to date that are out of date: [`step`] reads them with the dimensions.
    pub stale_notes: Vec<u64>,
    /// Each balloon of a view on the sheet read so far, by view and id, as it last was.
    pub balloons: Vec<BalloonState>,
    /// The balloons of views up to date that are out of date: [`step`] reads them with the dimensions.
    pub stale_balloons: Vec<u64>,
    /// Each table on the sheet, by id, as it last was.
    pub tables: Vec<TableState>,
    /// Each revision tag on the sheet, in the drawing's order, as it last was.
    pub tags: Vec<TagState>,
    /// A title block's, a dimension's, a note's, a balloon's, a table's or a weld symbol's text waits for the search for a font to fall
    /// back to: the page extracts again on its next tick, and the text is set once the search has answered.
    pub waiting_for_fonts: bool,
    /// Centre annotations omitted and why, as last shown.
    pub annotation_failures: Vec<AnnotationFailure>,
    /// Each automatic centre mark and centre line drawn, as last shown.
    pub auto_marks: Arc<[AutoMarkState]>,
    /// Each manual centre mark and centre line drawn, with its ends, as last shown.
    pub centres: Vec<CentreState>,
    /// The middle of each centre mark drawn, manual and automatic, as last shown.
    pub mark_middles: Vec<Vec2>,
    /// The pixels of each picture in `scene` drawn so far ([`SheetPicture`]): each view's by view and
    /// bottom first, then each image's, its placements by id and then its logos. Made again for each
    /// answer, so a picture done shows without the scene changing.
    pub pictures: Arc<[SheetPicture]>,
    /// A picture is out of date: [`step`] is drawing it, so the page keeps ticking.
    pub drawing_pictures: bool,
    /// Each section view's cutting line drawn on its parent so far, where it was last drawn.
    pub cuts: Arc<[CutState]>,
}

/// The pixels of one picture of a sheet's scene, as the page last drew them ([`step`]). The page
/// finds it by the `source` of an [`Item::Picture`] and draws `rows` over `grid`'s rectangle at the
/// item's opacity. A new picture is new `rows`, so the page can key its texture by their address.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetPicture {
    pub source: u64,
    /// The view it is a picture of; 0 for an image on the sheet, placed or a logo (its source names
    /// it).
    pub view: u64,
    /// Where on the sheet its pixels lie: its rectangle at the sheet's dpi, or coarser for a large one.
    pub grid: PixelGrid,
    /// Its pixels, `grid.width` by `grid.height`: straight alpha sRGB RGBA, top row first. None
    /// before it is first drawn, or when it can't be drawn (`why`).
    pub rows: Option<Arc<[u8]>>,
    /// The rows are its last picture, from before its view or its bodies changed: a new one is
    /// being drawn.
    pub stale: bool,
    /// Why it can't be drawn.
    pub why: Option<String>,
}

/// What is under a point of a sheet ([`hit`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub object: u64,
    pub kind: ObjectKind,
    /// The point is within the band of the box's edge: where a view is grabbed rather than clicked
    /// through.
    pub on_edge: bool,
}

/// Every object of `objects` under `point_mm`: what [`hit`] finds first, then what it finds with
/// that one out of the way, and so on, each object once.
pub fn hits(objects: &[SheetObject], point_mm: Vec2, band_mm: f64) -> Vec<Hit> {
    let mut left = objects.to_vec();
    let mut found = Vec::new();
    while let Some(next) = hit(&left, point_mm, band_mm) {
        left.retain(|object| object.object != next.object);
        found.push(next);
    }
    found
}

/// The object of `objects`, in paint order, under `point_mm` on paper: of those whose box holds the
/// point within `band_mm`, the smallest, then the topmost. A view's box is its boundary, so one that
/// can't be drawn is still there; a dimension's is round its lines. The sheet's border is never hit.
/// A point or a band that isn't a finite number, or a band below 0, hits nothing. One pass over the
/// objects, cheap enough for every hover.
pub fn hit(objects: &[SheetObject], point_mm: Vec2, band_mm: f64) -> Option<Hit> {
    if !point_mm.is_finite() || !band_mm.is_finite() || band_mm < 0.0 {
        return None;
    }
    let mut found: Option<(f64, Hit)> = None;
    for object in objects.iter().filter(|o| o.kind != ObjectKind::DrawingBorder) {
        let b = object.boundary_mm.unwrap_or(object.bounds_mm);
        if !b.inflated(band_mm).contains(point_mm) {
            continue;
        }
        let size = b.size();
        let area = size.x * size.y;
        // `<=`: of two the same size, the one painted later is on top.
        if found.as_ref().is_none_or(|(smallest, _)| area <= *smallest) {
            let to_edge = [point_mm.x - b.min.x, b.max.x - point_mm.x, point_mm.y - b.min.y, b.max.y - point_mm.y];
            let on_edge = to_edge.iter().any(|gap| gap.abs() <= band_mm);
            found = Some((area, Hit { object: object.object, kind: object.kind, on_edge }));
        }
    }
    found.map(|(_, hit)| hit)
}

/// A section view's cutting line where its parent draws it on the sheet (#32740): the section is the
/// object a click on the line picks, by its strokes rather than by a box, so the line never takes
/// a click on the parent beside it ([`cut_at`]). With the map its points went through, so the page
/// grips the line where it is drawn and takes moved points back through the very same map.
#[derive(Clone, Debug, PartialEq)]
pub struct CutState {
    /// The section view.
    pub view: u64,
    pub parent: u64,
    /// The line on the parent's plane, as the section keeps it.
    pub line: CuttingLine,
    /// The parent's paper map ([`ViewFrame::paper_map`]), about the parent's centre.
    pub map: Similarity2,
    /// The parent's centre on the sheet.
    pub centre: Vec2,
    /// Half the size of its letter on the sheet, when the letter is drawn.
    pub letter_half: Option<Vec2>,
    /// The corners of the box round each text and symbol placed on the sheet, the same list for every
    /// cut: what is on top where it lies over a line ([`Self::covered_at`]).
    pub over: Arc<[[Vec2; 4]]>,
}

impl CutState {
    /// A point of the parent's plane on the sheet.
    pub fn to_sheet(&self, p: Vec2) -> Vec2 {
        self.map.apply(p) + self.centre
    }

    /// A point of the sheet on the parent's plane: [`Self::to_sheet`] undone.
    pub fn to_plane(&self, p: Vec2) -> Vec2 {
        self.map.unapply(p - self.centre)
    }

    /// The line's points on the sheet.
    pub fn points_mm(&self) -> Vec<Vec2> {
        self.line.points().iter().map(|p| self.to_sheet(*p)).collect()
    }

    /// The way the arrows point on the sheet, a unit vector: the line's own arrows' way carried
    /// through the map. None when the map folds it onto a point.
    pub fn arrows_way(&self) -> Option<Vec2> {
        let (_, arrows) = self.line.first_way();
        self.map.unit_way(arrows)
    }

    /// Each arrow on the sheet, from its base on an end of the line to its tip: at each end that
    /// crosses the arrows' way ([`CuttingLine::last_end_arrowed`]), all pointing that way.
    pub fn arrows_mm(&self) -> Vec<(Vec2, Vec2)> {
        let (points, Some(way)) = (self.points_mm(), self.arrows_way()) else { return Vec::new() };
        let ends = match (points.first(), points.last()) {
            (Some(first), Some(last)) if self.line.last_end_arrowed() => vec![*first, *last],
            (Some(first), _) => vec![*first],
            _ => Vec::new(),
        };
        ends.into_iter().map(|end| (end, end + way * crate::drawing_dimension_paper::ARROW_LEN_MM)).collect()
    }

    /// Each arrow's letter on the sheet, as the box it is drawn in: past the arrow's tip by [`CUT_GAP_MM`], its
    /// middle half its size further on, so its nearest corner meets the gap. None while the letter is hidden.
    pub fn letters_mm(&self) -> Vec<Aabb2> {
        let (Some(half), Some(way)) = (self.letter_half, self.arrows_way()) else { return Vec::new() };
        self.arrows_mm().into_iter().map(|(_, tip)| Aabb2::past_tip(tip, way, CUT_GAP_MM, half)).collect()
    }

    /// Whether a note, a dimension's text, a label or a symbol lies over `p` on the sheet: there it is on
    /// top of the line and its arrows, and a click, a drag or a double-click is its own (#32741).
    pub fn covered_at(&self, p: Vec2) -> bool {
        let inside = |corners: &[Vec2; 4]| corners.iter().copied().collect::<Aabb2>().contains(p) && Ring::new(corners.to_vec()).contains(p);
        self.over.iter().any(inside)
    }

    /// What a click finds the section by ([`HitBy::Stroke`]): the line, then each arrow, on the sheet.
    fn strokes_mm(&self) -> Vec<Vec<Vec2>> {
        let mut runs = vec![self.points_mm()];
        runs.extend(self.arrows_mm().into_iter().map(|(base, tip)| vec![base, tip]));
        runs
    }
}

/// How a click on a sheet finds a drawing object ([`hit_sheet`], #32740).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitBy {
    /// By the strokes it draws: of those within the band of the point, the nearest.
    Stroke,
    /// By the box round what it draws: of the boxes that hold the point, the smallest ([`hit`]).
    Box,
}

/// The order [`hit_sheet`] asks in: every kind found by its strokes, then every kind found by its box.
/// Strokes go first, rather than views' boxes last, for two reasons. A stroke is drawn over other
/// objects' boxes, so it must win over them: a section's cutting line over its parent view (#32740 Q3),
/// a leader across a dimension's box. A text or a symbol that lies over the stroke is on top of it, so
/// there the boxes are asked ([`CutState::covered_at`]). And the boxes keep the one smallest-box rule
/// among themselves, so a small view under a large table is still found as before.
pub const HIT_ORDER: [HitBy; 2] = [HitBy::Stroke, HitBy::Box];

/// How a click finds each kind of record on a sheet, in one exhaustive `match`, so a new kind does not
/// compile until it says. Every kind is found by its box. A section view is also found by its cutting
/// line and arrows on its parent ([`CutState`]). A later kind found by its strokes (a centre line, a
/// leader) says [`HitBy::Stroke`] here and joins [`stroked`]'s list.
pub fn hit_by(kind: RecordKind) -> &'static [HitBy] {
    match kind {
        RecordKind::View => &[HitBy::Stroke, HitBy::Box],
        RecordKind::Dimension
        | RecordKind::Balloon
        | RecordKind::Note
        | RecordKind::CentreMark
        | RecordKind::CentreLine
        | RecordKind::CentreCircle
        | RecordKind::PlacedSymbol
        | RecordKind::SheetImage
        | RecordKind::RevisionTag
        | RecordKind::FeatureFrame
        | RecordKind::DatumFeature
        | RecordKind::WeldAnnotation
        | RecordKind::Table
        | RecordKind::Sketch
        | RecordKind::Fill => &[HitBy::Box],
    }
}

/// Every record on the sheet found by its strokes, with its kind, what a click on it hits, the runs it
/// draws and the boxes of the text it draws (a section's letters): one list for every such kind.
fn stroked(cuts: &[CutState]) -> impl Iterator<Item = (RecordKind, Hit, Vec<Vec<Vec2>>, Vec<Aabb2>)> + '_ {
    cuts.iter().map(|cut| (RecordKind::View, Hit { object: cut.view, kind: ObjectKind::View, on_edge: true }, cut.strokes_mm(), cut.letters_mm()))
}

/// Of the records found by their strokes ([`stroked`]), the one whose strokes pass nearest
/// `point_mm`, within `band_mm`, a point inside its text counting as on it: of two as near, the later.
/// None where something with text lies over it ([`CutState::covered_at`]). A point or a band that isn't
/// finite is near nothing.
fn stroke_hit(cuts: &[CutState], point_mm: Vec2, band_mm: f64) -> Option<Hit> {
    if !point_mm.is_finite() || !band_mm.is_finite() {
        return None;
    }
    let mut found: Option<(f64, Hit)> = None;
    for (_, hit, runs, text) in stroked(cuts).filter(|(kind, ..)| hit_by(*kind).contains(&HitBy::Stroke)) {
        let distance = if text.iter().any(|b| b.contains(point_mm)) {
            0.0
        } else {
            let Some(near) = cad_geom::vec_geom::nearest_on_polylines(&runs, point_mm) else { continue };
            near.dist(point_mm)
        };
        if distance <= band_mm && found.is_none_or(|(nearest, _)| distance <= nearest) {
            found = Some((distance, hit));
        }
    }
    found.map(|(_, hit)| hit).filter(|hit| !cuts.iter().any(|cut| cut.view == hit.object && cut.covered_at(point_mm)))
}

/// The section view whose cutting line or arrows on the sheet pass within `band_mm` of `point_mm`
/// (the stroke step of [`hit_sheet`] with only the cuts asked): of two as near, the later.
pub fn cut_at(cuts: &[CutState], point_mm: Vec2, band_mm: f64) -> Option<u64> {
    stroke_hit(cuts, point_mm, band_mm).map(|hit| hit.object)
}

/// What is under `point_mm` on the sheet, the one rule for picking there: each way of [`HIT_ORDER`]
/// asked in turn, every kind [`hit_by`] names for it at once, and the first found wins. A section's
/// cutting line is picked as its section view. The page's hover and clicks and `drawing.scene.hit`
/// pick through it.
pub fn hit_sheet(objects: &[SheetObject], cuts: &[CutState], point_mm: Vec2, band_mm: f64) -> Option<Hit> {
    HIT_ORDER.into_iter().find_map(|way| match way {
        HitBy::Stroke => stroke_hit(cuts, point_mm, band_mm),
        HitBy::Box => hit(objects, point_mm, band_mm),
    })
}

/// The stroke of `items` nearest `point_mm`, within `band_mm`, and how far it is: of two as near, the
/// one painted later. Only the pieces whose box reaches the point are measured; pictures, fills and
/// text are passed over. A point that isn't a finite number is near nothing.
pub fn nearest_stroke(items: &[Item], point_mm: Vec2, band_mm: f64) -> Option<(usize, f64)> {
    nearest_indexed_stroke(items.iter().enumerate(), point_mm, band_mm)
}

fn nearest_indexed_stroke<'a>(items: impl Iterator<Item = (usize, &'a Item)>, point_mm: Vec2, band_mm: f64) -> Option<(usize, f64)> {
    let mut found: Option<(usize, f64)> = None;
    for (at, item) in items {
        let Item::Stroke { path, .. } = item else { continue };
        for seg in path.iter().filter(|seg| seg.bounds().inflated(band_mm).contains(point_mm)) {
            let distance = seg.point_at(seg.closest_param(point_mm)).dist(point_mm);
            if distance <= band_mm && found.is_none_or(|(_, nearest)| distance <= nearest) {
                found = Some((at, distance));
            }
        }
    }
    found
}

/// A line of a view on a sheet ([`line_at`]): the body that drew it and what of the body.
#[derive(Clone, Debug, PartialEq)]
pub struct LineHit {
    pub view: u64,
    pub body: Shown,
    pub source: Source,
    /// How far the point is from it, on paper.
    pub distance_mm: f64,
    /// The stroke as the view draws it, in paper millimetres from the sheet's lower-left corner: the
    /// edge projected, which a Dimension tool reads to tell a straight edge from a round one.
    pub path: Vec<Seg2>,
    /// How far the view is turned on its sheet, as `path` is drawn: a dimension's direction is read on
    /// the view's own axes, before the turn (#27445).
    pub turn: crate::drawing_dimension_paper::Turn,
}

/// The line under `point_mm` on sheet `sheet` of the drawing open, within `band_mm`: in the view
/// [`hit`] there, the nearest of its strokes ([`nearest_stroke`]). The sheet's views out of date are
/// drawn first, as the page draws them ([`step`]), so the line is one the page shows. A view that
/// can't be drawn, or isn't in the scene, has no lines. A view of another configuration evaluates a
/// copy of the design; the design is unchanged.
pub fn line_at(s: &mut Session, sheet: u64, point_mm: Vec2, band_mm: f64) -> Result<Option<LineHit>> {
    line_in(s, sheet, point_mm, band_mm, true, LineFor::Any)
}

/// [`line_at`] as the sheet shows it now, drawing nothing: a view out of date has no lines until
/// the provider has drawn it beside the window. For a pick that follows the pointer, which must
/// not draw a view on the window's thread each time the pointer moves.
pub fn line_shown_at(s: &mut Session, sheet: u64, point_mm: Vec2, band_mm: f64) -> Result<Option<LineHit>> {
    line_in(s, sheet, point_mm, band_mm, false, LineFor::Any)
}

/// [`line_shown_at`] for a cutting line: never in a view that shows its cut faces alone, which isn't cut
/// again. A revolved one lies over the view it cuts, whose lines are then the ones under the pointer.
pub fn line_shown_to_cut_at(s: &mut Session, sheet: u64, point_mm: Vec2, band_mm: f64) -> Result<Option<LineHit>> {
    line_in(s, sheet, point_mm, band_mm, false, LineFor::Cut)
}

/// A dimension pick on a non-section view. Prefer the nearest hidden stroke in the band,
/// then a hidden edge covered by a different body. Otherwise use the normal pick.
/// A hover (draw = false) reads only the sheet as it currently shows.
pub fn line_preferring_hidden(s: &mut Session, sheet: u64, point_mm: Vec2, band_mm: f64, draw: bool) -> Result<Option<LineHit>> {
    line_in(s, sheet, point_mm, band_mm, draw, LineFor::Dimension)
}

/// Whether view `view`, as last drawn, has a line a click can pick ([`line_at`]): a stroke a body
/// drew. A view still drawing or one that failed has none, nor a flat pattern view, nor a view
/// shaded with no edges, whose picture draws it. What a tool says when a click on a view picks
/// nothing.
pub fn has_pickable_lines(s: &Session, view: u64) -> bool {
    s.drawing_scenes.views.get(&view).is_some_and(|entry| match &entry.drawn {
        Drawn { group: Some(_), owners: Some(owners), .. } => owners.items.iter().any(Option::is_some),
        _ => false,
    })
}

/// What a line is picked for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LineFor {
    Any,
    /// [`line_preferring_hidden`].
    Dimension,
    /// [`line_shown_to_cut_at`].
    Cut,
}

/// Where and how [`lines_in`] picks.
#[derive(Clone, Copy)]
struct LinePick {
    point_mm: Vec2,
    band_mm: f64,
    draw: bool,
    pick: LineFor,
    only_first: bool,
}

/// [`line_at`], drawing the sheet's views out of date first when `draw`, else leaving them out.
fn line_in(s: &mut Session, sheet: u64, point_mm: Vec2, band_mm: f64, draw: bool, pick: LineFor) -> Result<Option<LineHit>> {
    Ok(lines_in(s, sheet, point_mm, band_mm, draw, pick, true)?.into_iter().next())
}

/// Every line of the view under `point_mm` within `band_mm`, nearest first (the first is [`line_at`]'s),
/// drawing the sheet's views out of date first when `draw`. A filleted edge draws strokes almost on top
/// of each other, so a tool that can use only some of them (Center Mark) takes the nearest it can.
pub fn lines_at(s: &mut Session, sheet: u64, point_mm: Vec2, band_mm: f64, draw: bool) -> Result<Vec<LineHit>> {
    lines_in(s, sheet, point_mm, band_mm, draw, LineFor::Any, false)
}

/// Picked for a [`LineFor::Dimension`], the first is the hidden line there, when there is one.
/// `only_first` leaves out the others. A revolved section lies over its parent on purpose, so where the
/// view [`hit`] there has no line in reach, the other of the two is picked through it.
fn lines_in(s: &mut Session, sheet: u64, point_mm: Vec2, band_mm: f64, draw: bool, pick: LineFor, only_first: bool) -> Result<Vec<LineHit>> {
    let d = s.drawing(CMD)?.clone();
    let answer = if draw {
        extract(s, sheet)?;
        settle(s, &d);
        extract(s, sheet)?
    } else {
        extract(s, sheet)?
    };
    let read = |o: &SheetObject| pick != LineFor::Cut || d.cut_only(o.object).is_none();
    let mut views: Vec<SheetObject> = answer.objects.iter().filter(|o| o.kind == ObjectKind::View && read(o)).copied().collect();
    let Some(view) = hit(&views, point_mm, band_mm).map(|h| h.object) else { return Ok(Vec::new()) };
    let how = LinePick { point_mm, band_mm, draw, pick, only_first };
    let lines = lines_on(s, &d, &answer, sheet, view, how)?;
    if !lines.is_empty() {
        return Ok(lines);
    }
    views.retain(|o| crate::drawing_view::turned_into(&d, view, o.object));
    match hit(&views, point_mm, band_mm) {
        Some(through) => lines_on(s, &d, &answer, sheet, through.object, how),
        None => Ok(lines),
    }
}

/// [`lines_in`] on view `view` of sheet `sheet`, as `answer` holds it.
fn lines_on(s: &Session, d: &Drawing, answer: &SheetView, sheet: u64, view: u64, how: LinePick) -> Result<Vec<LineHit>> {
    let LinePick { point_mm, band_mm, draw, pick, only_first } = how;
    // Following the pointer, a view out of date has no lines until it is drawn beside the window.
    // A drawing held until it is updated draws nothing meanwhile: there, as for a click, the lines
    // picked are those the view shows, of the model as it was.
    let drawing_soon = !draw && !held(s, d) && answer.stale.contains(&view);
    if drawing_soon || !answer.views.iter().any(|v| v.view == view && v.status == Status::Drawn) {
        return Ok(Vec::new());
    }
    let centre = views_on(s, d, sheet)?.into_iter().find(|(id, ..)| *id == view).map(|(.., centre)| centre);
    let (Some(centre), Some(entry)) = (centre, s.drawing_scenes.views.get(&view)) else { return Ok(Vec::new()) };
    let Drawn { group: Some(group), owners: Some(owners), .. } = &entry.drawn else { return Ok(Vec::new()) };
    // The group is centred on the view, as it was drawn.
    // Break marks and section outlines can touch a genuine model edge. Only strokes with a
    // model source compete for a model pick, even when a decoration is painted over that edge.
    let point = point_mm - centre;
    // Section edges belong to the cut solid, not necessarily the original model.
    let prefer_hidden = pick == LineFor::Dimension && entry.view.cut.is_none();
    let hidden = if prefer_hidden {
        // A dashed model stroke has one continuous path, including its gaps.
        owners.nearest_matching(&group.items, point, band_mm, |item| matches!(item, Item::Stroke { pattern: Some(_), .. }))
    } else {
        None
    };
    let found = match hidden {
        Some(line) => vec![line],
        None if only_first => owners.nearest(&group.items, point, band_mm).into_iter().collect(),
        None => owners.within(&group.items, point, band_mm),
    };
    let turn = crate::drawing_dimension_paper::Turn::of(entry.view.rotation);
    let mut lines = Vec::new();
    for (at, distance_mm) in found {
        let Some((shown, source)) = owners.items.get(at).copied().flatten() else { continue };
        let Some(Item::Stroke { path, .. }) = group.items.get(at) else { continue };
        // Moved as the sheet draws it ([`moved`]).
        let (shown, source, distance_mm, path) = if prefer_hidden
            && hidden.is_none()
            && let Some((back, edge, seg, distance)) = owners.covered_under(shown, point, band_mm, distance_mm)
        {
            (back, edge, distance, shifted(&[seg], centre))
        } else {
            (shown, source, distance_mm, shifted(path, centre))
        };
        let Some(body) = owners.bodies.get(shown).cloned() else { continue };
        let under = match source {
            Source::Silhouette { face } => edge_under_outline(s, entry, &body, face, &shifted(&path, Vec2::ZERO - centre), point, draw),
            Source::Edge { .. } => None,
        };
        // Only a tangent edge is left undrawn under an outline: a drawn edge covers it.
        let source = under.map_or(source, |edge| Source::Edge { edge, tangent: true });
        lines.push(LineHit { view, body, source, distance_mm, path, turn });
    }
    Ok(lines)
}

/// How near on paper, in mm, a model edge lies to a torus's outline to run along it.
const OUTLINE_EDGE_MM: f64 = 1e-3;

/// The edge a torus's straight outline runs along at `point`, where it meets the face beside it.
/// A view that hides tangent edges draws only the outline there, and the pick is the edge all the
/// same (#37684): a height is measured from it, and the torus's radius from its curved outline.
/// `outline` is its stroke and `point` the pointer, both on paper from the view's centre. The edges
/// are placed by the frame `entry`'s lines were drawn through, so they lie where the sheet shows the
/// outline. None where the outline stands alone, and while the pointer only moves (`click` false)
/// over a view whose copy of the design takes an evaluation to make.
fn edge_under_outline(s: &Session, entry: &Entry, body: &Shown, face: usize, outline: &[Seg2], point: Vec2, click: bool) -> Option<usize> {
    use solidcraft_feature_drawing::view_break;
    let seg = outline.iter().min_by(|x, y| x.distance_to(point).total_cmp(&y.distance_to(point)))?;
    let Seg2::Line { a, b } = *seg else { return None };
    let at = seg.point_at(seg.closest_param(point));
    let frame = entry.drawn.frame?;
    let breaks = entry.view.breaks.as_ref().map(|b| b.map(entry.view.scale.value)).transpose().ok()?;
    let mut sessions = ViewSessions::new(s);
    // Such a copy is not made as the pointer moves (`Choice::evaluates`): the hover shades the
    // same stroke either way.
    if !click && sessions.choice(&entry.view).evaluates() {
        return None;
    }
    let from = sessions.of(&entry.view).ok()?;
    let mut left = view_break::MAX_CUT_WORK;
    for (edge, points) in from.doc.torus_face_edges(&from.model, &body.body, face, &body.path) {
        let paper: Vec<Vec2> = points.into_iter().map(|p| frame.to_paper(p)).collect();
        let mut drawn: Vec<Seg2> = paper.iter().zip(paper.iter().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect();
        if let Some(breaks) = &breaks {
            let Ok(cut) = view_break::stroke(&frame, breaks, &drawn, OUTLINE_EDGE_MM, &mut left) else { continue };
            drawn = cut.runs.into_iter().flatten().collect();
        }
        // A stretch of the edge through the point and along the outline, not one that only crosses it.
        let lies = |seg: &Seg2| {
            let ends = [seg.point_at(0.0), seg.point_at(1.0)];
            seg.distance_to(at) <= OUTLINE_EDGE_MM && cad_geom::circle_points::on_line(a, b, &ends, OUTLINE_EDGE_MM)
        };
        if drawn.iter().any(lies) {
            return Some(edge);
        }
    }
    None
}

/// A centre annotation, by what it is and its record's id ([`CentreHit`]), or the hole centre an
/// automatic one marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CentreObject {
    Mark(u64),
    Line(u64),
    Circle(u64),
    /// A pitch circle's radial line through one of its holes: the circle, and the hole's number in
    /// the circle's list.
    Radius(u64, usize),
    /// One of a centre line's own ends, its point and not where its overshoot ends: the line, and
    /// the end's index in [`ENDS`](solidcraft_doc::drawing::centre_line::ENDS).
    LineEnd(u64, u8),
    /// The centre of a hole an automatic mark or hole grid line marks, which has no record: the
    /// mark's number among its view's as drawn now, and the point's among the mark's (a grid line's
    /// end). A dimension ends on the hole's own centre ([`CentreHit::rim`]).
    Automatic(u32, u8),
}

/// A centre annotation of a view on a sheet, or the hole centre an automatic one marks
/// ([`centre_at`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CentreHit {
    pub view: u64,
    pub object: CentreObject,
    /// How far the point is from it, on paper.
    pub distance_mm: f64,
    /// Its strokes as the sheet draws them, in paper millimetres from the sheet's lower-left corner:
    /// what a tool shades. A pitch circle's round ones, or a radius's own.
    pub path: Vec<Seg2>,
    /// Its centre as the sheet draws it, on paper: a mark's, where its arms' lines cross, a pitch
    /// circle's, or a line end's point. None for a line or a radius.
    pub centre: Option<Vec2>,
    /// How far its view is turned on its sheet, as `path` and `centre` are drawn ([`LineHit::turn`]).
    pub turn: crate::drawing_dimension_paper::Turn,
    /// For an automatic mark's hole centre, the rim whose centre it is, by its persistent name, as
    /// the hole's mark names it: what a dimension ending there names. None for a manual annotation.
    pub rim: Option<solidcraft_doc::drawing::dimension::ModelEdge>,
}

/// The manual centre annotation under `point_mm` on sheet `sheet` of the drawing open, within
/// `band_mm`: of the strokes the sheet draws for its centre marks, centre lines and pitch circles,
/// the nearest ([`nearest_stroke`]), as the sheet shows them now, drawing nothing
/// ([`line_shown_at`]). A pitch circle's radial line through a hole is that hole's radius, not the
/// circle; within the band of a centre line's own end (its point, its overshoot taken off) the line
/// is that end; and an automatic mark or hole grid line drawn nearer than any of them is the hole
/// centre it marks ([`CentreObject::Automatic`]). What the Dimension tool weighs against the model
/// line there to dimension to one.
pub fn centre_at(s: &mut Session, sheet: u64, point_mm: Vec2, band_mm: f64) -> Result<Option<CentreHit>> {
    // Asked as the pointer moves: a drawing with no centre annotation, manual or automatic, isn't
    // looked at.
    let d = s.drawing(CMD)?;
    if d.centre_marks.is_empty() && d.centre_lines.is_empty() && d.centre_circles.is_empty() && d.views.iter().all(|v| v.centre_marks.is_none()) {
        return Ok(None);
    }
    let answer = extract(s, sheet)?;
    // A view's automatic marks are read again from the model only when one is the nearest.
    let automatic = nearest_automatic(s.drawing(CMD)?, &answer, point_mm, band_mm);
    if let Some(view) = automatic
        && let Some(hit) = automatic_centre_at(s, view, point_mm, band_mm)?
    {
        return Ok(Some(hit));
    }
    let d = s.drawing(CMD)?;
    let object = |group: &Group| match group.kind {
        ObjectKind::CentreMark => d.centre_mark(group.object).map(|m| (m.view, CentreObject::Mark(m.id))),
        ObjectKind::CentreLine => match d.centre_circle(group.object) {
            Some(c) => Some((c.view, CentreObject::Circle(c.id))),
            None => d.centre_line(group.object).map(|l| (l.view, CentreObject::Line(l.id))),
        },
        _ => None,
    };
    let mut found: Option<(&Group, u64, CentreObject, usize, f64)> = None;
    for (group, (view, object)) in answer.scene.groups.iter().filter_map(|group| Some((group, object(group)?))) {
        if let Some((at, distance)) = nearest_indexed_stroke(group.items.iter().enumerate(), point_mm, band_mm)
            && found.is_none_or(|(.., nearest)| distance <= nearest)
        {
            found = Some((group, view, object, at, distance));
        }
    }
    let Some((group, view, mut object, at, distance_mm)) = found else { return Ok(None) };
    let round = |item: &Item| matches!(item, Item::Stroke { path, .. } if path.iter().all(|seg| matches!(seg, Seg2::Arc { .. })));
    let circle_centre = group.items.iter().find_map(|item| match item {
        Item::Stroke { path, .. } if round(item) => path.iter().find_map(|seg| match seg {
            Seg2::Arc { center, .. } => Some(*center),
            _ => None,
        }),
        _ => None,
    });
    // A pitch circle's other strokes are its radial lines, one hole's after another's.
    let rays = match object {
        CentreObject::Circle(circle) => {
            let ways = answer.centres.iter().find(|state| state.object == circle).map_or(&[][..], |state| state.rays.as_slice());
            circle_centre.map(|centre| radial_rays(&group.items, centre, round, ways)).unwrap_or_default()
        }
        _ => Vec::new(),
    };
    let ray = rays.get(at).copied().flatten();
    if let (CentreObject::Circle(circle), Some(hole)) = (object, ray) {
        object = CentreObject::Radius(circle, hole);
    }
    // A centre line's ends as drawn, each brought back by its own overshoot to its point: the nearer
    // within the band is the end picked.
    let mut end_point = None;
    if let CentreObject::Line(line) = object
        && let (Some(state), Some(record)) = (answer.centres.iter().find(|c| c.object == line), d.centre_line(line))
    {
        let point_of = |(end, past): (&CentreEnd, f64)| circle_points::moved_along(end.from_mm, end.end_mm, -past);
        let near = state.ends.iter().zip(record.ends()).map(point_of).enumerate().filter_map(|(i, p)| Some((i, p?)));
        if let Some((i, point)) = near.filter(|(_, p)| p.dist(point_mm) <= band_mm).min_by(|x, y| x.1.dist(point_mm).total_cmp(&y.1.dist(point_mm)))
            && let Ok(end) = u8::try_from(i)
        {
            object = CentreObject::LineEnd(line, end);
            end_point = Some(point);
        }
    }
    let shaded = |i: usize, item: &Item| match object {
        CentreObject::Circle(_) => round(item),
        CentreObject::Radius(..) => rays.get(i).copied().flatten() == ray,
        CentreObject::Mark(_) | CentreObject::Line(_) | CentreObject::LineEnd(..) | CentreObject::Automatic(..) => true,
    };
    let path: Vec<Seg2> = group
        .items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| match item {
            Item::Stroke { path, .. } if shaded(i, item) => Some(path.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect();
    let centre = match object {
        CentreObject::Circle(_) => circle_centre,
        // Its arms lie on two lines through its centre, gapped or not: any two that cross meet there.
        CentreObject::Mark(_) => {
            let arms: Vec<[Vec2; 2]> = path
                .iter()
                .filter_map(|seg| match seg {
                    Seg2::Line { a, b } => Some([*a, *b]),
                    _ => None,
                })
                .collect();
            let first = arms.first().copied();
            first.and_then(|first| arms.iter().find_map(|arm| cad_geom::line_pair::crossing(first, *arm, solidcraft_geom::LINEAR_TOL).ok()))
        }
        CentreObject::LineEnd(..) => end_point,
        CentreObject::Line(_) | CentreObject::Radius(..) | CentreObject::Automatic(..) => None,
    };
    let turn = crate::drawing_dimension_paper::Turn::of(s.drawing_scenes.views.get(&view).map_or(0.0, |entry| entry.view.rotation));
    Ok(Some(CentreHit { view, object, distance_mm, path, centre, turn, rim: None }))
}

/// The view whose automatic mark or line the sheet `answer` draws nearest `point_mm`, within
/// `band_mm`, when no manual centre annotation is drawn as near: a tie goes to the one placed by
/// hand ([`centre_at`]).
fn nearest_automatic(d: &Drawing, answer: &SheetView, point_mm: Vec2, band_mm: f64) -> Option<u64> {
    let mut nearest: Option<(f64, Option<u64>)> = None;
    for group in answer.scene.groups.iter().filter(|group| matches!(group.kind, ObjectKind::CentreMark | ObjectKind::CentreLine)) {
        // An automatic one is its view's; a manual one, its record's.
        let automatic = d.view(group.object).filter(|view| view.centre_marks.is_some()).map(|_| group.object);
        if let Some((_, distance)) = nearest_stroke(&group.items, point_mm, band_mm)
            && nearest.is_none_or(|(best, _)| distance < best || (automatic.is_none() && distance <= best))
        {
            nearest = Some((distance, automatic));
        }
    }
    nearest.and_then(|(_, view)| view)
}

/// The hole centre an automatic mark or hole grid line of view `view` marks under `point_mm`, within
/// `band_mm` ([`centre_at`]): of those drawn with a point to end on ([`marks::AutoPoint`]), the one
/// drawn nearest, and of its points the nearest whose reach the pointer is within. None between a
/// grid line's holes.
fn automatic_centre_at(s: &mut Session, view: u64, point_mm: Vec2, band_mm: f64) -> Result<Option<CentreHit>> {
    let Some((centre, drawn)) = automatic_drawn(s, view)? else { return Ok(None) };
    let local = point_mm - centre;
    let mut nearest: Option<(f64, usize, &marks::AutoDrawn)> = None;
    for (i, one) in drawn.iter().enumerate().filter(|(_, one)| !one.points.is_empty()) {
        let Some(group) = &one.mark.group else { continue };
        // `<=`: of two as near, the one drawn later, as the sheet paints them.
        if let Some((_, distance)) = nearest_stroke(&group.items, local, band_mm)
            && nearest.is_none_or(|(best, ..)| distance <= best)
        {
            nearest = Some((distance, i, one));
        }
    }
    let Some((distance_mm, mark, one)) = nearest else { return Ok(None) };
    let within = one.points.iter().enumerate().filter(|(_, point)| point.at.dist(local) <= point.reach_mm + band_mm);
    let Some((end, point)) = within.min_by(|(_, p), (_, q)| p.at.dist(local).total_cmp(&q.at.dist(local))) else { return Ok(None) };
    let (Ok(mark), Ok(end)) = (u32::try_from(mark), u8::try_from(end)) else { return Ok(None) };
    let items = one.mark.group.iter().flat_map(|group| &group.items);
    let path = items
        .filter_map(|item| match item {
            Item::Stroke { path, .. } => Some(shifted(path, centre)),
            _ => None,
        })
        .flatten()
        .collect();
    let turn = crate::drawing_dimension_paper::Turn::of(s.drawing_scenes.views.get(&view).map_or(0.0, |entry| entry.view.rotation));
    let rim = Some(point.rim.clone());
    Ok(Some(CentreHit { view, object: CentreObject::Automatic(mark, end), distance_mm, path, centre: Some(point.at + centre), turn, rim }))
}

/// For each of a pitch circle's items, the number of the hole whose radial line it draws, or none
/// for its round strokes. Each radial piece lies on the ray from `centre` through its hole, whose
/// way `ways` holds in the holes' order as drawn before gaps were cut, so a piece keeps its hole
/// even when a gap takes all of another hole's line.
fn radial_rays(items: &[Item], centre: Vec2, round: impl Fn(&Item) -> bool, ways: &[Vec2]) -> Vec<Option<usize>> {
    items
        .iter()
        .map(|item| {
            let Item::Stroke { path, .. } = item else { return None };
            if round(item) {
                return None;
            }
            let way = path.first().and_then(|seg| circle_points::way_to(centre, seg.point_at(0.5)))?;
            ways.iter().position(|ray| circle_points::same_ray(*ray, way, RAY_SINE))
        })
        .collect()
}

/// Two pieces of one radial line lie on one ray from the circle's centre: the sine between their
/// ways is at most this, a millionth of a radian.
const RAY_SINE: f64 = 1e-6;

/// A place of a flat pattern view's flat under a point (#19754): a straight edge, a bend line or a
/// round cut-out, as a dimension on the view names it.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatHit {
    pub view: u64,
    /// The sheet metal body whose flat the view draws.
    pub body: String,
    pub place: FlatRef,
    /// How far the point is from it, on paper.
    pub distance_mm: f64,
    /// The place as the view draws it, in paper millimetres from the sheet's lower-left corner: in a
    /// detail view the pieces of it in the region, in order.
    pub path: Vec<Seg2>,
    /// All of the place, also what lies past a detail's region: what a dimension on it measures.
    pub whole: Seg2,
    /// How far the view is turned on its sheet, as `path` is drawn.
    pub turn: crate::drawing_dimension_paper::Turn,
}

/// The place of a flat pattern view's flat under `point_mm` on sheet `sheet` of the drawing open,
/// within `band_mm`: in the view [`hit`] there, when it is a flat pattern view drawn now, the
/// nearest of its body's straight edges, bend lines and round cut-outs, of two as near the first.
/// In a detail view only what its region shows of them counts.
/// The sheet's views out of date are drawn first when `draw`, as [`line_at`] draws them.
pub fn flat_line_at(s: &mut Session, sheet: u64, point_mm: Vec2, band_mm: f64, draw: bool) -> Result<Option<FlatHit>> {
    let d = s.drawing(CMD)?.clone();
    let answer = if draw {
        extract(s, sheet)?;
        settle(s, &d);
        extract(s, sheet)?
    } else {
        extract(s, sheet)?
    };
    let views: Vec<SheetObject> = answer.objects.iter().filter(|o| o.kind == ObjectKind::View).copied().collect();
    let Some(view) = hit(&views, point_mm, band_mm).map(|h| h.object) else { return Ok(None) };
    let Ok(resolved) = d.resolve_view(view) else { return Ok(None) };
    let Some(FlatOf { body, .. }) = resolved.flat else { return Ok(None) };
    if !answer.views.iter().any(|v| v.view == view && v.status == Status::Drawn) {
        return Ok(None);
    }
    let centre = views_on(s, &d, sheet)?.into_iter().find(|(id, ..)| *id == view).map(|(.., centre)| centre);
    let (Some(centre), Some(entry)) = (centre, s.drawing_scenes.views.get(&view)) else { return Ok(None) };
    let Some(frame) = entry.drawn.frame else { return Ok(None) };
    // Past a detail's region the flat goes on, but the view draws none of it. A drawing that is
    // updated on request can have a region changed since, so this is the one the view was drawn with.
    let window = entry.view.detail.map(|region| crate::drawing_view::detail_window(&region, &frame));
    if window.is_some_and(|window| !window.contains(point_mm - centre)) {
        return Ok(None);
    }
    let clip = window.map(|window| detail_window::moved(detail_window::to_clip(window), centre));
    let state = s.model.state();
    let Some(sheet_metal) = state.surface_sheets.iter().find(|x| x.body == body).filter(|x| x.flat_matches_body().is_ok()) else { return Ok(None) };
    let flat = FlatFeatures::of(sheet_metal);
    // Each place as the view draws it: its flat point taken through the view's turned basis, as the
    // flat's lines are drawn, then moved as the sheet draws it.
    let on_paper = |p: Vec2| frame.to_paper(p.extend(0.0)) + centre;
    let paper = |shape: FlatShape| match shape {
        FlatShape::Line([a, b]) => Seg2::Line { a: on_paper(a), b: on_paper(b) },
        FlatShape::Circle(c, r) => Seg2::Arc { center: on_paper(c), radius: r * frame.paper_map().scale(), start: 0.0, sweep: std::f64::consts::TAU },
        FlatShape::Point(p) => Seg2::Line { a: on_paper(p), b: on_paper(p) },
    };
    let kinds = [FlatKind::Edge, FlatKind::Bend, FlatKind::Hole];
    let near = flat.places(&kinds).into_iter().map(|(place, shape)| {
        let path = paper(shape);
        let distance_mm = match path {
            Seg2::Arc { center, radius, .. } => (center.dist(point_mm) - radius).abs(),
            _ => path.distance_to(point_mm),
        };
        (distance_mm, place, path)
    });
    let mut found: Option<(f64, FlatRef, Vec<Seg2>, Seg2)> = None;
    // What a region shows of a place is no nearer than all of it, so only those near enough are cut.
    for (distance_mm, place, whole) in near.filter(|(distance, ..)| *distance <= band_mm) {
        let shown = match &clip {
            Some(clip) => shown_in(&whole, clip, point_mm, band_mm)?,
            None => Some((distance_mm, vec![whole])),
        };
        if let Some((distance_mm, path)) = shown
            && found.as_ref().is_none_or(|(nearest, ..)| distance_mm < *nearest)
        {
            found = Some((distance_mm, place, path, whole));
        }
    }
    let turn = crate::drawing_dimension_paper::Turn::of(entry.view.rotation);
    Ok(found.map(|(distance_mm, place, path, whole)| FlatHit { view, body, place, distance_mm, path, whole, turn }))
}

/// The pieces of `whole` that a detail's region `clip` shows, cut as the view's own lines are, and how
/// far `point_mm` is from the nearest of them. None when that is more than `band_mm`, or there are none.
fn shown_in(whole: &Seg2, clip: &solidcraft_geom::paper::Clip, point_mm: Vec2, band_mm: f64) -> Result<Option<(f64, Vec<Seg2>)>> {
    let closed = matches!(whole, Seg2::Arc { .. });
    let stroke = Item::Stroke { path: vec![*whole], closed, width_mm: LineKind::Thin.width_mm(LineGroup::default()), pattern: None };
    let group = Group { object: 0, kind: ObjectKind::View, items: vec![stroke] };
    let cut = solidcraft_geom::paper::clip::clipped(&group, clip).map_err(|e| bad(CMD, format!("its region can't be cut: {e}")))?;
    let Some((_, distance_mm)) = nearest_stroke(&cut.items, point_mm, band_mm) else { return Ok(None) };
    let pieces = cut.items.into_iter().filter_map(|item| match item {
        Item::Stroke { path, .. } => Some(path),
        _ => None,
    });
    Ok(Some((distance_mm, pieces.flatten().collect())))
}

/// The id of the sheet `named` names in `drawing` (its id or its one name), refused as `cmd`: the
/// sheet a command asks to draw.
pub fn sheet_id(drawing: &Drawing, named: &str, cmd: &str) -> Result<u64> {
    let at = drawing.sheet_index(named).map_err(|e| bad(cmd, e.to_string()))?;
    drawing.sheets.get(at).map(|sheet| sheet.id).ok_or_else(|| bad(cmd, format!("no sheet `{named}`")))
}

/// View `id` of `d`'s box and lines as its sheet draws them ([`built_sheet`]), centred on the view, as
/// the page last drew them while it would draw them so now ([`Cache::fresh`]), or else drawn now; and
/// the boxes of the other views on its sheet from its centre ([`neighbours`]), as the page last drew
/// them ([`last_box`]). What a dimension laid
/// out alone keeps clear of, as on its sheet ([`ViewShape`]). None when it can't be read.
pub(crate) fn view_shape_now(s: &Session, d: &Drawing, id: u64) -> Option<ShapeNow> {
    let (boundary, lines, centre_strokes) = drawn_now(s, d, id)?;
    let sheet = d.view(id)?.sheet;
    let boxes: Vec<(u64, Vec2, Option<Aabb2>)> = resolved_on(d, sheet)
        .ok()?
        .into_iter()
        .map(|(other, _, centre)| (other, centre, if other == id { boundary } else { last_box(s, d, other) }))
        .collect();
    Some(ShapeNow { boundary, lines, neighbours: neighbours(d, id, &boxes), centre_strokes })
}

/// View `id` of `d`'s box as the page last drew it, whether or not it would draw it so now: another
/// view's, for a dimension laid out alone to keep off ([`neighbours`]). Not drawn here: drawing every
/// view of a sheet for one dimension costs as much as the sheet. None when the page hasn't drawn it; the
/// sheet lays the dimension out again among the boxes it draws. On a preview's copy ([`preview_cache`]),
/// which the sheet doesn't lay out again, the box the page drew if it would draw it so now, else the view
/// drawn now ([`drawn_now`] tells the two apart): as the sheet will draw it.
fn last_box(s: &Session, d: &Drawing, id: u64) -> Option<Aabb2> {
    let cache = &s.drawing_scenes;
    if cache.drawing == Some(d.id) {
        return cache.views.get(&id).and_then(|entry| entry.drawn.boundary);
    }
    if cache.preview_of != Some(d.id) {
        return None;
    }
    drawn_now(s, d, id).and_then(|(boundary, ..)| boundary)
}

/// The cache for a preview's copy of `s` ([`Session::scratch_for_preview`]): the open drawing's views as
/// its page last drew them, from its cache whether active or parked, those it would draw so now. What
/// [`drawn_now`] reads there. A tool asks for its preview at every step of the pointer, and drawing a view
/// of a large assembly takes seconds (#32755). The lines are shared, not copied; the pictures' pixels stay
/// behind, as a preview shows none.
pub(crate) fn preview_cache(s: &Session) -> Cache {
    let Some(open) = s.open_drawing else { return Cache::default() };
    let all = &s.drawing_scenes;
    let source = if all.drawing == Some(open) { Some(all) } else { all.parked.get(&open).map(Box::as_ref) };
    let state = s.pending_moves.is_empty().then(|| s.world_state().ok()).flatten();
    let views = match (source, s.drawing("drawing.dimension.preview"), state) {
        (Some(source), Ok(d), Some(state)) => {
            // One for every view: it works out once whether the design is in the configuration views name.
            let sessions = ViewSessions::new(s);
            let current = |id: u64, entry: &Entry| {
                let Ok(view) = d.resolve_view(id) else { return false };
                let view = DrawnView::of(s, d, view);
                !entry.retold && source.fresh(id, &state, &view) && sessions.choice(&view).is_placed()
            };
            source.views.iter().filter(|(id, entry)| current(**id, entry)).map(|(id, entry)| (*id, entry.without_pixels())).collect()
        }
        _ => BTreeMap::new(),
    };
    Cache { preview_of: Some(open), views, ..Cache::default() }
}

/// View `id` of `d`, drawing as `view` now, as the page last drew it, if it would draw it so now: from the
/// page of `d` in `s`, or the views of it a preview's copy holds ([`preview_cache`]). None with a move
/// pending, as the page's lines are of the design as it places its parts.
fn current_entry<'a>(s: &'a Session, d: &Drawing, id: u64, view: &DrawnView) -> Option<&'a Entry> {
    let cache = &s.drawing_scenes;
    if !s.pending_moves.is_empty() || ![cache.drawing, cache.preview_of].contains(&Some(d.id)) {
        return None;
    }
    let entry = cache.views.get(&id).filter(|entry| !entry.retold)?;
    let state = s.world_state().ok()?;
    (cache.fresh(id, &state, view) && ViewSessions::new(s).choice(view).is_placed()).then_some(entry)
}

/// The frame the page drew view `id` of `d` through, and the middle of what it drew
/// ([`crate::drawing_view::ViewOnSheet::middle`]), if it would draw it through the same one now: what
/// [`crate::drawing_view::view_on_sheet`] works out by measuring every body the view shows.
pub(crate) fn page_frame(s: &Session, d: &Drawing, id: u64, view: &ResolvedView) -> Option<(ViewFrame, Vec2)> {
    let drawn = &current_entry(s, d, id, &DrawnView::of(s, d, view.clone()))?.drawn;
    Some((drawn.frame?, drawn.middle))
}

/// View `id` of `d`'s box, lines and centre-mark strokes as [`view_shape_now`] reads them.
fn drawn_now(s: &Session, d: &Drawing, id: u64) -> Option<(Option<Aabb2>, Option<Arc<Group>>, Vec<(Vec2, Vec2)>)> {
    let view = DrawnView::of(s, d, d.resolve_view(id).ok()?);
    if let Some(entry) = current_entry(s, d, id, &view) {
        return Some((entry.drawn.boundary, entry.drawn.group.clone(), centre_strokes_for_view(s, d, id, entry)));
    }
    #[cfg(test)]
    VIEWS_DRAWN_ALONE.set(VIEWS_DRAWN_ALONE.get() + 1);
    let copy = (!s.pending_moves.is_empty()).then(|| designed(s));
    let s = copy.as_ref().unwrap_or(s);
    let mut sessions = ViewSessions::new(s);
    let choice = sessions.choice(&view);
    // With its overlays, as the sheet draws it (#13048): their reach is part of its box.
    let own = sessions.drawing(&choice).and_then(|(from, _)| crate::drawing_view::shown(from));
    let overlays = match &own {
        Ok(set) => crate::drawing_view::overlays(&mut sessions, &view, &set.of_view(&view)),
        Err(_) => Vec::new(),
    };
    let overlays = with_sessions(&sessions, overlays);
    let drawn = match sessions.made(&choice) {
        Some(Ok((from, failing))) => draw(from, failing, &own, &overlays, &PreparedBodies::default(), None, id, &view),
        _ => draw(s, &[], &own, &[], &PreparedBodies::default(), None, id, &view),
    };
    let centre_strokes = drawn.frame.map_or_else(Vec::new, |frame| {
        let frames = BTreeMap::from([(id, (frame, Vec2::ZERO))]);
        let marks = marks::centre_groups(s, d, &frames, Some(&own));
        marks::centre_strokes(&marks)
    });
    Some((drawn.boundary, drawn.group, centre_strokes))
}

#[cfg(test)]
thread_local! {
    /// How many views [`drawn_now`] drew on this thread rather than reading them off the page (tests).
    pub(crate) static VIEWS_DRAWN_ALONE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A view's box, lines, centre-mark strokes and its neighbours' boxes read by [`view_shape_now`].
pub(crate) struct ShapeNow {
    boundary: Option<Aabb2>,
    lines: Option<Arc<Group>>,
    neighbours: Vec<Aabb2>,
    centre_strokes: Vec<(Vec2, Vec2)>,
}

impl ShapeNow {
    /// What a dimension on the view keeps clear of; nothing when there is none.
    pub(crate) fn shape(this: Option<&ShapeNow>) -> ViewShape<'_> {
        this.map_or_else(ViewShape::default, |now| ViewShape {
            boundary: now.boundary,
            lines: now.lines.as_deref(),
            neighbours: &now.neighbours,
            centre_strokes: &now.centre_strokes,
        })
    }
}

/// The boxes of the views of `boxes` (each its id, its centre on the sheet and its box from there, or
/// none) other than `view` and on its sheet of `d`, on paper from `view`'s centre, in `boxes`' order,
/// and then what lies outside its sheet's drawing space ([`off_room`]): what an ordinate set on `view`
/// keeps off ([`ViewShape::neighbours`]), as Check Drawing compares views. None when `view` isn't among
/// them.
fn neighbours(d: &Drawing, view: u64, boxes: &[(u64, Vec2, Option<Aabb2>)]) -> Vec<Aabb2> {
    let Some(&(_, centre, _)) = boxes.iter().find(|(id, ..)| *id == view) else { return Vec::new() };
    let sheet = d.view(view).map(|v| v.sheet);
    let others = boxes.iter().filter(|(id, ..)| *id != view && d.view(*id).map(|v| v.sheet) == sheet);
    let mut out: Vec<Aabb2> = others
        .filter_map(|(_, at, b)| b.filter(|b| !b.is_empty()).map(|b| Aabb2 { min: b.min + (*at - centre), max: b.max + (*at - centre) }))
        .collect();
    out.extend(sheet.and_then(|sheet| off_room(d, sheet, centre)).into_iter().flatten());
    out
}

/// How far past the drawing space's border [`off_room`]'s boxes reach: further than any sheet.
const PAST_PAPER_MM: f64 = 1e5;

/// Four boxes round sheet `sheet`'s drawing space and its title block, on paper from `centre`: off them,
/// a thing lies inside the border and clear of the title block, where ISO 5457 and ASME Y14.1 keep the
/// drawing and where a view is held ([`crate::drawing_view::Room`]). On a sheet with no border the space
/// is the paper. None when the sheet or its room can't be read.
fn off_room(d: &Drawing, sheet: u64, centre: Vec2) -> Option<Vec<Aabb2>> {
    let room = crate::drawing_view::Room::on(crate::drawing_view::paper(d, sheet, "drawing.scene").ok()?.as_ref(), "drawing.scene").ok()?;
    let (lo, hi, far) = (room.space.min - centre, room.space.max - centre, PAST_PAPER_MM);
    let mut out = vec![
        Aabb2 { min: Vec2::new(lo.x - far, lo.y - far), max: Vec2::new(lo.x, hi.y + far) },
        Aabb2 { min: Vec2::new(hi.x, lo.y - far), max: Vec2::new(hi.x + far, hi.y + far) },
        Aabb2 { min: Vec2::new(lo.x, lo.y - far), max: Vec2::new(hi.x, lo.y) },
        Aabb2 { min: Vec2::new(lo.x, hi.y), max: Vec2::new(hi.x, hi.y + far) },
    ];
    out.extend(room.block.map(|block| Aabb2 { min: block.min - centre, max: block.max - centre }));
    Some(out)
}

/// [`neighbours`] of each of the views of `boxes`, by id.
fn all_neighbours(d: &Drawing, boxes: &[(u64, Vec2, Option<Aabb2>)]) -> BTreeMap<u64, Vec<Aabb2>> {
    boxes.iter().map(|(id, ..)| (*id, neighbours(d, *id, boxes))).collect()
}

/// The last drawn boundary relative to the view centre, when available for a thumbnail.
pub fn cached_view_boundary(s: &Session, drawing: u64, view: u64) -> Option<Aabb2> {
    let cache = &s.drawing_scenes;
    if cache.drawing != Some(drawing) {
        return None;
    }
    cache.views.get(&view)?.drawn.boundary
}

struct BreakFrame {
    centre: Vec2,
    frame: ViewFrame,
    bounds: Aabb2,
    map: Option<solidcraft_geom::drawing_break::BreakMap>,
}

/// Read the coordinate frame already used to paint a base view, without reprojecting its model.
fn break_frame(s: &Session, drawing: u64, sheet: u64, id: u64) -> Option<BreakFrame> {
    let d = s.drawing(CMD).ok()?;
    let view = d.view(id)?;
    let cache = &s.drawing_scenes;
    if d.id != drawing || cache.drawing != Some(drawing) || view.sheet != sheet || !matches!(view.kind, ViewKind::Base { .. }) {
        return None;
    }
    let found = cache.views.get(&id)?;
    if found.drawn.status != Status::Drawn || found.view.breaks != view.breaks || view.rotation != 0.0 {
        return None;
    }
    let frame = found.drawn.frame?;
    Some(BreakFrame { centre: d.view_centre(id).ok()?, frame, bounds: found.drawn.plane_box?, map: view.break_map(frame.scale()).ok()? })
}

/// Original plane coordinate of a break line picked on this sheet. A gap has no pick.
pub fn break_pick(s: &Session, drawing: u64, sheet: u64, view: u64, point_mm: Vec2, angle_rad: f64) -> Option<f64> {
    let BreakFrame { centre, frame, map, .. } = break_frame(s, drawing, sheet, view)?;
    let point = solidcraft_feature_drawing::view_break::model_point(&frame, map.as_ref(), point_mm - centre).ok()??;
    let coordinate = solidcraft_feature_drawing::view_break::cut_coordinate(angle_rad, point);
    coordinate.is_finite().then_some(coordinate)
}

/// Displayed portions of a pending cut line, clipped to its original view and existing breaks.
pub fn break_marker(s: &Session, drawing: u64, sheet: u64, view: u64, angle_rad: f64, coordinate: f64) -> Vec<[Vec2; 2]> {
    let Some(BreakFrame { centre, frame, bounds, map }) = break_frame(s, drawing, sheet, view) else { return Vec::new() };
    solidcraft_feature_drawing::view_break::marker(&frame, map.as_ref(), bounds, angle_rad, coordinate)
        .unwrap_or_default()
        .into_iter()
        .map(|[a, b]| [a + centre, b + centre])
        .collect()
}

/// Sheet `sheet` of `drawing`, one of `s`'s design's drawings, drawn at once: its border, then each
/// of its views by id. A view with nothing to measure, or one that can't be drawn, is left out and
/// says why; the sheet is refused only when it can't be drawn at all. This writes nothing to the
/// provider cache: [`as_shown`] records an automatic drawing's views ([`record_built`]).
pub fn build(s: &Session, drawing: &Drawing, sheet: u64) -> Result<SheetScene> {
    let mut prepared = None;
    let mut sections = SectionCaches::default();
    Ok(built_sheet(s, drawing, sheet, false, &mut prepared, &mut sections)?.scene)
}

/// One view [`build`] drew, in the shape [`finish_view`] keeps it.
struct RecordedView {
    id: u64,
    view: DrawnView,
    drawn: Drawn,
    shows: Option<Arc<SourceKey>>,
    /// Its centre annotations, in view-local paper coordinates.
    marks: Vec<Mark>,
    /// The dimensions and notes read through its frame, with their lines.
    records: Vec<Annotation>,
    lines: Vec<DrawnDimension>,
}

/// A sheet scene, with what it drew for [`record_built`]: the views that drew and fit it. Nothing to
/// record when pending moves made it draw a copy of the design, as that copy's world state is not the
/// one [`standing`] compares.
struct BuiltSheet {
    scene: SheetScene,
    recorded: Vec<RecordedView>,
}

/// [`build`]'s sheet. With `kept`, a view the provider cache holds as it draws now, from the model
/// as it is, is taken as it was last drawn instead of being drawn again: a command that reads a
/// sheet the window has drawn projects nothing (#25781). The lines are the ones drawing it again
/// would give, as a view's job draws as [`build`] does. A view whose reason was replaced since it
/// was drawn is drawn again, so the read says all that drawing it says.
fn built_sheet(
    s: &Session,
    drawing: &Drawing,
    sheet: u64,
    kept: bool,
    lent_prepared: &mut Option<Arc<PreparedBodies>>,
    lent_sections: &mut SectionCaches,
) -> Result<BuiltSheet> {
    let resolved = resolve_paper(drawing, sheet)?;
    let record = resolved.as_ref();
    let on = views_on(s, drawing, sheet)?;
    // The views kept are of the design as it places its parts, with no move pending.
    let cache = Some(&s.drawing_scenes).filter(|cache| kept && s.pending_moves.is_empty() && cache.drawing == Some(drawing.id));
    let standing = cache.and_then(|_| s.world_state().ok());
    let last_drawn = |id: u64, view: &DrawnView, choice: &Choice| {
        let (cache, state) = (cache?, standing.as_ref()?);
        let entry = cache.views.get(&id).filter(|entry| !entry.retold)?;
        (choice.is_placed() && cache.fresh(id, state, view)).then(|| (entry.drawn.clone(), entry.shows.clone()))
    };
    // Where the design places its parts, as the provider draws them.
    let from_copy = !s.pending_moves.is_empty();
    let copy = from_copy.then(|| designed(s));
    let s = copy.as_ref().unwrap_or(s);
    // Worked out once for the sheet for each state of the assembly its views draw (#13048): every
    // view of that state draws from the same one, and lends the next the bodies it prepared for exact
    // lines (#13218). Each view's lines are placed as they are drawn, so at most one view's are held
    // beside the scene. For placed views, borrow and return the drawing's `PreparedBodies` so a
    // later scale or style edit reuses prepared bodies and scale-independent HLR drawings.
    let mut sessions = ViewSessions::new(s);
    let mut shown: BTreeMap<Choice, std::result::Result<ShownSet, Unmeasured>> = BTreeMap::new();
    let mut other_prepared: BTreeMap<Choice, PreparedBodies> = BTreeMap::new();
    // What each view drew its lines from, kept as it is drawn (the lines themselves aren't): the
    // state of the assembly it draws, and its bodies.
    let mut owners = Vec::new();
    let mut drawn = Vec::with_capacity(on.len());
    for (id, view, centre) in &on {
        let choice = sessions.choice(view);
        let own = shown.entry(choice.clone()).or_insert_with(|| sessions.drawing(&choice).and_then(|(from, _)| crate::drawing_view::shown(from)));
        let (lines, shows) = match last_drawn(*id, view, &choice) {
            Some(kept) => kept,
            None => {
                let overlays = match &*own {
                    Ok(set) => crate::drawing_view::overlays(&mut sessions, view, &set.of_view(view)),
                    Err(_) => Vec::new(),
                };
                // Every session is made now, so the view's and its overlays' are held together.
                let overlays = with_sessions(&sessions, overlays);
                let lines = match sessions.made(&choice) {
                    Some(Ok((from, failing))) => {
                        #[cfg(test)]
                        built_views::count();
                        let use_placed = choice.is_placed() && !from_copy;
                        if use_placed {
                            if let Some(cut) = &view.cut {
                                let scratch = PreparedBodies::default();
                                if kept {
                                    let mut section = lent_sections.take(*id, cut);
                                    let drawn = draw(from, failing, own, &overlays, &scratch, Some(&mut section), *id, view);
                                    lent_sections.keep(*id, section);
                                    drawn
                                } else {
                                    draw(from, failing, own, &overlays, &scratch, None, *id, view)
                                }
                            } else {
                                let placed_prepared = lent_prepared.get_or_insert_with(Arc::default);
                                draw(from, failing, own, &overlays, placed_prepared, None, *id, view)
                            }
                        } else {
                            draw(from, failing, own, &overlays, other_prepared.entry(choice.clone()).or_default(), None, *id, view)
                        }
                    }
                    _ => draw(s, &[], own, &[], &PreparedBodies::default(), None, *id, view),
                };
                // Drawing can discover a tessellation failure that invalidates the source key.
                let shows = SourceKey::of(own, overlays.iter().map(|overlay| overlay.as_ref().map(|(_, set)| set).map_err(|why| *why)));
                (lines, shows)
            }
        };
        owners.extend(lines.owners.clone().map(|of| (*id, choice, of)));
        drawn.push((*id, *centre, lines, shows));
    }
    let lettering = Lettering::of(s, drawing);
    let (text, _) = block_text(record, &lettering, (drawing.dates, drawing.prints_as_saved), &cell_texts(s, drawing, sheet), true)?;
    let (texts, _) = sheet_texts(s, drawing, sheet, &lettering, true);
    let (labels, _) = view_labels(drawing, drawing.views.iter().map(|v| &**v).filter(|v| labels_on(drawing, v, sheet)), &lettering, true);
    let tables = sheet_tables(s, drawing, record, &lettering, true);
    let (images, logos) = (crate::drawing_pictures::groups(drawing, sheet), crate::drawing_pictures::logo_items(drawing, sheet));
    let mut assembly = assemble(
        record,
        drawing.projection,
        projection_symbol_line_group(record, drawing.line_group),
        &text,
        &images,
        &logos,
        drawn.iter().map(|(id, centre, lines, _)| (*id, *centre, lines)),
    )?;
    // After the views, as they need the views' frames: one read for the sheet's dimensions, each on
    // the session its view drew from.
    let frames: BTreeMap<u64, ViewFrame> = assembly.placed.iter().map(|(view, (frame, _))| (*view, *frame)).collect();
    let wanted = dimensions_on(drawing, on.iter().map(|(id, ..)| *id));
    let group = |view: u64| on.binary_search_by_key(&view, |(id, ..)| *id).ok().and_then(|at| on.get(at)).map(|(_, v, _)| v.pens());
    let boxes: Vec<_> = drawn.iter().map(|(id, centre, lines, _)| (*id, *centre, lines.boundary)).collect();
    let near = all_neighbours(drawing, &boxes);
    // Construct centre annotations in view-local paper coordinates before dimensions, so linear
    // dimensions anchored to a hole or circle centre can start their extension lines past the end
    // of the centre mark or centreline. GD&T frames still follow dimensions (`datum_lines`).
    let mark_frames: BTreeMap<u64, (ViewFrame, Vec2)> = assembly.placed.iter().map(|(id, (frame, _))| (*id, (*frame, Vec2::ZERO))).collect();
    let centre_marks = marks::centre_groups(s, drawing, &mark_frames, shown.get(&Choice::default()));
    let mut strokes_by_view: BTreeMap<u64, Vec<(Vec2, Vec2)>> = BTreeMap::new();
    for mark in &centre_marks {
        let s = marks::centre_strokes(std::slice::from_ref(mark));
        if !s.is_empty() {
            strokes_by_view.entry(mark.view).or_default().extend(s);
        }
    }
    let shape = |view: u64| {
        let neighbours = near.get(&view).map_or(&[][..], Vec::as_slice);
        let centre_strokes = strokes_by_view.get(&view).map_or(&[][..], Vec::as_slice);
        drawn.iter().find(|(id, ..)| *id == view).map_or_else(ViewShape::default, |(_, _, lines, _)| lines.shape(neighbours, centre_strokes))
    };
    let dimensions = draw_dimensions(s, Some(&mut sessions), drawing, &wanted, |view| Some((*frames.get(&view)?, group(view)?)), shape, true);
    assembly.centre_style = drawing.centre_style();
    assembly.add_dimensions(dimensions.iter());
    let datum_lines = dimension_lines(dimensions.iter());
    // Kept for recording through a view the sheet placed only: another's were read without a frame.
    let mut read: BTreeMap<u64, (Vec<Annotation>, Vec<DrawnDimension>)> = BTreeMap::new();
    for (record, lines) in wanted.into_iter().zip(dimensions).filter(|(record, _)| frames.contains_key(&record.view())) {
        let slot = read.entry(record.view()).or_default();
        slot.0.push(record);
        slot.1.push(lines);
    }
    let mut marks = gdt::groups(s, drawing, &mark_frames, &datum_lines);
    marks.extend(centre_marks);
    marks.extend(manual_weld::groups(s, drawing, &mark_frames, true));
    for state in &assembly.states {
        if !assembly.placed.contains_key(&state.view) {
            marks.extend(marks::unframed(drawing, state.view, &state.status));
        }
    }
    marks.sort_by_key(|mark| (matches!(mark.kind, ObjectKind::CentreLine), mark.object));
    let local_marks = marks.clone();
    for mark in &mut marks {
        if let (Some(group), Some((_, centre))) = (&mark.group, assembly.placed.get(&mark.view)) {
            mark.group = Some(moved(group, *centre));
        }
    }
    assembly.add_text_obstacles(s, drawing, &marks, &texts, &labels);
    assembly.add_centre_annotations(marks);
    assembly.add_labels(&labels);
    // Tables paint in their own band, under the sheet's own notes, so a note placed on one stays readable.
    let tables = assembly.add_tables(&tables);
    assembly.add_sheet_texts(&texts);
    let records = sketches_on(drawing, sheet);
    let sketched = records.iter().map(|record| (record.id, draw_sketch(s, drawing, record)));
    let fills = fills_on(drawing, sheet);
    let mut regions = BTreeMap::new();
    for record in &fills {
        regions.entry(record.sketch).or_insert_with(|| drawing.resolve_sheet_fill_regions(&s.doc, record.sketch).map_err(|e| e.to_string()));
    }
    let filled = fills.iter().map(|record| (record.id, draw_fill(drawing, record, regions.get(&record.sketch))));
    assembly.add_fills(filled);
    assembly.add_sketches(sketched, |view| view_turn(drawing, view));
    assembly.add_symbols(&symbols_on(drawing, sheet), &texts);
    let fills = std::mem::take(&mut assembly.fills);
    let sketches = std::mem::take(&mut assembly.sketches);
    let tags = std::mem::take(&mut assembly.tags);
    let annotation_failures = std::mem::take(&mut assembly.annotation_failures);
    let cuts = assembly.take_cuts();
    let auto_marks = std::mem::take(&mut assembly.auto_marks);
    let centres = std::mem::take(&mut assembly.centres);
    let mark_middles = std::mem::take(&mut assembly.mark_middles);
    let (scene, views, objects, dimensions, notes, balloons) = assembly.finish()?;
    // Drawn at once, so nothing is as it last was.
    let out_of_date = Vec::new();
    // Each drawn view's bodies with the world state of the session it drew from: a view that draws its
    // parts apart has its copy's, as the sheet shows them.
    let state_of = |choice: &Choice| Some(shown.get(choice)?.as_ref().ok()?.state.clone());
    let owned = owners.into_iter().filter(|(id, ..)| in_scene(&views, *id)).filter_map(|(_, choice, of)| Some((state_of(&choice)?, of))).collect();
    // Only a view that drew and fit the scene is as it says: one the sheet left out is not current.
    let recorded = if from_copy {
        Vec::new()
    } else {
        let drawn_ids: BTreeSet<u64> = views.iter().filter(|view| view.status == Status::Drawn).map(|view| view.view).collect();
        let resolved: BTreeMap<u64, DrawnView> = on.iter().map(|(id, view, _)| (*id, view.clone())).collect();
        drawn
            .into_iter()
            .filter(|(id, ..)| drawn_ids.contains(id))
            .filter_map(|(id, _, lines, shows)| {
                let (records, dims) = read.remove(&id).unwrap_or_default();
                let marks = local_marks.iter().filter(|mark| mark.view == id).cloned().collect();
                Some(RecordedView { id, view: resolved.get(&id)?.clone(), drawn: lines, shows, marks, records, lines: dims })
            })
            .collect()
    };
    let scene = SheetScene {
        scene,
        views,
        objects,
        dimensions,
        notes,
        balloons,
        tables,
        tags,
        annotation_failures,
        auto_marks,
        centres,
        mark_middles,
        out_of_date,
        cuts,
        drawn: owned,
        sketches,
        fills,
    };
    Ok(BuiltSheet { scene, recorded })
}

/// Counts the views [`built_sheet`] draws on this thread, for tests of what it takes from the cache.
#[cfg(test)]
pub(crate) mod built_views {
    use std::cell::Cell;

    thread_local! {
        static DRAWN: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn count() {
        DRAWN.with(|drawn| drawn.set(drawn.get() + 1));
    }

    /// The views drawn since the last ask.
    pub(crate) fn take() -> usize {
        DRAWN.with(|drawn| drawn.replace(0))
    }
}

/// Keeps what an automatic [`build`] drew in the cache [`standing`] reads, as [`finish_view`] keeps a
/// view a job drew: its lines, what they show, its centre annotations, and its dimensions and notes.
/// `drawing.status` stays a read: the views really were drawn from this model, and the sheet page
/// shows them later without drawing them again. A view the cache already holds as it draws now is left
/// as it is, so its pictures stay current.
fn record_built(s: &mut Session, d: &Drawing, recorded: Vec<RecordedView>) {
    // [`standing`] compares this Arc: without one a kept entry could not be fresh.
    let Ok(state) = s.world_state() else { return };
    if recorded.is_empty() {
        return;
    }
    catch_up(s, d, recorded.iter().map(|view| view.id), &state);
    let (lettering, revision) = (Lettering::of(s, d), s.revision);
    let cache = &mut s.drawing_scenes;
    for RecordedView { id, view, drawn, shows, marks, records, lines } in recorded {
        let centre_key = ViewCentreKey::of(d, id);
        if !cache.fresh(id, &state, &view) {
            cache.serial = cache.serial.wrapping_add(1);
            let serial = cache.serial;
            let pixels = cache.views.remove(&id).map(|e| e.pixels).unwrap_or_default();
            cache.views.insert(id, Entry { state: state.clone(), shows, view, drawn, marks, centre_key, serial, pixels, retold: false });
        } else if let Some(entry) = cache.views.get_mut(&id)
            && entry.centre_key != centre_key
        {
            entry.marks = marks;
            entry.centre_key = centre_key;
        }
        let Some(view_serial) = cache.views.get(&id).map(|e| e.serial) else { continue };
        cache.serial = cache.serial.wrapping_add(1);
        cache.keep_dimensions(records, lines, &state, view_serial, &lettering, revision, d);
    }
    cache.keep_within(SHEET_KEPT_BYTES);
}

/// Sheet `sheet` of `d`, the drawing open, as a command reads it: drawn at once ([`build`]), or for a
/// deferred drawing, what its last [`update`] allows, with what that leaves behind listed.
pub fn as_shown(s: &mut Session, d: &Drawing, sheet: u64) -> Result<SheetScene> {
    if d.updates == Updates::Automatic {
        // The cache is brought to the model as it is first, so a view that still shows the same
        // is read from it and not drawn again.
        if let (Ok(on), Ok(state)) = (views_on(s, d, sheet), s.world_state()) {
            catch_up(s, d, on.iter().map(|(id, ..)| *id), &state);
        }
        // Borrow the drawing's prepared bodies and scale-independent HLR drawings (and per-section
        // cut caches) so scale or style edits reuse them instead of re-preparing and re-projecting.
        let reuse = s.pending_moves.is_empty() && s.drawing_scenes.drawing == Some(d.id);
        let mut lent_prepared = s.world_state().ok().filter(|_| reuse).map(|state| s.drawing_scenes.lend_prepared(&state));
        let mut lent_sections = if reuse { std::mem::take(&mut s.drawing_scenes.section_prepared) } else { SectionCaches::default() };
        let result = built_sheet(s, d, sheet, true, &mut lent_prepared, &mut lent_sections);
        if reuse {
            drop(lent_prepared);
            s.drawing_scenes.rest_prepared();
            lent_sections.prune(d);
            s.drawing_scenes.section_prepared = lent_sections;
            s.drawing_scenes.keep_within(SHEET_KEPT_BYTES);
        }
        let built = result?;
        record_built(s, d, built.recorded);
        return Ok(built.scene);
    }
    // A file or a reply leaves out no text: here a font to fall back to is waited for.
    extract_waiting(s, sheet, true)?;
    settle(s, d);
    let shown = extract_waiting(s, sheet, true)?;
    // A held view's dimensions, notes and balloons are out of date with it: listed after the views,
    // never read again here against its old lines. `stale_dimensions`, `stale_notes` and
    // `stale_balloons` hold those of the views up to date, each list one kind, as do the sheet's
    // `stale_sketches` and `stale_fills`.
    let of = |listed: Vec<u64>, kind: ObjectKind| listed.into_iter().map(move |id| (id, kind));
    let notes_and_balloons = of(shown.stale_notes, ObjectKind::Note).chain(of(shown.stale_balloons, ObjectKind::Balloon));
    let up_to_date = of(shown.stale_dimensions, ObjectKind::Dimension).chain(notes_and_balloons);
    let annotations = out_of_date_annotations(d, &shown.stale, up_to_date);
    let on_the_sheet = of(shown.stale_sketches, ObjectKind::Sketch).chain(of(shown.stale_fills, ObjectKind::Fill));
    let out_of_date = shown.stale.iter().map(|&view| (view, ObjectKind::View)).chain(annotations).chain(on_the_sheet).collect();
    let (scene, objects) = (Arc::unwrap_or_clone(shown.scene), shown.objects.to_vec());
    // Each view in the scene as it was last drawn, from the world state it was drawn from.
    let entries = &s.drawing_scenes.views;
    let drawn_from = |view: &ViewState| entries.get(&view.view).and_then(|entry| Some((entry.state.clone(), entry.drawn.owners.clone()?)));
    let drawn = shown.views.iter().filter(|view| view.status == Status::Drawn).filter_map(drawn_from).collect();
    let (dimensions, notes, balloons, tables) = (shown.dimensions, shown.notes, shown.balloons, shown.tables);
    Ok(SheetScene {
        scene,
        views: shown.views,
        objects,
        dimensions,
        notes,
        balloons,
        tables,
        tags: shown.tags,
        annotation_failures: shown.annotation_failures,
        auto_marks: shown.auto_marks.to_vec(),
        centres: shown.centres,
        mark_middles: shown.mark_middles,
        out_of_date,
        cuts: shown.cuts.to_vec(),
        drawn,
        sketches: shown.sketches,
        fills: shown.fills,
    })
}

/// Draws what is waiting on the sheet last extracted, as the sheet page would: each view once, then
/// each view's dimensions once, so a script reads what the page shows.
pub(crate) fn settle(s: &mut Session, d: &Drawing) {
    for _ in 0..=d.views.len().saturating_mul(2).saturating_add(d.sketches.len()).saturating_add(d.fills.len()) {
        if !step(s) {
            break;
        }
    }
}

/// Lets the drawing open draw from the model as it is now, until that moves on: then a deferred
/// drawing holds again. [`step`] does the drawing, on whichever sheet is shown.
pub(crate) fn update(s: &mut Session) {
    s.drawing_scenes.updated = s.world_state().ok();
}

/// A number that changes each time a view of the drawing open is drawn again, or its dimensions are
/// read again: what was picked on the sheet before it changed may no longer be what it shows.
pub fn drawn_serial(s: &Session) -> u64 {
    s.drawing_scenes.serial
}

/// Keeps in `s` the views `read` drew, a [`Session::scratch_as_shown`] copy of it that has since
/// read the drawing open (`drawing.check`): the next read of an unchanged view draws nothing.
/// Nothing when `s` has moved on from what the copy was made of.
pub(crate) fn take_read(s: &mut Session, read: Session) {
    if read.open_drawing != s.open_drawing || read.revision != s.revision {
        return;
    }
    forget_closed(s);
    let (Ok(d), Ok(state)) = (s.drawing(CMD).cloned(), s.world_state()) else { return };
    catch_up(s, &d, read.drawing_scenes.views.keys().copied(), &state);
    s.drawing_scenes.take_views(read.drawing_scenes, &state);
}

/// `d`, the drawing open, is deferred and the model has moved on from its last [`update`].
pub(crate) fn held(s: &Session, d: &Drawing) -> bool {
    s.world_state().is_ok_and(|state| s.drawing_scenes.holds(d, &state))
}

#[derive(Clone, Debug)]
struct DrawnSketch {
    group: Option<Group>,
    status: SketchStatus,
    /// The view it is drawn through: its strokes are in that view's plane until the sheet is put
    /// together ([`Assembly::add_sketches`]). None for a sheet's own, already on paper.
    view: Option<u64>,
}

/// Solve a read-only copy, then convert exact authored geometry: a sheet's sketch in physical paper
/// mm, a view's in its view's plane, with its view's line width.
fn draw_sketch(s: &Session, drawing: &Drawing, record: &SheetSketch) -> DrawnSketch {
    let id = record.id;
    let sheet = drawing.sketch_sheet(record);
    let view = record.owner.view();
    let paper = drawing.sheets.iter().find(|on| Some(on.id) == sheet);
    let pens = view
        .and_then(|view| drawing.resolve_view(view).ok().map(|resolved| resolved.pens()))
        .or_else(|| sheet.map(|sheet| drawing.sheet_pens(sheet)))
        .unwrap_or_else(|| Pens::new(drawing.line_group, drawing.line_weights));
    let iso = paper.is_some_and(|on| is_iso_a_sheet(on));
    let failed = |why: String| {
        SketchStatus::Failed(format!(
            "drawing {} sheet {} sketch {}: {why}",
            ids::encode(drawing.id),
            sheet.map(ids::encode).unwrap_or_default(),
            ids::encode(id),
        ))
    };
    let result = drawing.open_sheet_sketch(&s.doc, id).map_err(|e| bad(CMD, e.to_string())).and_then(|solved| {
        let group = sketch::styled_group_by_curve(
            &solved,
            pens.width_mm(Pen::Sketch),
            |curve| record.weights.own(curve).map(|choice| choice.width_mm(&pens)),
            pens,
            iso,
        )?;
        Ok((group, solved.missing))
    });
    match result {
        // Shown at its last sizes, so it can be repaired, but failed: an export refuses it (#39397).
        Ok((group, missing)) => {
            let status = match missing.first() {
                Some(name) => failed(format!("sheet sketch: unknown source parameter `{name}`")),
                None => SketchStatus::Drawn,
            };
            DrawnSketch { group: Some(group), status, view }
        }
        Err(e) => DrawnSketch { view, group: None, status: failed(reason(e)) },
    }
}

#[derive(Clone, Debug)]
struct DrawnFill {
    sketch: u64,
    group: Option<Group>,
    status: FillStatus,
}

type FillRegions = std::result::Result<Vec<ResolvedSketchFill>, String>;

fn draw_fill(drawing: &Drawing, record: &SketchFill, regions: Option<&FillRegions>) -> DrawnFill {
    let result = regions
        .ok_or_else(|| "fill region result is absent".to_string())
        .and_then(|regions| regions.as_ref().map_err(Clone::clone))
        .and_then(|regions| regions.iter().find(|region| region.id == record.id).ok_or_else(|| "selected fill result is absent".to_string()))
        .and_then(|resolved| fill::paper_group(drawing, resolved).map(|group| (group, &resolved.status)).map_err(reason));
    match result {
        Ok((group, status)) => DrawnFill {
            sketch: record.sketch,
            group: Some(group),
            status: match status {
                FillRegionStatus::Current => FillStatus::Drawn,
                FillRegionStatus::LostBoundary(why) => FillStatus::LostBoundary(why.clone()),
            },
        },
        Err(why) => DrawnFill {
            sketch: record.sketch,
            group: None,
            status: FillStatus::Failed(format!(
                "drawing {} sketch {} fill {}: {why}",
                ids::encode(drawing.id),
                ids::encode(record.sketch),
                ids::encode(record.id)
            )),
        },
    }
}

/// A view's lines for a sheet scene, centred on the view, or why it has none.
#[derive(Clone, Debug)]
struct Drawn {
    group: Option<Arc<Group>>,
    status: Status,
    stats: Option<Stats>,
    /// Its boundary, centred on the view as its lines are.
    boundary: Option<Aabb2>,
    /// The original model-plane box, before a saved break shortens its display.
    plane_box: Option<Aabb2>,
    /// Original solid strokes kept only for broken views, bounded by cut_to_breaks.
    unbroken: Option<Arc<Group>>,
    /// The frame its lines were drawn through, for its dimensions.
    frame: Option<ViewFrame>,
    /// The middle of what it draws, on that frame's plane ([`crate::drawing_view::ViewOnSheet::middle`]).
    middle: Vec2,
    /// What drew each item of `group`, for [`line_at`].
    owners: Option<Arc<Owners>>,
    /// What it says beside its lines ([`ViewState::why`]).
    why: Option<String>,
    /// Keep the skipped cuts with their lines, including while a replacement is pending.
    uncut_bodies: Option<Arc<crate::drawing_view::UncutBodies>>,
    tessellation_failure: Option<TessellationFailure>,
    /// A section view's hatching ([`ViewState::hatches`]).
    hatches: Vec<HatchState>,
    /// The bodies it draws unhatched ([`ViewState::unhatched`]).
    unhatched: Vec<String>,
    /// Paper chord tolerance (`mm`) used to draw this view's curves, when drawn from model lines.
    /// Used only if the view or its sheet exceeds [`MAX_RECORDS`] to simplify dense polyline runs
    /// to the same paper chord bound used for analytic conics.
    chord_mm: Option<f64>,
    /// The fonts its group's text uses: a flat pattern view's bend notes'.
    fonts: Vec<Font>,
    /// The holes of a flat pattern view's perforations, apart from `group`: they join the sheet last.
    holes: Holes,
    /// [`ViewState::cuts_nothing`].
    cuts_nothing: bool,
}

/// A flat pattern view's perforation holes: how many its flat has, and a circle for each, centred on the
/// view as its lines are. No circles when they are too many to fit beside the view's own lines.
#[derive(Clone, Debug, Default)]
struct Holes {
    count: usize,
    circles: Option<Arc<Group>>,
}

/// Show the first diagnostic, but redraw as soon as any omitted part recovers.
#[derive(Clone, Debug)]
struct TessellationFailure {
    reason: String,
    missing: Vec<MissingReference>,
}

impl Drawn {
    fn mesh_recovered(&self) -> bool {
        self.tessellation_failure.as_ref().is_some_and(|failure| failure.missing.iter().any(MissingReference::recovered))
    }

    /// The optional original strokes kept for another break edit: capacity times element size,
    /// as the prepared stores count their buffers. `cut_to_breaks` admits solid strokes only.
    fn break_source_bytes(&self) -> usize {
        fn buffer<T>(items: &Vec<T>) -> usize {
            items.capacity().saturating_mul(std::mem::size_of::<T>())
        }
        self.unbroken.as_ref().map_or(0, |group| {
            group
                .items
                .iter()
                .map(|item| match item {
                    Item::Stroke { path, .. } => buffer(path),
                    _ => 0,
                })
                .fold(buffer(&group.items), usize::saturating_add)
                .saturating_add(std::mem::size_of::<Group>())
        })
    }

    /// What it draws, for its dimensions to keep clear of: its box and its lines, centred on the view,
    /// with the other views' boxes on its sheet, `neighbours` ([`neighbours`]).
    fn shape<'a>(&'a self, neighbours: &'a [Aabb2], centre_strokes: &'a [(Vec2, Vec2)]) -> ViewShape<'a> {
        ViewShape { boundary: self.boundary, lines: self.group.as_deref(), neighbours, centre_strokes }
    }
}

/// What drew each item of a view's group: for a stroke, the body (its index among `bodies`) and what
/// of it; nothing for a picture.
#[derive(Clone, Debug)]
struct Owners {
    /// Keep the geometry so an appearance edit can refresh the pixels without new lines.
    picture: Option<PictureSource>,
    bodies: Vec<Shown>,
    items: Vec<Option<(usize, Source)>>,
    covered_edges: Vec<(usize, Source, Seg2)>,
    /// Built on the first pick, in view-local millimetres. A move keeps this group and its
    /// owners together. Drawing new lines replaces both, including this index.
    picks: std::sync::OnceLock<Option<solidcraft_geom::Bvh>>,
}

impl Owners {
    /// The tree only rules out runs of strokes. Measure the remaining pieces exactly as in a
    /// scan, resolving ties by paint order even when the tree visits a later run first.
    fn nearest(&self, items: &[Item], point: Vec2, band: f64) -> Option<(usize, f64)> {
        self.nearest_matching(items, point, band, |_| true)
    }

    /// A dashed stroke is still pickable across a gap. The same boxes and paint-order
    /// tie break apply when a dimension prefers hidden edges.
    fn nearest_matching(&self, items: &[Item], point: Vec2, band: f64, accept: impl Fn(&Item) -> bool) -> Option<(usize, f64)> {
        let mut best: Option<(usize, f64)> = None;
        self.pick_runs(items, point, band, |first, count| {
            let Some(rest) = items.get(first..) else { return };
            let pickable = rest.iter().take(count).enumerate().filter_map(|(i, item)| {
                let at = first + i;
                self.items.get(at)?.as_ref()?;
                accept(item).then_some((at, item))
            });
            if let Some((at, d)) = nearest_indexed_stroke(pickable, point, band)
                && best.is_none_or(|(before, near)| d < near || (d == near && at > before))
            {
                best = Some((at, d));
            }
        });
        best
    }

    /// Every model stroke within `band` of `point` and how far each is, nearest first: of two as near, the
    /// one painted later first. The first is [`Owners::nearest`]'s.
    fn within(&self, items: &[Item], point: Vec2, band: f64) -> Vec<(usize, f64)> {
        let mut found: Vec<(usize, f64)> = Vec::new();
        self.pick_runs(items, point, band, |first, count| {
            let Some(rest) = items.get(first..) else { return };
            for (i, item) in rest.iter().take(count).enumerate() {
                let at = first + i;
                if self.items.get(at).is_some_and(Option::is_some)
                    && let Some((_, distance)) = nearest_indexed_stroke(std::iter::once((at, item)), point, band)
                {
                    found.push((at, distance));
                }
            }
        });
        found.sort_by(|(a, near_a), (b, near_b)| near_a.total_cmp(near_b).then(b.cmp(a)));
        found
    }

    /// Visit candidate runs by start and length. Keep small views on the scan and bound the
    /// index to 32K boxes per picked view, grouping consecutive items on very large drawings.
    fn pick_runs(&self, items: &[Item], point: Vec2, band: f64, mut visit: impl FnMut(usize, usize)) {
        if items.len() < 256 {
            return visit(0, items.len());
        }
        let run = items.len().div_ceil(32_768);
        let Some(tree) = self.picks.get_or_init(|| self.pick_tree(items, run)) else {
            return visit(0, items.len());
        };
        // Grow the boxes, as the scan does, so the inclusive test rounds the same way. The
        // zoom-dependent pick band is never baked into the index.
        let p = point.extend(0.0);
        tree.visit(|bounds| bounds.inflated(band).contains(p), |i| visit(i as usize * run, run));
    }

    /// Empty runs have no model lines. If any bounds or allocation fail, keep using the scan.
    fn pick_tree(&self, items: &[Item], run: usize) -> Option<solidcraft_geom::Bvh> {
        use solidcraft_geom::{Aabb3, Bvh};
        let mut boxes = Vec::new();
        boxes.try_reserve_exact(items.len().div_ceil(run)).ok()?;
        for (chunk, owners) in items.chunks(run).zip(self.items.chunks(run)) {
            let mut bounds = Aabb3::EMPTY;
            for (item, owner) in chunk.iter().zip(owners) {
                let (Item::Stroke { path, .. }, Some(_)) = (item, owner) else { continue };
                for seg in path {
                    let b = seg.bounds();
                    if b.is_empty() || !b.min.is_finite() || !b.max.is_finite() {
                        return None;
                    }
                    bounds.add(b.min.extend(0.0));
                    bounds.add(b.max.extend(0.0));
                }
            }
            boxes.push(bounds);
        }
        Bvh::try_new(&boxes).ok()
    }

    /// The nearest exact edge behind the ordinary pick. Do not swap a body's front and
    /// rear rims or reach past the selected stroke to another edge nearby.
    fn covered_under(&self, front: usize, point: Vec2, band: f64, distance: f64) -> Option<(usize, Source, Seg2, f64)> {
        let mut best = None;
        for &(shown, source, seg) in &self.covered_edges {
            if shown == front || !seg.bounds().inflated(band).contains(point) {
                continue;
            }
            let d = seg.point_at(seg.closest_param(point)).dist(point);
            if d <= band && d <= distance + solidcraft_geom::EPS && best.is_none_or(|(_, _, _, nearest)| d < nearest) {
                best = Some((shown, source, seg, d));
            }
        }
        best
    }
}

/// A dimension's lines for a sheet scene, centred on its view, and how it read; or a note's or a
/// balloon's.
#[derive(Clone, Debug)]
struct DrawnDimension {
    dimension: u64,
    view: u64,
    /// A dimension, a note or a balloon.
    kind: ObjectKind,
    /// A balloon's read of its parts list; none for the others.
    row: Option<RowRead>,
    status: dimension::Status,
    group: Option<Arc<Group>>,
    /// The fonts its group's text uses.
    fonts: Vec<Font>,
    why: Option<String>,
    /// Whether its text waits for a font to fall back to: [`extract`] reads it again until it doesn't.
    pending: bool,
    /// A balloon's arrow tip in millimetres from its view's centre; none for dimensions and notes.
    tip_mm: Option<Vec2>,
    layout: crate::drawing_dimension_paper::Layout,
    /// The other views' boxes an ordinate set was laid out to keep off ([`ViewShape::neighbours`]): when
    /// they move or change, it is laid out again. None for anything else.
    neighbours: Vec<Aabb2>,
}

/// The dimension lines of each of `drawn` that is a dimension, by its id, as laid out in its view's
/// paper millimetres: a datum feature on one puts its triangle on them ([`gdt::DimensionLines`]).
fn dimension_lines<'a>(drawn: impl Iterator<Item = &'a DrawnDimension>) -> gdt::DimensionLines {
    drawn.filter(|one| one.kind == ObjectKind::Dimension).map(|one| (one.dimension, one.layout.dimension_lines())).collect()
}

/// What a view's dimensions path reads: a dimension, a note that moves with the view (and the view),
/// or a balloon.
#[derive(Clone, Debug)]
enum Annotation {
    Dimension(Arc<Dimension>),
    Note(Arc<Note>, u64),
    Balloon(Arc<Balloon>),
}

impl Annotation {
    fn id(&self) -> u64 {
        match self {
            Annotation::Dimension(record) => record.id,
            Annotation::Note(note, _) => note.id,
            Annotation::Balloon(balloon) => balloon.id,
        }
    }

    fn view(&self) -> u64 {
        match self {
            Annotation::Dimension(record) => record.view,
            Annotation::Note(_, view) => *view,
            Annotation::Balloon(balloon) => balloon.view,
        }
    }

    /// The same record as `other`, not only an equal one.
    fn is(&self, other: &Annotation) -> bool {
        match (self, other) {
            (Annotation::Dimension(a), Annotation::Dimension(b)) => Arc::ptr_eq(a, b),
            (Annotation::Note(a, _), Annotation::Note(b, _)) => Arc::ptr_eq(a, b),
            (Annotation::Balloon(a), Annotation::Balloon(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    fn kind(&self) -> ObjectKind {
        match self {
            Annotation::Dimension(_) => ObjectKind::Dimension,
            Annotation::Note(..) => ObjectKind::Note,
            Annotation::Balloon(_) => ObjectKind::Balloon,
        }
    }

    /// Whether what it shows reads the document as well as the model, so it is read again after any
    /// change to it: a dimension that follows a sketch dimension reads its tolerance and role, a note's
    /// text with a field reads the drawing's and the design's fields, a hardware callout's its
    /// drawing's unit and language, a joint its drawing's language and a balloon its parts list and
    /// the design's parts.
    fn reads_document(&self) -> bool {
        match self {
            Annotation::Dimension(dimension) => dimension.tolerance_from.is_some(),
            Annotation::Note(note, _) => {
                note.hardware.is_some() || note.joint.is_some() || note.content.0.iter().any(|part| matches!(part, Part::Field { .. }))
            }
            Annotation::Balloon(_) => true,
        }
    }
}

/// What a drawing's dimensions read and are set in: its units (the design's, when it follows them),
/// how it writes a length or decimal, its language, its font, its text direction and how each sheet
/// ends their lines. A dimension drawn in other ones is read again.
#[derive(Clone, Debug, PartialEq)]
struct Lettering {
    units: String,
    length_format: solidcraft_doc::drawing::length_format::LengthFormat,
    show_units: bool,
    /// The second unit its dimensions' lengths show (#22084).
    alternate_unit: Option<solidcraft_doc::display_units::AlternateUnit>,
    number: solidcraft_doc::display_units::NumberFormat,
    /// The decimal mark of its tolerances and frames ([`Drawing::decimal_marker`]).
    marker: solidcraft_doc::display_units::DecimalMarker,
    language: String,
    font: String,
    text_direction: crate::drawing_dimension_paper::TextDirection,
    /// The drawing's dimension text height: a change draws its dimensions again.
    text_height: f64,
    ends: Vec<Option<EndStyle>>,
}

impl Lettering {
    fn of(s: &Session, d: &Drawing) -> Lettering {
        let units = s.doc.drawing_units(d);
        Lettering {
            units: units.to_string(),
            length_format: d.length_format,
            show_units: d.show_units,
            alternate_unit: d.alternate_unit.clone(),
            number: d.dimension_number_format(units),
            marker: d.decimal_marker(),
            language: d.language.clone(),
            font: d.font.clone(),
            text_direction: crate::drawing_dimension_paper::TextDirection::of(d),
            text_height: d.text_height,
            ends: d.sheets.iter().map(|sheet| sheet.terminator).collect(),
        }
    }
}

/// One of a view's overlays as [`draw`] draws it (#13048): the session its position draws from and
/// the parts that position moves ([`crate::drawing_view::overlays`]), or why it can't be drawn.
type Overlay<'a> = std::result::Result<(&'a Session, ShownSet), Unmeasured>;

/// What the sheet says beside view `view` drawn from `s` ([`ViewState::why`]): its state
/// ([`crate::drawing_view::state_reason`], with its row's `failing` features), what a section draws
/// `uncut`, and each overlay it leaves out, with why: `left_out` holds each overlay's, in order, or
/// none for one it draws. A drawn view and a kept one ([`keep_what_shows_the_same`]) say it alike.
fn view_reason(
    s: &Session,
    view: &ResolvedView,
    failing: &[String],
    uncut: Option<String>,
    left_out: impl IntoIterator<Item = Option<Unmeasured>>,
) -> Option<String> {
    let left_out = left_out.into_iter().enumerate().filter_map(|(at, why)| why.map(|why| format!("its overlay {}: {why}", at + 1)));
    let said: Vec<String> = crate::drawing_view::state_reason(s, view, failing).into_iter().chain(uncut).chain(left_out).collect();
    (!said.is_empty()).then(|| said.join("; "))
}

/// `overlays` with the session each draws from, from `sessions`, which made them.
fn with_sessions<'a>(sessions: &'a ViewSessions, overlays: Vec<(Choice, std::result::Result<ShownSet, Unmeasured>)>) -> Vec<Overlay<'a>> {
    let one = |(choice, set): (Choice, std::result::Result<ShownSet, Unmeasured>)| {
        let (from, _) = sessions.made(&choice).ok_or(Unmeasured::NotPosed)??;
        Ok((from, set?))
    };
    overlays.into_iter().map(one).collect()
}

/// View `id`, drawing as `view` does, of the bodies `shown` holds, from `s`, where its configuration
/// row fails to build `failing` features the design builds: its lines, the hidden ones too
/// when its style draws them, sampled at
/// [`CHORD_MM`] on paper, or coarser past 100:1, where that would ask the mesh for chords finer than
/// [`MIN_MODEL_CHORD_MM`]; centred on the view ([`assemble`] moves them to its centre). A section of its
/// cut faces alone draws their outlines instead ([`crate::drawing_view::cut_face_lines`]). Then each of
/// its `overlays`' visible lines through the same frame, as phantom lines over its own
/// ([`crate::drawing_view::phantom_items`]); its boundary holds them. Lines past
/// the paper scene's [`MAX_RECORDS`] are refused here, so no view holds more than a scene takes.
/// The bodies its exact lines need come from `prepared`, as the sheet's other views left them.
fn draw(
    s: &Session,
    failing: &[String],
    shown: &std::result::Result<ShownSet, Unmeasured>,
    overlays: &[Overlay],
    prepared: &PreparedBodies,
    section_prepared: Option<&mut SectionPrepared>,
    id: u64,
    view: &DrawnView,
) -> Drawn {
    draw_with_width(s, failing, shown, overlays, prepared, section_prepared, id, view, None)
}

fn draw_with_width(
    s: &Session,
    failing: &[String],
    shown: &std::result::Result<ShownSet, Unmeasured>,
    overlays: &[Overlay],
    prepared: &PreparedBodies,
    section_prepared: Option<&mut SectionPrepared>,
    id: u64,
    view: &DrawnView,
    width: Option<&mut WidthEdit>,
) -> Drawn {
    if let Some(of) = &view.flat {
        return draw_flat(s, id, view, of);
    }
    // What the view chooses to show ([`crate::drawing_view::measured`]), and its reference parts' reach.
    let drawn_overlays = || overlays.iter().filter_map(|overlay| overlay.as_ref().ok());
    let (section_hlr, section_measured) = match section_prepared {
        Some(section) => (Some(section.prepared.as_mut()), Some(&mut section.measured)),
        None => (None, None),
    };
    let mut tessellation_failure = None;
    let omitted = |body: &solidcraft_doc::ModelBody| {
        // A concurrent retry can make the original diagnostic unavailable. The
        // omission still counts, even if the retry has since succeeded.
        let failure = tessellation_failure.get_or_insert_with(|| TessellationFailure {
            reason: match body.reference_error() {
                Some(error) => crate::view::tessellation_error(body, &error),
                None => crate::view::tessellation_hint(body),
            },
            missing: Vec::new(),
        });
        failure.missing.push(body.missing_reference());
    };
    let measured = crate::drawing_view::measured_with_section(shown, view, section_measured, omitted).map(|(set, extents)| {
        let turned = view.drawn();
        let around = crate::drawing_view::shows(&set, &turned, &extents, view.reference_shown_percent);
        let around = crate::drawing_view::reach(around, drawn_overlays().map(|(_, set)| set), &turned);
        (set, extents, around)
    });
    let placing = measured.as_ref().map(|(_, extents, around)| (*extents, *around)).map_err(|why| *why);
    // Keep the original bounds for picking if a saved break no longer fits the rebuilt model.
    // A successful cut replaces this boundary with the shortened one below.
    let placement = crate::drawing_view::unbroken_placement(view, placing, Vec2::ZERO, CMD);
    let boundary = placement.as_ref().ok().map(|(placed, _)| placed.boundary);
    // An offset section also says when it closed a step of its line.
    let closed = measured.as_ref().ok().and_then(|(set, ..)| set.closed.clone());
    let explain = |uncut: Option<String>| {
        let uncut = match (closed.clone(), uncut) {
            (Some(closed), Some(uncut)) => Some(format!("{closed}; {uncut}")),
            (closed, uncut) => closed.or(uncut),
        };
        view_reason(s, view, failing, uncut, overlays.iter().map(|overlay| overlay.as_ref().err().copied()))
    };
    let failure_note = measured.as_ref().ok().and_then(|(set, ..)| set.uncut.clone());
    let cuts_nothing = view.cut.is_some() && view.detail.is_none() && measured.as_ref().is_ok_and(|(set, ..)| crate::drawing_view::cuts_no_part(set));
    let none = |status| Drawn {
        group: None,
        status,
        stats: None,
        boundary,
        plane_box: None,
        unbroken: None,
        frame: None,
        middle: Vec2::ZERO,
        owners: None,
        why: explain(failure_note.clone()),
        uncut_bodies: None,
        tessellation_failure: tessellation_failure.clone(),
        hatches: Vec::new(),
        unhatched: Vec::new(),
        chord_mm: None,
        fonts: Vec::new(),
        holes: Holes::default(),
        cuts_nothing: false,
    };
    let styles = Styles::from(&view.view);
    let lines_only = |style: VisualStyle| matches!(style, VisualStyle::Visible | VisualStyle::VisibleHidden);
    if view.breaks.is_some() && !(lines_only(styles.display) && lines_only(styles.reference)) {
        return none(Status::Failed("not supported yet: broken views draw lines only, not shading".into()));
    }
    if let Some(why) = crate::drawing_view::not_cut_yet(view).or_else(|| crate::drawing_view::not_drawable_apart(view)) {
        return none(Status::Failed(why.into()));
    }
    // Its reference parts draw too, around what the extents measure.
    let (set, _, around) = match measured {
        Ok(measured) => measured,
        Err(why) => return none(tessellation_failure.as_ref().map_or(Status::Placeholder(why), |failure| Status::Failed(failure.reason.clone()))),
    };
    // A section's cut bodies are its own: the sheet's other views keep sharing theirs. When a
    // per-view section cache is lent, carry it onto this cut state so unchanged cut bodies keep
    // their prepared HLR definitions and scale-independent projections across scale/style edits.
    let mut own = PreparedBodies::default();
    let prepared = if view.cut.is_some() {
        let target = section_hlr.unwrap_or(&mut own);
        target.carry(&set.state);
        target
    } else {
        prepared
    };
    let tangent_edges = view.tangent_edges.value == TangentEdges::Show;
    // The margin keeps the mesh's chord at or above its floor once divided back by the factor.
    let chord_mm = CHORD_MM.max(MIN_MODEL_CHORD_MM * view.scale.value.factor() * (1.0 + 1e-9));
    let reference_hides_model = view.reference_hides_model.value;
    let (hidden, reference_hidden) = (view.visual_style.value.draws_hidden(), view.reference_style.value.draws_hidden());
    let request = LineRequest { shows: around, hidden, reference_hidden, reference_hides_model, tangent_edges, chord_mm };
    let (middle, frame) = match placement {
        Ok((placed, frame)) => (placed.extents.model.center(), frame),
        Err(e) => return none(Status::Failed(reason(e))),
    };
    // An overlay's lines are its visible ones, each from the session its position draws from.
    let phantom = LineRequest { hidden: false, reference_hidden: false, ..request };
    let overlaid = |(from, set): &(&Session, ShownSet)| -> Result<Vec<Item>> {
        let lines = crate::drawing_view::lines(from, set, &frame, &phantom, &PreparedBodies::default(), CMD)?;
        Ok(crate::drawing_view::phantom_items(&lines, view.pens()))
    };
    // A detail view shows only its region: its boundary is the region's.
    let around = view.detail.map_or(around, |region| region.shape().bounds());
    // Check the measured state too, not just the world. A rebuilt cut may number
    // its edges differently. A missing or replaced section always projects again.
    // An incomplete pass must not outlive a successful tessellation retry.
    let width = width.filter(|_| tessellation_failure.is_none());
    let saved = width.as_ref().and_then(|edit| edit.source.clone()).filter(|input| input.state.ptr_eq(&Arc::downgrade(&set.state)));
    let lines = frame.boundary(&around).map_err(|e| bad(CMD, e.to_string())).and_then(|rect| {
        // A section of its cut faces alone draws their outlines and nothing behind them.
        let alone = view.cut.as_ref().filter(|cut| cut.faces_only.is_some());
        let (lines, merged, left_out) = if let Some(input) = &saved {
            (Cow::Borrowed(&input.lines), Vec::new(), Vec::new())
        } else {
            let (mut lines, merged, left_out) = match alone {
                Some(cut) => {
                    let faces = crate::drawing_view::cut_face_lines(&set, cut, &frame, chord_mm);
                    (faces.lines, faces.merged, faces.refused)
                }
                None => (crate::drawing_view::lines(s, &set, &frame, &request, prepared, CMD)?, Vec::new(), Vec::new()),
            };
            styles.leave_shaded_to_pictures(&mut lines);
            (Cow::Owned(lines), merged, left_out)
        };
        let phantom = drawn_overlays().filter(|(_, set)| !set.bodies.is_empty()).map(overlaid).collect::<Result<Vec<_>>>()?;
        let mut hatched = match &view.cut {
            Some(cut) => crate::drawing_view::hatches(&set, cut, &frame, view.line_group.value),
            None => crate::drawing_view::Hatching::default(),
        };
        // A body whose cut faces draw nothing isn't also said to have no hatching.
        hatched.refused.retain(|(at, _)| !left_out.iter().any(|(out, _)| out == at));
        let outlines = if styles.display == VisualStyle::Shaded {
            Vec::new()
        } else {
            // The outlines of merged cut faces hold their walls' joins already.
            let edges = if alone.is_some() { &merged } else { &hatched.wall_edges };
            wall_outlines(s, &set, &frame, &request, edges, view.pens())?
        };
        Ok((lines, rect, hatched, phantom, outlines, left_out))
    });
    match lines {
        Ok((mut lines, rect, hatched, phantom, outlines, left_out)) => {
            let (mut group, mut drew) = paper_lines(&lines, id, view.pens());
            // These edges bound the hatched material but have no surviving model edge to pick.
            drew.extend(std::iter::repeat_n(None, outlines.len()));
            group.items.extend(outlines);
            // Turned into its parent view, a section is outlined thin, so the view's own lines still read
            // as the part's (ISO 128). A detail of one stands on its own.
            if view.detail.is_none() && view.cut.as_ref().is_some_and(Cut::revolved) {
                let thin = LineKind::Thin.width_mm(view.line_group.value);
                for item in &mut group.items {
                    if let Item::Stroke { width_mm, .. } = item {
                        *width_mm = thin;
                    }
                }
            }
            // The overlays' strokes go over the view's own, and name no body to pick.
            for item in phantom.into_iter().flatten() {
                group.items.push(item);
                drew.push(None);
            }
            // A detail view's lines are cut to its window, each line on its own, so each part keeps
            // the line's owner. Its pictures carry the window, and each writer cuts their pixels.
            let window = view.detail.map(|region| crate::drawing_view::detail_window(&region, &frame));
            let (mut group, mut drew) = match &window {
                Some(window) => match cut_to_window(&group, &drew, window) {
                    Ok(cut) => cut,
                    Err(e) => return none(Status::Failed(e)),
                },
                None => (group, drew),
            };
            // With its border, it draws its window's outline round itself, thin, as its parent draws it.
            if let Some(window) = window.filter(|_| view.border) {
                group.items.push(window_outline(&window, view.pens()));
                drew.push(None);
            }
            let mut unbroken = None;
            let (mut group, drew, boundary) = if let Some(definition) = &view.breaks {
                let map = match definition.map(view.scale.value) {
                    Ok(map) => map,
                    Err(e) => return none(Status::Failed(e.to_string())),
                };
                let (shortened, drew) = match cut_to_breaks(&group, &drew, &frame, &map, view.pens(), request.chord_mm) {
                    Ok(cut) => cut,
                    Err(why) => return none(Status::Failed(why)),
                };
                let boundary = match solidcraft_feature_drawing::view_break::boundary(&frame, &map, rect) {
                    Ok(boundary) => Some(boundary),
                    Err(e) => return none(Status::Failed(e.to_string())),
                };
                unbroken = Some(Arc::new(group));
                (shortened, drew, boundary)
            } else {
                (group, drew, boundary)
            };
            // The pictures, then the hatching, go under the strokes, so the owners start with one empty
            // entry for each.
            let mut under = picture_items(id, &view_parts(&set, styles), rect, window.map(detail_window::to_clip));
            let picture =
                (!under.is_empty()).then(|| PictureSource { view: id, frame, styles, section: view.cut.as_ref().map(|_| set.state.clone()) });
            let drawn_hatch = match hatch_items(&hatched.bodies, view.pens(), window.as_ref()) {
                Ok((items, counts)) => {
                    under.extend(items);
                    counts
                }
                Err(why) => return none(Status::Failed(why)),
            };
            // Count skipped placements by their surviving strokes, before adding the
            // underlay's ownerless items. The parent still reports the whole section.
            let kept = window
                .filter(|_| set.uncut.is_some())
                .map(|_| drew.iter().flatten().filter_map(|&at| lines.lines.get(at).map(|line| line.shown)).collect::<BTreeSet<_>>());
            let (uncut, uncut_bodies) = set.uncut_summary(kept.as_ref());
            let why = explain(match (uncut, &uncut_bodies) {
                (Some(why), Some(parts)) => Some(format!("{why} ({})", parts.names)),
                (why, _) => why,
            });
            // Each stroke names what it draws of the part, which a section's cut body numbers afresh.
            let owner = |at: usize| lines.lines.get(at).and_then(|line| Some((line.shown, set.part_source(line.shown, line.source)?)));
            let items = std::iter::repeat_n(None, under.len()).chain(drew.into_iter().map(|at| at.and_then(owner))).collect();
            group.items.splice(0..0, under);
            // A body the hatcher refused is drawn unhatched, and the view says so.
            let refused = hatched.refused.iter().map(|(at, why)| {
                let name = set.bodies.get(*at).map_or("a body", |b| b.body.as_str());
                format!("{name} isn't hatched: {why}")
            });
            let unhatched: Vec<String> = refused.collect();
            // A body hatched in doubt, too.
            let doubted = hatched.doubted.iter().map(|(at, why)| {
                let name = set.bodies.get(*at).map_or("a body", |b| b.body.as_str());
                format!("{name}: {why}")
            });
            let left_out = left_out.iter().map(|(at, why)| {
                let name = set.bodies.get(*at).map_or("a body", |b| b.body.as_str());
                format!("{name} isn't drawn: {why}")
            });
            let says = why.into_iter().chain(left_out).chain(unhatched.iter().cloned()).chain(doubted).reduce(|a, b| format!("{a}; {b}"));
            let hatches = hatched
                .bodies
                .iter()
                .zip(drawn_hatch)
                .map(|(h, strokes)| HatchState {
                    body: set.bodies.get(h.shown).map(|b| b.body.clone()).unwrap_or_default(),
                    angle: h.angle,
                    spacing_mm: h.spacing_mm,
                    filled: h.filled,
                    strokes,
                })
                .collect();
            if group.records() > MAX_RECORDS {
                group = simplify_view_group(&group, request.chord_mm);
            }
            if group.records() > MAX_RECORDS {
                return none(Status::Failed(format!("its lines are more than a paper scene's {MAX_RECORDS} records: choose a smaller scale")));
            }
            let mut stats = lines.stats;
            if saved.is_some() {
                // Keep the mesh's dimensions, but report only work actually performed.
                stats = Stats { prepared: 0, scenes: 0, prepare_ms: 0.0, projection_ms: 0.0, occlusion_ms: 0.0, ..stats };
            }
            let bytes = width.as_ref().filter(|_| saved.is_none()).and_then(|edit| {
                let bytes = WidthLines::bytes(&lines);
                (edit.min_bytes..=WIDTH_KEPT_BYTES).contains(&bytes).then_some(bytes)
            });
            // These paths have not been clipped to a detail or shortened at a break.
            let covered_edges = if request.hidden && view.cut.is_none() && view.detail.is_none() && view.breaks.is_none() {
                match &mut lines {
                    Cow::Owned(own) if bytes.is_none() => std::mem::take(&mut own.made.covered_edges),
                    _ => lines.made.covered_edges.clone(),
                }
            } else {
                Vec::new()
            };
            if let Some(edit) = width {
                edit.source = match (lines, bytes) {
                    (Cow::Owned(lines), Some(bytes)) => Some(Arc::new(WidthLines { state: Arc::downgrade(&set.state), lines, bytes })),
                    (Cow::Borrowed(_), _) => saved.clone(),
                    _ => None,
                };
            }
            let owners = Some(Arc::new(Owners { picture, bodies: set.into_owned().bodies, items, covered_edges, picks: Default::default() }));
            Drawn {
                group: Some(Arc::new(group)),
                status: Status::Drawn,
                stats: Some(stats),
                boundary,
                plane_box: Some(around),
                unbroken,
                frame: Some(frame),
                middle,
                owners,
                why: says,
                uncut_bodies,
                tessellation_failure,
                hatches,
                unhatched,
                chord_mm: Some(request.chord_mm),
                fonts: Vec::new(),
                holes: Holes::default(),
                cuts_nothing,
            }
        }
        Err(e) => none(Status::Failed(reason(e))),
    }
}

/// Simplifies contiguous `Seg2::Line` runs inside a view group's strokes to within `chord_mm`
/// on paper using iterative Ramer-Douglas-Peucker, preserving exact endpoints, non-line segments,
/// closed loops, and item indices (so `Owners` stays aligned).
fn simplify_view_group(group: &Group, chord_mm: f64) -> Group {
    if !(chord_mm.is_finite() && chord_mm > 0.0) {
        return group.clone();
    }
    let items = group
        .items
        .iter()
        .map(|item| match item {
            Item::Stroke { path, closed, width_mm, pattern } => {
                Item::Stroke { path: simplify_stroke_path(path, chord_mm), closed: *closed, width_mm: *width_mm, pattern: pattern.clone() }
            }
            other => other.clone(),
        })
        .collect();
    Group { object: group.object, kind: group.kind, items }
}

/// Simplifies each maximal contiguous run of connected `Seg2::Line` segments in `path` within
/// `tol` mm, leaving all other segment kinds untouched.
pub(crate) fn simplify_stroke_path(path: &[Seg2], tol: f64) -> Vec<Seg2> {
    if path.len() < 2 {
        return path.to_vec();
    }
    let mut out = Vec::with_capacity(path.len());
    let mut run: Vec<Vec2> = Vec::new();
    let flush = |run: &mut Vec<Vec2>, out: &mut Vec<Seg2>| {
        if run.len() >= 2 {
            let kept = simplify_line_run(run, tol);
            for w in kept.windows(2) {
                if let [a, b] = *w {
                    out.push(Seg2::Line { a, b });
                }
            }
        }
        run.clear();
    };
    for &seg in path {
        if let Seg2::Line { a, b } = seg {
            if let Some(&last) = run.last() {
                if last.dist(a) <= solidcraft_geom::EPS {
                    run.push(b);
                } else {
                    flush(&mut run, &mut out);
                    run.push(a);
                    run.push(b);
                }
            } else {
                run.push(a);
                run.push(b);
            }
        } else {
            flush(&mut run, &mut out);
            out.push(seg);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// Iterative Ramer-Douglas-Peucker simplification of a polyline `pts` within `tol` mm
/// ([`polyline_thin::kept`]): keeps the exact first and last points, and a closed loop never
/// collapses to a single point.
fn simplify_line_run(pts: &[Vec2], tol: f64) -> Vec<Vec2> {
    let flat: Vec<[f64; 2]> = pts.iter().map(|p| [p.x, p.y]).collect();
    polyline_thin::kept(&flat, tol, solidcraft_geom::EPS).into_iter().filter_map(|i| pts.get(i).copied()).collect()
}

/// A wall on the cutting plane can merge with the surrounding cut face. Draw its lost
/// outline on the face. A body shown uncut can still stand in front of that face.
fn wall_outlines(s: &Session, set: &ShownSet, frame: &ViewFrame, request: &LineRequest, edges: &[(Plane, Seg2)], pens: Pens) -> Result<Vec<Item>> {
    let group = pens.group;
    use crate::mesh_lines::{self, Ask, Part, View};

    if edges.is_empty() {
        return Ok(Vec::new());
    }
    let occluders: BTreeSet<_> = set
        .bodies
        .iter()
        .filter(|b| if b.reference { request.reference_hides_model } else { !set.cut.contains_key(&b.index) && set.uncut.is_some() })
        .filter_map(|b| set.body(b))
        .map(|b| b.name.as_str())
        .collect();
    let visible_width = pens.width_mm(Pen::Visible);
    if occluders.is_empty() {
        return Ok(edges
            .iter()
            .map(|(plane, edge)| {
                let project = |p| frame.basis().to_local(plane.to_world(p));
                let seg = frame.seg_to_paper(&edge.mapped(project, ArcMap::rigid(project)));
                let path = if crate::drawing_view::paper_arc_fits(&seg) {
                    vec![seg]
                } else {
                    let mut chords = Vec::new();
                    crate::drawing_view::flatten_paper_arc(seg, request.chord_mm, &mut chords);
                    chords
                };
                Item::Stroke { path, closed: false, width_mm: visible_width, pattern: None }
            })
            .collect());
    }

    // The cut material itself ends at each leg. Bodies shown whole can
    // obscure these edges. Clip their display curves as the view clips sketch curves.
    let chord = request.chord_mm / frame.scale().factor();
    let placed = mesh_lines::placed(s, &set.state, |b| occluders.contains(b.name.as_str()), CMD)?;
    let scene =
        mesh_lines::prepare_placed(&placed, CMD, chord, Ask { tangent_edges: false, sources: false, tangent_joins: false }, |e| e.to_string())?;
    let mut parts = Vec::with_capacity(edges.len());
    let mut points_left = MAX_RECORDS;
    for (plane, edge) in edges {
        let points = edge.polyline(chord);
        points_left = points_left.checked_sub(points.len()).ok_or_else(|| bad(CMD, "the wall outlines exceed the drawing record limit"))?;
        parts.push(Part { points: points.into_iter().map(|p| plane.to_world(p)).collect(), closed: false, on_top: false });
    }
    let projection = mesh_lines::drawing(&scene, &parts, &View::orthographic(&frame.basis())).map_err(|e| bad(CMD, e.to_string()))?;
    Ok(projection
        .sketch
        .into_iter()
        .filter(|run| !run.hidden || request.hidden)
        .map(|run| {
            let (kind, pen) = if run.hidden { (LineKind::Hidden, Pen::Hidden) } else { (LineKind::Visible, Pen::Visible) };
            let path = run
                .points
                .windows(2)
                .filter_map(|pair| {
                    let &[a, b] = pair else { return None };
                    Some(frame.seg_to_paper(&Seg2::Line { a, b }))
                })
                .collect();
            let pattern = kind.dashes_mm(group).map(|d| Dashes { lengths_mm: d.to_vec(), phase_mm: 0.0 });
            Item::Stroke { path, closed: false, width_mm: pens.width_mm(pen), pattern }
        })
        .collect())
}

/// A detail view's border: its `window`'s outline, thin, as its parent draws it.
fn window_outline(window: &Shape, pens: Pens) -> Item {
    Item::Stroke { path: window.path(), closed: true, width_mm: pens.width_mm(Pen::Dimension), pattern: None }
}

/// `group`'s items cut to `window`, one at a time ([`solidcraft_geom::paper::clip::clipped`]), and
/// for each part the line of `drew` its item drew.
fn cut_to_window(group: &Group, drew: &[Option<usize>], window: &Shape) -> std::result::Result<(Group, Vec<Option<usize>>), String> {
    let clip = detail_window::to_clip(*window);
    let mut items = Vec::with_capacity(group.items.len());
    let mut owners = Vec::with_capacity(drew.len());
    for (at, item) in group.items.iter().enumerate() {
        let one = Group { object: group.object, kind: group.kind, items: vec![item.clone()] };
        let cut = solidcraft_geom::paper::clip::clipped(&one, &clip).map_err(|e| format!("its region can't be cut: {e}"))?;
        owners.extend(std::iter::repeat_n(drew.get(at).copied().flatten(), cut.items.len()));
        items.extend(cut.items);
    }
    Ok((Group { items, ..group.clone() }, owners))
}

/// Cut every stroke, solid or dashed, at the break lines and move each retained run with its side
/// of the breaks, preserving source indices: straight lines and circular arcs exactly, other curves
/// as chords within `chord_mm` on paper ([`solidcraft_feature_drawing::view_break::stroke`]). Each
/// retained run stays one stroke, so a dashed line keeps its dashes. The break marks span the solid
/// outline only.
fn cut_to_breaks(
    group: &Group,
    drew: &[Option<usize>],
    frame: &ViewFrame,
    map: &solidcraft_geom::drawing_break::BreakMap,
    pens: Pens,
    chord_mm: f64,
) -> std::result::Result<(Group, Vec<Option<usize>>), String> {
    use solidcraft_feature_drawing::view_break;
    let mut items = Vec::new();
    let mut owners = Vec::new();
    let (mut retained, mut cut_points) = (Vec::new(), Vec::new());
    // Bounds the work, and what is kept to a paper scene's records, so the simplification after
    // the cut never starts on more than a view can hold.
    let mut left = view_break::MAX_CUT_WORK;
    let mut kept_segments = 0usize;
    for (at, item) in group.items.iter().enumerate() {
        let Item::Stroke { path, closed, width_mm, pattern } = item else {
            return Err("not supported yet: a broken view must contain only strokes".into());
        };
        let cut = view_break::stroke(frame, map, path, chord_mm, &mut left).map_err(|e| e.to_string())?;
        // A hidden (dashed) line is cut like any other, but only the outline's solid strokes say
        // where the break lines cross it.
        if pattern.is_none() {
            retained.extend(cut.outline);
            cut_points.extend(cut.cut_points);
        }
        let closed = *closed && cut.ends_at_start;
        for run in cut.runs {
            kept_segments = kept_segments.saturating_add(run.len());
            if kept_segments > MAX_RECORDS {
                return Err(format!("a broken view has more than {MAX_RECORDS} retained segments"));
            }
            items.push(Item::Stroke { path: run, closed, width_mm: *width_mm, pattern: pattern.clone() });
            owners.push(drew.get(at).copied().flatten());
        }
    }
    if retained.is_empty() {
        return Err("the breaks remove the whole view".into());
    }
    for marker in view_break::cut_end_markers(frame, map, &retained, &cut_points).map_err(|e| e.to_string())? {
        items.push(Item::Stroke { path: view_break::zigzag(marker), closed: false, width_mm: pens.width_mm(Pen::Visible), pattern: None });
        owners.push(None);
    }
    Ok((Group { object: group.object, kind: group.kind, items }, owners))
}

/// Validate the actual candidate projection before saving a view's break.
/// Source updates are checked again by the normal scene renderer.
pub fn validate_broken_view(s: &Session, candidate: &Drawing, id: u64) -> Result<()> {
    const COMMAND: &str = "drawing.view.break";
    let view = drawn_view(s, candidate, id).map_err(|e| bad(COMMAND, e.to_string()))?;
    let Some(definition) = &view.breaks else { return Ok(()) };
    if !view.overlays.value.is_empty() {
        return Err(bad(COMMAND, "not supported yet: overlays on a broken view"));
    }
    let map = definition.map(view.scale.value).map_err(|e| bad(COMMAND, e.to_string()))?;
    let mut sessions = ViewSessions::new(s);
    let choice = sessions.choice(&view);
    // Normal interactive clicks reuse the provider's source projection. Comparing the complete
    // original choices and world-state pointer prevents a stale model or visibility edit reusing it.
    if choice.is_placed()
        && s.pending_moves.is_empty()
        && s.drawing_scenes.drawing == Some(candidate.id)
        && let Some(entry) = s.drawing_scenes.views.get(&id)
    {
        let mut source = view.clone();
        source.view.breaks = entry.view.breaks.clone();
        let current = s.cached_world_state().is_some_and(|state| s.drawing_scenes.fresh(id, &state, &source));
        let original = if entry.view.breaks.is_some() { entry.drawn.unbroken.as_ref() } else { entry.drawn.group.as_ref() };
        if current
            && entry.drawn.status == Status::Drawn
            && let (Some(original), Some(frame)) = (original, entry.drawn.frame.as_ref())
        {
            let chord_mm = entry.drawn.chord_mm.unwrap_or(CHORD_MM);
            let (cut, _) = cut_to_breaks(original, &[], frame, &map, view.pens(), chord_mm).map_err(|why| bad(COMMAND, why))?;
            // What `draw` refuses after the cut is refused here too, so a saved break never draws as failed.
            let cut = if cut.records() > MAX_RECORDS { simplify_view_group(&cut, chord_mm) } else { cut };
            if cut.records() > MAX_RECORDS {
                return Err(bad(COMMAND, format!("its lines are more than a paper scene's {MAX_RECORDS} records: choose a smaller scale")));
            }
            return Ok(());
        }
    }
    // Programmatic calls need no open sheet. With no current provider entry, project once; the
    // normal renderer repeats these checks after every later source edit.
    let (from, failing) = sessions.drawing(&choice).map_err(|why| bad(COMMAND, why.to_string()))?;
    let shown = crate::drawing_view::shown(from);
    let drawn = draw(from, failing, &shown, &[], &PreparedBodies::default(), None, id, &view);
    match drawn.status {
        Status::Drawn => Ok(()),
        status => Err(bad(COMMAND, status.reason().unwrap_or_else(|| "the broken view has no drawable source".into()))),
    }
}

/// A section view's hatching as paper items: each filled body's cut faces painted solid, then each
/// other body's hatch lines, thin, each its own stroke; with how many hatch lines each body of
/// `hatched` drew, in its order. A detail of a section view (#30348) keeps only what lies in its
/// `window`: each hatch line cut to it, and each filled cut face to its part inside, by the
/// kernel's region boolean, since a fill can't be clipped where it crosses the window's edge.
/// With a `section_outline` weight (#25625), each cut face's outline follows, a closed stroke at
/// that width round each of its loops (cut to the `window` as the hatch lines are): under the view's
/// own edges, which it shows past on each side.
fn hatch_items(
    hatched: &[crate::drawing_view::BodyHatch],
    pens: Pens,
    window: Option<&Shape>,
) -> std::result::Result<(Vec<Item>, Vec<usize>), String> {
    let width_mm = pens.width_mm(Pen::Hatching);
    let regions: Vec<Region2> = hatched.iter().filter(|h| h.filled).flat_map(|h| h.regions.iter().cloned()).collect();
    let strokes = |h: &crate::drawing_view::BodyHatch| -> Vec<Item> {
        h.strokes.iter().map(|seg| Item::Stroke { path: vec![*seg], closed: false, width_mm, pattern: None }).collect()
    };
    let outlines: Vec<Item> = match pens.weights.section_outline {
        None => Vec::new(),
        Some(weight) => {
            let loops = hatched.iter().flat_map(|h| &h.regions).flat_map(|region| std::iter::once(&region.outer).chain(&region.holes));
            let rings = loops.filter(|ring| !ring.segs.is_empty());
            rings.map(|ring| Item::Stroke { path: ring.segs.clone(), closed: true, width_mm: weight.get(), pattern: None }).collect()
        }
    };
    let Some(window) = window else {
        let counts = hatched.iter().map(|h| h.strokes.len()).collect();
        let items = regions.into_iter().map(|region| Item::Fill { region }).chain(hatched.iter().flat_map(strokes)).chain(outlines).collect();
        return Ok((items, counts));
    };
    let fills = if regions.is_empty() {
        Vec::new()
    } else {
        // The window's path runs anticlockwise, as an outer loop does.
        let inside = Region2 { outer: Loop2 { segs: window.path() }, holes: Vec::new() };
        solidcraft_kernel::planar_regions_boolean(&regions, &[inside], solidcraft_kernel::BoolOp::Intersect, HATCH_CUT_TOLERANCE_MM)
            .map_err(|e| format!("its hatching can't be cut to its region: {e}"))?
    };
    let clip = detail_window::to_clip(*window);
    let mut items: Vec<Item> = fills.into_iter().map(|region| Item::Fill { region }).collect();
    let mut counts = Vec::with_capacity(hatched.len());
    // Each body's lines are cut on their own, so its count is what the region kept of it.
    for h in hatched {
        let lines = Group { object: 0, kind: ObjectKind::View, items: strokes(h) };
        let kept = solidcraft_geom::paper::clip::clipped(&lines, &clip).map_err(|e| format!("its region can't be cut: {e}"))?.items;
        counts.push(kept.len());
        items.extend(kept);
    }
    if !outlines.is_empty() {
        let rings = Group { object: 0, kind: ObjectKind::View, items: outlines };
        items.extend(solidcraft_geom::paper::clip::clipped(&rings, &clip).map_err(|e| format!("its region can't be cut: {e}"))?.items);
    }
    Ok((items, counts))
}

/// How near, in paper millimetres, a filled cut face's edge and a detail window's edge count as one
/// where the face is cut to the window.
const HATCH_CUT_TOLERANCE_MM: f64 = 1e-6;

/// Flat pattern view `id`, drawing as `view` does, of its body's flat `of` ([`crate::drawing_view::flat`]):
/// centred on the view as [`draw`]'s lines are. Its lines name no body, so nothing is picked on them.
/// A detail of a flat pattern view (#35304) draws the same, cut to its window as [`draw`]'s are, with
/// the bend notes that lie wholly inside it.
fn draw_flat(s: &Session, id: u64, view: &DrawnView, of: &FlatOf) -> Drawn {
    let flat = crate::drawing_view::flat(s, of, view.rotation, CMD);
    let placing = crate::drawing_view::flat_measured(&flat);
    let boundary = crate::drawing_view::placed(view, placing, Vec2::ZERO, CMD).ok().map(|placed| placed.boundary);
    let none = |status| Drawn {
        group: None,
        status,
        stats: None,
        boundary,
        plane_box: None,
        unbroken: None,
        frame: None,
        middle: Vec2::ZERO,
        owners: None,
        why: None,
        uncut_bodies: None,
        tessellation_failure: None,
        hatches: Vec::new(),
        unhatched: Vec::new(),
        chord_mm: None,
        fonts: Vec::new(),
        holes: Holes::default(),
        cuts_nothing: false,
    };
    if let Some(why) = crate::drawing_view::not_drawable_flat(view) {
        return none(Status::Failed(why.into()));
    }
    let flat = match flat {
        Ok(flat) => flat,
        Err(e) => return none(Status::Failed(reason(e))),
    };
    let frame = match crate::drawing_view::view_frame(view, &flat.extents(), Vec2::ZERO, CMD) {
        Ok(frame) => frame,
        Err(e) => return none(Status::Failed(reason(e))),
    };
    let window = view.detail.map(|region| crate::drawing_view::detail_window(&region, &frame));
    let mut group = crate::drawing_view::flat_group(&flat, &frame, id, view.pens());
    if let Some(window) = &window {
        group = match cut_to_window(&group, &[], window) {
            Ok((cut, _)) => cut,
            Err(e) => return none(Status::Failed(e)),
        };
        if view.border {
            group.items.push(window_outline(window, view.pens()));
        }
    }
    // Its bend notes, written along their bend lines as the flat DXF writes them.
    let mut fonts = Vec::new();
    if let Some(noted) = &view.bend_notes {
        let lettering = PaperFonts::new(&noted.font, &noted.language, true);
        let (items, used) = crate::drawing_view::bend_note_items(&flat, &frame, &noted.notes, &lettering, window.as_ref());
        group.items.extend(items);
        fonts = used;
    }
    if group.records() > MAX_RECORDS {
        return none(Status::Failed(format!("its lines are more than a paper scene's {MAX_RECORDS} records: choose a smaller scale")));
    }
    // Its perforations' holes (#38911), which join the sheet after everything else on it.
    let holes = match crate::cmd::flat_perforation(s, Some(&of.body), CMD) {
        Ok(holes) => holes,
        Err(e) => return none(Status::Failed(reason(e))),
    };
    // A detail draws those in its region.
    let holes = match view.detail {
        Some(region) => crate::drawing_view::holes_near(holes, of, view.rotation, &region.shape().bounds()),
        None => holes,
    };
    let mut count = holes.len();
    let mut circles = (!holes.is_empty() && crate::drawing_view::holes_fit(group.records(), holes.len())).then(|| {
        let items = crate::drawing_view::hole_items(&holes, of, view.rotation, &frame, view.pens());
        Group { object: id, kind: ObjectKind::View, items }
    });
    if let (Some(whole), Some(window)) = (&circles, &window) {
        let each: Vec<Option<usize>> = (0..whole.items.len()).map(Some).collect();
        let (cut, mut kept) = match cut_to_window(whole, &each, window) {
            Ok(cut) => cut,
            Err(e) => return none(Status::Failed(e)),
        };
        // The window's edge can leave one hole in several parts, which follow one another.
        kept.dedup();
        count = kept.len();
        circles = Some(cut);
    }
    Drawn {
        group: Some(Arc::new(group)),
        status: Status::Drawn,
        stats: None,
        boundary,
        plane_box: None,
        unbroken: None,
        frame: Some(frame),
        middle: flat.model.center(),
        owners: None,
        why: None,
        uncut_bodies: None,
        tessellation_failure: None,
        hatches: Vec::new(),
        unhatched: Vec::new(),
        chord_mm: Some(CHORD_MM),
        fonts,
        holes: Holes { count, circles: circles.map(Arc::new) },
        cuts_nothing: false,
    }
}

/// Why a sheet leaves out a dimension or a note whose view it doesn't draw.
pub(crate) const NOT_DRAWN: &str = "its view isn't drawn";
/// Why a sheet leaves out a dimension that measures something its view has no place to draw.
pub(crate) const NO_PLACE: &str = "what it measures has no place to draw on its view";

/// `records` (each its id and its view's) of `d` as `read` gives them: each on the session its view
/// draws from in `sessions` ([`ViewSessions::read_on`]), or with none, all on `s`, which is then the
/// one view's own session (a job's copy).
fn read_with<T>(
    s: &Session,
    sessions: Option<&mut ViewSessions>,
    d: &Drawing,
    records: &[(u64, u64)],
    read: impl Fn(&solidcraft_doc::Document, &solidcraft_doc::Model, &Drawing, &[u64]) -> solidcraft_doc::Result<Vec<T>>,
) -> solidcraft_doc::Result<Vec<T>> {
    match sessions {
        Some(sessions) => sessions.read_on(d, records, read),
        None => read(&s.doc, &s.model, d, &records.iter().map(|(id, _)| *id).collect::<Vec<_>>()),
    }
}

/// How far view `view` of `d` is turned on its sheet, in degrees anticlockwise (#13044): what is
/// placed on it, its dimensions and its sketches, turns with it. A turn is the view's own, never its
/// parent's; a view not in `d` has none.
fn view_turn(d: &Drawing, view: u64) -> f64 {
    d.view(view).map_or(0.0, |view| view.rotation)
}

/// The records of `wanted` read once, each by its kind on the session its view draws from
/// ([`read_with`]), each drawn through its view's frame (`None`: its view isn't drawn), in its line
/// group, clear of what its view draws (`shape`, as an ordinate set keeps), in `wanted`'s order. A
/// record that can't be read says so instead.
fn draw_dimensions<'a>(
    s: &Session,
    mut sessions: Option<&mut ViewSessions>,
    d: &Drawing,
    wanted: &[Annotation],
    frame: impl Fn(u64) -> Option<(ViewFrame, Pens)>,
    shape: impl Fn(u64) -> ViewShape<'a>,
    wait: bool,
) -> Vec<DrawnDimension> {
    let records: Vec<&Arc<Dimension>> = wanted.iter().filter_map(|a| if let Annotation::Dimension(r) = a { Some(r) } else { None }).collect();
    let notes: Vec<&Arc<Note>> = wanted.iter().filter_map(|a| if let Annotation::Note(n, _) = a { Some(n) } else { None }).collect();
    let balloons: Vec<&Arc<Balloon>> = wanted.iter().filter_map(|a| if let Annotation::Balloon(b) = a { Some(b) } else { None }).collect();
    let on: Vec<(u64, u64)> = records.iter().map(|record| (record.id, record.view)).collect();
    let read = read_with(s, sessions.as_deref_mut(), d, &on, solidcraft_doc::Document::resolve_dimensions);
    let lettering = PaperFonts::new(&d.font, &d.language, wait);
    let text_direction = crate::drawing_dimension_paper::TextDirection::of(d);
    let mut noted = drawn_notes(s, sessions.as_deref_mut(), d, &notes, &frame, &lettering).into_iter();
    let mut ballooned = drawn_balloons(s, sessions, d, &balloons, &frame, &lettering).into_iter();
    let one = |at: usize, record: &Arc<Dimension>| match read.as_ref().map(|all| all.get(at)) {
        Ok(Some(resolved)) => {
            // On a view that draws none of the model's edges, only one that measures its flat has a place to draw.
            let flat = record.kind.flat_body().is_some();
            let placed = flat || crate::drawing_view::no_model_edges(d, record.view).is_none();
            let rotation = view_turn(d, record.view);
            let paper = frame(record.view).filter(|_| placed).and_then(|(frame, lines)| {
                let breaks = d.view(record.view)?.break_map(frame.scale()).ok()?;
                crate::drawing_dimension_paper::paper_group(
                    record,
                    resolved,
                    &frame,
                    rotation,
                    breaks.as_ref(),
                    lines,
                    d.dimension_ends(record),
                    text_direction,
                    &lettering,
                    shape(record.view),
                    crate::drawing_dimension_paper::text_height_mm(d, record),
                )
            });
            let neighbours = if keeps_off_views(record) { shape(record.view).neighbours.to_vec() } else { Vec::new() };
            let drawn = |group, fonts, why, pending, layout| DrawnDimension {
                dimension: record.id,
                view: record.view,
                kind: ObjectKind::Dimension,
                row: None,
                status: resolved.status.clone(),
                group,
                fonts,
                why,
                pending,
                tip_mm: None,
                layout,
                neighbours: neighbours.clone(),
            };
            match paper {
                Some(paper) => drawn(Some(Arc::new(paper.group)), paper.fonts, paper.why, paper.pending, paper.layout),
                None => {
                    let nothing = !placed || (!resolved.points.is_empty() && frame(record.view).is_some());
                    drawn(None, Vec::new(), nothing.then(|| NO_PLACE.to_string()), false, Default::default())
                }
            }
        }
        Ok(None) | Err(_) => {
            let status = dimension::Status::Unmeasurable(format!("dimension {} can't be read", ids::encode(record.id)));
            let kind = ObjectKind::Dimension;
            DrawnDimension {
                dimension: record.id,
                view: record.view,
                kind,
                row: None,
                status,
                group: None,
                fonts: Vec::new(),
                why: None,
                pending: false,
                tip_mm: None,
                layout: Default::default(),
                neighbours: Vec::new(),
            }
        }
    };
    // Each dimension by its place among the dimensions read, each note and balloon in turn.
    let (mut lines, mut at) = (Vec::with_capacity(wanted.len()), 0);
    for record in wanted {
        match record {
            Annotation::Dimension(record) => {
                lines.push(one(at, record));
                at += 1;
            }
            Annotation::Note(..) => lines.extend(noted.next()),
            Annotation::Balloon(_) => lines.extend(ballooned.next()),
        }
    }
    lines
}

/// Whether `record` is laid out to keep off the other views on its sheet: an ordinate set.
fn keeps_off_views(record: &Dimension) -> bool {
    matches!(record.kind, DimensionKind::Ordinate { .. })
}

/// The dimensions, notes and balloons of `d` a sheet shows as they last were, by id with their kind:
/// those of each view out of date (`stale_views`), as their view is, then `up_to_date`, those of the
/// views up to date that were read from another record, model, drawing of their view, lettering or
/// revision ([`Cache::stale_dimensions`]).
fn out_of_date_annotations(d: &Drawing, stale_views: &[u64], up_to_date: impl IntoIterator<Item = (u64, ObjectKind)>) -> Vec<(u64, ObjectKind)> {
    let held = dimensions_on(d, stale_views.iter().copied()).into_iter().map(|record| (record.id(), record.kind()));
    held.chain(up_to_date).collect()
}

/// `notes`, each on its view (`frame`, as [`draw_dimensions`] gives it), read once, as dimensions are
/// ([`read_with`]): its text with its fields read for its view's sheet, and its leader to where it
/// points now, through the view's frame. A note whose view isn't drawn has no lines; one that can't
/// be read says so.
fn drawn_notes(
    s: &Session,
    sessions: Option<&mut ViewSessions>,
    d: &Drawing,
    notes: &[&Arc<Note>],
    frame: &impl Fn(u64) -> Option<(ViewFrame, Pens)>,
    lettering: &PaperFonts,
) -> Vec<DrawnDimension> {
    if notes.is_empty() {
        return Vec::new();
    }
    let on: Vec<(u64, u64)> = notes.iter().map(|note| (note.id, note.anchor.view().unwrap_or_default())).collect();
    let mut sessions = sessions;
    let read = read_with(s, sessions.as_deref_mut(), d, &on, solidcraft_doc::Document::resolve_notes);
    // A hardware callout says what its hole's record says on the design its view draws.
    let callouts: Vec<Option<String>> = notes
        .iter()
        .map(|note| {
            note.hardware.as_ref()?;
            let from = sessions.as_deref_mut()?.of_view(d, note.anchor.view()?);
            Some(note_text(s, from, d, note, &mut Tree::new(&s.doc, &s.model.state())))
        })
        .collect();
    let state = s.model.state();
    let mut tree = Tree::new(&s.doc, &state);
    let one = |at: usize, note: &Arc<Note>, tree: &mut Tree<'_>| {
        let view = note.anchor.view().unwrap_or_default();
        let unread = || dimension::Status::Unmeasurable(format!("note {} can't be read", ids::encode(note.id)));
        let resolved = read.as_ref().ok().and_then(|all| all.get(at));
        let status = resolved.map_or_else(unread, |r| r.anchor.status.clone());
        let base = DrawnDimension {
            dimension: note.id,
            view,
            kind: ObjectKind::Note,
            row: None,
            status,
            group: None,
            fonts: Vec::new(),
            why: None,
            pending: false,
            tip_mm: None,
            layout: Default::default(),
            neighbours: Vec::new(),
        };
        // A leader on a view that draws none of the model's edges has no place to end.
        if note.paths().next().is_some() && crate::drawing_view::no_model_edges(d, view).is_some() {
            return DrawnDimension { why: Some(NO_PLACE.to_string()), ..base };
        }
        let (Some(resolved), Some((frame, group))) = (resolved, frame(view)) else { return base };
        let text = callouts.get(at).cloned().flatten().unwrap_or_else(|| note_text(s, s, d, note, tree));
        let tips = crate::drawing_note_paper::note_tips(s, d, note, resolved, &frame, "drawing.scene");
        // Centred on the view, as its frame is: the scene moves it to the view's centre.
        let end = d.sheet_of(&note.anchor).map(|at| d.sheet_terminator(at)).unwrap_or_default();
        let paper = crate::drawing_note_paper::note_group(note, &text, &tips, group.width_mm(Pen::Dimension), end, lettering);
        DrawnDimension {
            group: Some(Arc::new(paper.group)),
            fonts: paper.fonts,
            why: paper.why,
            pending: paper.pending,
            layout: paper.layout,
            ..base
        }
    };
    notes.iter().enumerate().map(|(at, note)| one(at, note, &mut tree)).collect()
}

/// The same callout for inspection, preview and plot. A joint uses words, without a standard symbol.
pub(crate) fn callout_text(s: &Session, d: &Drawing, note: &Note) -> Option<String> {
    use solidcraft_doc::drawing::note::JointKind;
    let Some(kind) = note.joint else { return crate::drawing_hardware_callout::text(s, d, note) };
    let [Part::Text(reference)] = note.content.0.as_slice() else { return None };
    let id = match kind {
        JointKind::Folded => "drawing.paper.callout.folded_seam",
        JointKind::Pressed => "drawing.paper.callout.pressed_joint",
    };
    Some(format!("{} {reference}", crate::paper_words::word(d.words_language(), id)))
}

/// What `note` of `d` says on its sheet now, as the sheet sets it: a hardware callout what its hole's
/// record says now on `from`, the design its view draws (lost, the text it had); any other note its
/// content, its fields read for its sheet.
fn note_text(s: &Session, from: &Session, d: &Drawing, note: &Note, tree: &mut Tree<'_>) -> String {
    callout_text(from, d, note).unwrap_or_else(|| {
        d.sheet_of(&note.anchor).and_then(|at| title_block_text::read(s, tree, d, at, std::iter::once(&note.content)).pop()).unwrap_or_default()
    })
}

/// `balloons`, each on its view (`frame`, as [`draw_dimensions`] gives it), read once, their edges
/// as dimensions are ([`read_with`]): their rows by the one rule `drawing.balloon.inspect` reads them
/// by ([`balloon_rows`]), and each one's leader to its edge's middle now, through the view's
/// frame. One with no row has an empty circle and says why; one whose view isn't drawn has no lines;
/// one that can't be read says so.
fn drawn_balloons(
    s: &Session,
    sessions: Option<&mut ViewSessions>,
    d: &Drawing,
    balloons: &[&Arc<Balloon>],
    frame: &impl Fn(u64) -> Option<(ViewFrame, Pens)>,
    lettering: &PaperFonts,
) -> Vec<DrawnDimension> {
    if balloons.is_empty() {
        return Vec::new();
    }
    let on: Vec<(u64, u64)> = balloons.iter().map(|balloon| (balloon.id, balloon.view)).collect();
    let read = read_with(s, sessions, d, &on, solidcraft_doc::Document::resolve_balloons);
    let records: Vec<&Balloon> = balloons.iter().map(|balloon| balloon.as_ref()).collect();
    let rows = balloon_rows(d, &records, |source| s.source_design(d, source));
    let one = |(at, (balloon, row)): (usize, (&Balloon, RowRead))| {
        let unread = || dimension::Status::Unmeasurable(format!("balloon {} can't be read", ids::encode(balloon.id)));
        let resolved = read.as_ref().ok().and_then(|all| all.get(at));
        let status = resolved.map_or_else(unread, |r| r.status.clone());
        let (view, why) = (balloon.view, row_why(&row));
        let kind = ObjectKind::Balloon;
        let base = DrawnDimension {
            dimension: balloon.id,
            view,
            kind,
            row: None,
            status,
            group: None,
            fonts: Vec::new(),
            why,
            pending: false,
            tip_mm: None,
            layout: Default::default(),
            neighbours: Vec::new(),
        };
        // Its leader ends on the model, which a view that draws none of its edges has no place for.
        if crate::drawing_view::no_model_edges(d, view).is_some() {
            return DrawnDimension { row: Some(row), why: Some(NO_PLACE.to_string()), ..base };
        }
        let (Some(resolved), Some((frame, group))) = (resolved, frame(view)) else { return DrawnDimension { row: Some(row), ..base } };
        let tip = balloon.tip.map(Vec2::from).or_else(|| resolved.point.map(|p| frame.to_paper(p)));
        // Centred on the view, as its frame is: the scene moves it to the view's centre.
        let paper =
            crate::drawing_balloon_paper::balloon_group(balloon, row.item(), tip, group.width_mm(Pen::Dimension), d.view_terminator(view), lettering);
        let why = base.why.clone().or(paper.why);
        DrawnDimension {
            row: Some(row),
            group: Some(Arc::new(paper.group)),
            fonts: paper.fonts,
            why,
            pending: paper.pending,
            tip_mm: tip,
            layout: paper.layout,
            ..base
        }
    };
    records.into_iter().zip(rows).enumerate().map(one).collect()
}

/// Why a balloon shows no number, in a sentence: none when it has one.
pub(crate) fn row_why(row: &RowRead) -> Option<String> {
    let why = match row {
        RowRead::Item { .. } => return None,
        RowRead::NoList(choices) if choices.is_empty() => "it has no parts list to read",
        RowRead::NoList(_) => "it names no parts list, and its sheet and drawing have more than one",
        RowRead::Unlisted { why: Unlisted::NotFound, .. } => "its parts list can't be read for its part",
        RowRead::Unlisted { why: Unlisted::Reference, .. } => "it points at a reference, which no parts list counts",
        RowRead::Unlisted { why: Unlisted::NoRow, .. } => "its parts list has no row for its part",
        RowRead::Unread { why, .. } => return Some(format!("its parts list can't be read: {why}")),
    };
    Some(why.to_string())
}

/// A note or a revision tag on a sheet (its group's kind says which), set with the sheet's title
/// block: it reads no model, so it is set again only when the sheet's text is ([`Assembled::reads`]).
#[derive(Clone, Debug, PartialEq)]
struct SheetText {
    object: u64,
    group: Group,
    fonts: Vec<Font>,
    why: Option<String>,
    /// The view a placed symbol's text is drawn from, its group and boxes centred on it; none for
    /// what is drawn from the sheet's corner.
    view: Option<u64>,
    /// Its text's boxes, as its group is placed ([`crate::drawing_dimension_paper::Layout::text_boxes`]).
    boxes: Vec<[Vec2; 4]>,
}

/// The note `params` (as `drawing.note.add` takes them, on a sheet, a view, an edge or a corner)
/// would add, alone on its sheet and drawn exactly as the sheet will draw it once placed: the same
/// group, in the drawing's lettering, at its paper size. A note on a sheet is set as the sheet sets
/// its text ([`sheet_texts`]). One on a view is read as the sheet reads it and laid out by the one
/// function `drawing.note.inspect` lays it out by ([`crate::cmd::note_alone_on_view`]): through its
/// view's frame, its leaders ending where they point now, moved to the view's centre. Refused as the
/// add refuses it, or in the sheet's words when its view isn't drawn or its text waits for a font.
/// Added on a copy of the session, so nothing is added and no undo step made. What the Note tool
/// previews while the note follows the pointer.
pub fn note_preview_scene(s: &Session, params: &serde_json::Value) -> Result<Scene> {
    const ADD: &str = "drawing.note.add";
    // A note on a sheet reads no view, so the page's are not looked at for it: telling whether they are
    // still current places the whole design when nothing has placed it yet.
    let on_sheet = params.get("anchor").and_then(|anchor| anchor.get("sheet")).is_some();
    let mut copy = if on_sheet { s.scratch() } else { s.scratch_for_preview() };
    let reply = copy.execute(ADD, params)?;
    let id = reply["note"].as_str().and_then(ids::decode).ok_or_else(|| bad(ADD, "the note wasn't added"))?;
    let d = copy.drawing(ADD)?.clone();
    let note = d.notes.by_id(id).ok_or_else(|| bad(ADD, "the note wasn't added"))?;
    if let Anchor::Sheet(sheet) = note.anchor {
        return sheet_text_scene(&copy, &d, ADD, sheet, id).map(|(scene, _)| scene);
    }
    let view = note.anchor.view().ok_or_else(|| bad(ADD, "the note is on no sheet and no view"))?;
    // Read as the sheet reads a note on a view ([`drawn_notes`]), on the copy it was added to.
    let read = ViewSessions::new(&copy).read_on(&d, &[(id, view)], Document::resolve_notes).map_err(|e| bad(ADD, e.to_string()))?;
    let resolved = read.into_iter().next().ok_or_else(|| bad(ADD, "the note wasn't read"))?;
    let state = copy.model.state();
    let mut views = ViewSessions::new(&copy);
    let text = note_text(&copy, views.of_view(&d, view), &d, note, &mut Tree::new(&copy.doc, &state));
    crate::cmd::note_alone_on_view(&copy, &d, note, &resolved, &text, view).map(|(.., scene)| scene).map_err(|why| bad(ADD, why))
}

/// The revision tag `params` (as `drawing.revision.tag.add` takes them) would add, alone on its
/// sheet and drawn exactly as the sheet will draw it once placed, as [`note_preview_scene`] draws a
/// note. What the Revision Tag tool previews under the pointer; and whether its text still waits for
/// a font to fall back to, so the preview is not yet the tag as it will be drawn.
pub fn revision_tag_preview_scene(s: &Session, params: &serde_json::Value) -> Result<(Scene, bool)> {
    const ADD: &str = "drawing.revision.tag.add";
    let mut copy = s.scratch();
    let reply = copy.execute(ADD, params)?;
    let id = reply["tag"].as_str().and_then(ids::decode).ok_or_else(|| bad(ADD, "the tag wasn't added"))?;
    let d = copy.drawing(ADD)?.clone();
    let sheet = d.revision_tag(id).map(|tag| tag.sheet).ok_or_else(|| bad(ADD, "the tag wasn't added"))?;
    sheet_text_scene(&copy, &d, ADD, sheet, id)
}

/// Text `object` of sheet `sheet` (a note or a revision tag just added to `s`'s copy for `cmd`),
/// alone on a scene of its sheet's size, as [`sheet_texts`] sets it; and whether a text waits for
/// a font.
fn sheet_text_scene(s: &Session, d: &Drawing, cmd: &str, sheet: u64, object: u64) -> Result<(Scene, bool)> {
    let size = sheet_of(d, sheet)?.sheet.size_mm().map_err(|e| bad(cmd, e.to_string()))?;
    let lettering = Lettering::of(s, d);
    let (texts, waiting) = sheet_texts(s, d, sheet, &lettering, false);
    let text = texts.into_iter().find(|text| text.object == object).ok_or_else(|| bad(cmd, "what was added wasn't drawn"))?;
    let mut scene = Scene::new(size, vec![text.group]);
    scene.add_fonts(text.fonts);
    Ok((scene, waiting))
}

/// The notes on sheet `sheet` of `d`, by id, each with its fields read for that sheet, then its
/// revision tags, in the drawing's order, all set in `lettering` in its line group's thin lines; and
/// whether a text waits for a font to fall back to, which only the window's sheet leaves to the
/// search's thread (`wait` false).
fn sheet_texts(s: &Session, d: &Drawing, sheet: u64, lettering: &Lettering, wait: bool) -> (Vec<SheetText>, bool) {
    let on: Vec<&Arc<Note>> = d.notes.iter().filter(|note| note.anchor == Anchor::Sheet(sheet)).collect();
    let tags: Vec<_> = d.revisions.tags().iter().filter(|tag| tag.sheet == sheet).collect();
    // The placed symbols with a text, each with what its texts say there.
    let lettered: Vec<SymbolMark> = symbols_on(d, sheet).into_iter().filter(|mark| mark.symbol.texts().next().is_some()).collect();
    let Some(at) = d.sheets.iter().position(|one| one.id == sheet).filter(|_| !on.is_empty() || !tags.is_empty() || !lettered.is_empty()) else {
        return (Vec::new(), false);
    };
    let line_mm = sheet_note_line_mm(d, at);
    let fonts = PaperFonts::new(&lettering.font, &lettering.language, wait);
    let mut pending = false;
    let mut set = |object: u64, view: Option<u64>, paper: crate::drawing_dimension_paper::OnPaper| {
        pending |= paper.pending;
        SheetText { object, group: paper.group, fonts: paper.fonts, why: paper.why, view, boxes: paper.layout.text_boxes }
    };
    let mut texts = Vec::with_capacity(on.len() + tags.len() + lettered.len());
    if !on.is_empty() {
        let state = s.model.state();
        let read = title_block_text::read(s, &mut Tree::new(&s.doc, &state), d, at, on.iter().map(|note| &note.content));
        texts.extend(on.iter().zip(read).map(|(note, text)| {
            set(note.id, None, crate::drawing_note_paper::note_group(note, &text, &[], line_mm, d.sheet_terminator(at), &fonts))
        }));
    }
    // Each placement's texts read the sheet's fields as a note's do and its prompts from its own answers.
    for mark in &lettered {
        let state = s.model.state();
        let read = title_block_text::with_values(s, &mut Tree::new(&s.doc, &state), d, at, mark.symbol.texts(), |values| {
            let values = solidcraft_doc::drawing::fields::Values { answers: Some(&mark.placed.answers), ..*values };
            mark.symbol.texts().map(|content| values.text(content)).collect::<Vec<String>>()
        });
        texts.push(set(mark.placed.id, mark.placed.anchor.view(), symbol::text_group(&mark.placed, &mark.symbol, &read, &fonts)));
    }
    for tag in tags {
        let shows = crate::drawing_revision_paper::shows(&d.revisions, tag);
        texts.push(set(tag.id, None, crate::drawing_revision_paper::tag_group(tag, &shows, line_mm, &fonts)));
    }
    (texts, pending)
}

/// How far a view's label sits above its view's boundary, on paper.
const LABEL_GAP_MM: f64 = 2.0;

/// A view's label set on paper round its own middle ([`crate::drawing_note_paper::label_group`]), for
/// [`assemble`] to place by its view. It reads no model, so it is set with the sheet's text.
#[derive(Clone, Debug, PartialEq)]
struct SetLabel {
    view: u64,
    /// Whether it reads anything ([`Drawing::label_text`]): a section whose letter is hidden and that
    /// reads nothing else draws no label, only its cutting line.
    reads: bool,
    group: Group,
    fonts: Vec<Font>,
    half: Vec2,
    /// Where its middle sits from its view's centre: none above the view ([`label_place`]).
    offset: Option<Vec2>,
    why: Option<String>,
    /// A detail view's mark on its parent: its boundary and its letter.
    mark: Option<DetailMark>,
    /// A section view's cutting line on its parent: its points, its arrows and its letter.
    cut: Option<SectionCut>,
}

/// What a detail view draws on its parent: the outline of its region, thin, and its letter beside
/// it (ISO 128-30), as [`solidcraft_geom::drawing_detail::Detail`] places them on the parent's
/// paper.
#[derive(Clone, Debug, PartialEq)]
struct DetailMark {
    parent: u64,
    boundary: Boundary,
    scale: Scale,
    pens: Pens,
    letter: Group,
    fonts: Vec<Font>,
    half: Vec2,
}

/// What a section view draws on its parent: its cutting line through the parent's plane, an arrow
/// at each end pointing the arrows' way, and its letter past each arrow (ISO 128-30).
#[derive(Clone, Debug, PartialEq)]
struct SectionCut {
    parent: u64,
    line: CuttingLine,
    pens: Pens,
    /// None while the section's letter is hidden: the line and its arrows are still drawn (#32740).
    letter: Option<Group>,
    fonts: Vec<Font>,
    half: Vec2,
}

/// Where a detail's letter sits, from its outline's centre: up and to the right, as a reader looks
/// for it.
const MARK_DIRECTION: f64 = std::f64::consts::FRAC_PI_4;
/// The gap between a detail's outline and its letter, in paper millimetres.
const MARK_GAP_MM: f64 = 2.0;
/// The gap between a section's cutting line's arrows and their letters, past the arrows' tips, in
/// paper millimetres.
const CUT_GAP_MM: f64 = 2.0;

/// Whether `view` contributes to sheet `sheet`'s labels: it stands on the sheet, or it is a detail
/// or a section whose mark or cutting line draws on its parent there. A child moved to a sheet of
/// its own keeps its label text there, but ISO 128 puts its mark and cut on the parent wherever
/// that stands (#26730).
fn labels_on(d: &Drawing, view: &View, sheet: u64) -> bool {
    view.sheet == sheet
        || match &view.kind {
            ViewKind::Detail { parent, .. } | ViewKind::Section { parent, .. } => d.view(*parent).is_some_and(|p| p.sheet == sheet),
            _ => false,
        }
}

/// A cutting line through `points` on paper in line `group`, as ISO 128 draws a cutting plane
/// (#26788): a narrow long-dash dotted line (type 04) along the whole path, and on top of it a wide
/// piece, as wide as a visible edge, at each end and at each turn. An end's piece runs one long dash
/// of the chain along the line; a turn's piece runs half a long dash along each of its two segments.
/// No piece runs past the middle of its segment, so the pieces of a short segment never overlap.
fn cutting_line_strokes(points: &[Vec2], pens: Pens) -> Vec<Item> {
    let group = pens.group;
    let segs: Vec<Seg2> = points.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect();
    let length: f64 = segs.iter().map(Seg2::length).sum();
    let thin = pens.width_mm(Pen::SectionLine);
    let pattern = Some(crate::drawing_view::chain_line(1, group, length));
    let mut items = vec![Item::Stroke { path: segs.clone(), closed: false, width_mm: thin, pattern }];
    // The long dash of the chain above: 24 widths of the line group's narrow line.
    let long = 24.0 * LineKind::Thin.width_mm(group);
    // The ends and turns: a visible edge's width in the line group, as before line weights; with a
    // section line weight of its own, twice that weight, at most the heaviest weight a DXF holds.
    let wide = match pens.weights.section_line {
        None => LineKind::Visible.width_mm(group),
        Some(_) => (2.0 * thin).min(solidcraft_geom::paper::line::MAX_WEIGHT_MM),
    };
    // The point `along` mm from `from` towards `to`, never past the segment's middle.
    let toward = |from: Vec2, to: Vec2, along: f64| {
        let d = to - from;
        let size = (d.x * d.x + d.y * d.y).sqrt();
        let t = if size > 0.0 { (along / size).min(0.5) } else { 0.0 };
        from + d * t
    };
    let piece = |path: Vec<Seg2>| Item::Stroke { path, closed: false, width_mm: wide, pattern: None };
    let n = points.len();
    if n < 2 {
        return items;
    }
    items.push(piece(vec![Seg2::Line { a: points[0], b: toward(points[0], points[1], long) }]));
    for i in 1..n - 1 {
        let (before, at, after) = (points[i - 1], points[i], points[i + 1]);
        let a = toward(at, before, long / 2.0);
        let b = toward(at, after, long / 2.0);
        items.push(piece(vec![Seg2::Line { a, b: at }, Seg2::Line { a: at, b }]));
    }
    items.push(piece(vec![Seg2::Line { a: toward(points[n - 1], points[n - 2], long), b: points[n - 1] }]));
    items
}

/// The labels `views` of `d` draw, in their order ([`Drawing::label_text`]), set in `lettering`, with
/// the marks and cutting lines they draw on their parents; and whether a text waits for a font to
/// fall back to, which only the window's sheet leaves to the search's thread (`wait` false).
fn view_labels<'a>(d: &Drawing, views: impl Iterator<Item = &'a View>, lettering: &Lettering, wait: bool) -> (Vec<SetLabel>, bool) {
    // A section that reads nothing (its letter hidden) still draws its cutting line (#32740).
    let read = |view: &View| {
        let text = d.label_text(view.id, &|words| crate::paper_words::resolve(&lettering.language, words));
        let offset = view.label.as_ref()?.offset.map(Vec2::from);
        (text.is_some() || matches!(view.kind, ViewKind::Section { .. })).then_some((view.id, text, offset))
    };
    let texts: Vec<(u64, Option<String>, Option<Vec2>)> = views.filter_map(read).collect();
    if texts.is_empty() {
        return (Vec::new(), false);
    }
    let fonts = PaperFonts::new(&lettering.font, &lettering.language, wait);
    let cap_mm = crate::drawing_note_paper::label_cap_mm(d.gdt_standard_in_use());
    let mut pending = false;
    let mut set = |(view, text, offset): (u64, Option<String>, Option<Vec2>)| {
        let (paper, half) = crate::drawing_note_paper::label_group(view, text.as_deref().unwrap_or_default(), cap_mm, &fonts);
        pending |= paper.pending;
        let mark = detail_mark(d, view, cap_mm, &fonts);
        pending |= mark.as_ref().is_some_and(|(_, waits)| *waits);
        let cut = section_cut(d, view, cap_mm, &fonts);
        pending |= cut.as_ref().is_some_and(|(_, waits)| *waits);
        SetLabel {
            view,
            reads: text.is_some(),
            group: paper.group,
            fonts: paper.fonts,
            half,
            offset,
            why: paper.why,
            mark: mark.map(|(mark, _)| mark),
            cut: cut.map(|(cut, _)| cut),
        }
    };
    let labels = texts.into_iter().map(&mut set).collect();
    (labels, pending)
}

/// Detail view `view`'s mark on its parent, its letter set in `fonts` at `cap_mm`, and whether
/// that text waits for a font: none for any other view, or one whose letter isn't shown.
fn detail_mark(d: &Drawing, view: u64, cap_mm: f64, fonts: &PaperFonts) -> Option<(DetailMark, bool)> {
    let record = d.view(view)?;
    let ViewKind::Detail { parent, boundary, .. } = &record.kind else { return None };
    let label = record.label.as_ref().filter(|label| label.shown && label.show_letter)?;
    let resolved = d.resolve_view(view).ok()?;
    let (paper, half) = crate::drawing_note_paper::label_group(view, &label.letter, cap_mm, fonts);
    let mark = DetailMark {
        parent: *parent,
        boundary: boundary.geometry().ok()?,
        scale: resolved.scale.value,
        pens: resolved.pens(),
        letter: paper.group,
        fonts: paper.fonts,
        half,
    };
    Some((mark, paper.pending))
}

/// Section view `view`'s cutting line on its parent, its letter set in `fonts` at `cap_mm` unless it is
/// hidden, and whether that text waits for a font: none for any other view, or one whose label or
/// cutting line isn't shown.
fn section_cut(d: &Drawing, view: u64, cap_mm: f64, fonts: &PaperFonts) -> Option<(SectionCut, bool)> {
    let record = d.view(view)?;
    let ViewKind::Section { parent, line } = &record.kind else { return None };
    let label = record.label.as_ref().filter(|label| label.shown && label.show_cutting_line)?;
    let resolved = d.resolve_view(view).ok()?;
    let mut cut = SectionCut { parent: *parent, line: line.clone(), pens: resolved.pens(), letter: None, fonts: Vec::new(), half: Vec2::ZERO };
    if !label.show_letter {
        return Some((cut, false));
    }
    let (paper, half) = crate::drawing_note_paper::label_group(view, &label.letter, cap_mm, fonts);
    (cut.letter, cut.fonts, cut.half) = (Some(paper.group), paper.fonts, half);
    Some((cut, paper.pending))
}

/// Where a label `half` in size sits from its view's centre: at its `offset`, else centred over the
/// view's `boundary` and [`LABEL_GAP_MM`] above it, as ISO 128-30 puts a view's letter, and above
/// whatever of `beside` (the boxes of what is drawn for the view) it would otherwise cross (#17853).
/// Both are centred on the view, as its lines are. Lowest first, it steps over each box it would
/// cross, so it takes the lowest free place: one label rising on one line needs no search wider.
fn label_place(offset: Option<Vec2>, half: Vec2, boundary: Option<Aabb2>, beside: &[Aabb2]) -> Vec2 {
    offset.unwrap_or_else(|| {
        let boundary = boundary.unwrap_or(Aabb2 { min: Vec2::ZERO, max: Vec2::ZERO });
        let x = boundary.center().x;
        let mut under: Vec<&Aabb2> = beside.iter().filter(|b| b.min.x < x + half.x && b.max.x > x - half.x).collect();
        under.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
        let mut bottom = boundary.max.y + LABEL_GAP_MM;
        for b in under {
            if b.min.y < bottom + 2.0 * half.y && b.max.y > bottom {
                bottom = b.max.y + LABEL_GAP_MM;
            }
        }
        Vec2::new(x, bottom + half.y)
    })
}

/// Where the middle of `label` sits on the sheet, for its view centred at `centre` with `boundary`
/// round it and `beside` drawn for it (both centred on the view) ([`label_place`]).
fn label_centre(label: &SetLabel, centre: Vec2, boundary: Option<Aabb2>, beside: &[Aabb2]) -> Vec2 {
    centre + label_place(label.offset, label.half, boundary, beside)
}

/// Whether an annotation of `kind` carries text that breaks a centre mark or line crossing it when
/// the drawing's centre style breaks at text ([`CentreStyle::break_at_text`]): the one list. A
/// dimension's text breaks them whatever the style; a table is a box of cells, not text on a line.
/// A view's label and a detail's or a section's letters on its parent are all [`ObjectKind::ViewLabel`].
fn carries_text(kind: ObjectKind) -> bool {
    matches!(
        kind,
        ObjectKind::Note
            | ObjectKind::Balloon
            | ObjectKind::FeatureFrame
            | ObjectKind::DatumFeature
            | ObjectKind::ViewLabel
            | ObjectKind::PlacedSymbol
            | ObjectKind::RevisionTag
    )
}

/// The box round view `id`'s label on its sheet, for the view `placed` on it, as the sheet places
/// it ([`Assembly::add_labels`]): none when it draws no label, or while its text waits for a font to
/// fall back to (the window's fonts, which never wait). A label placed by its view keeps clear of the
/// view's own annotations, drawn here through the view's frame, each on its session in `sessions`, as
/// the sheet draws them.
pub(crate) fn label_box(s: &Session, sessions: &mut ViewSessions, d: &Drawing, id: u64, placed: &crate::drawing_view::OnSheet) -> Option<Aabb2> {
    let lettering = Lettering::of(s, d);
    let (labels, _) = view_labels(d, d.view(id).into_iter(), &lettering, false);
    let label = labels.into_iter().find(|label| !label.group.items.is_empty())?;
    let centre = d.view_centre(id).ok()?;
    let wanted = if label.offset.is_none() { dimensions_on(d, std::iter::once(id)) } else { Vec::new() };
    let beside = match d.resolve_view(id) {
        Ok(view) if !wanted.is_empty() => {
            let frame = crate::drawing_view::view_frame(&view, &placed.extents, Vec2::ZERO, CMD).ok();
            // The view's lines, as on the sheet: read only for a dimension laid out from them.
            let reads = |a: &Annotation| matches!(a, Annotation::Dimension(r) if crate::drawing_dimension_paper::reads_view_lines(&r.kind));
            let lines = if wanted.iter().any(reads) { view_shape_now(s, d, id) } else { None };
            let shape = |_| ShapeNow::shape(lines.as_ref());
            let drawn = draw_dimensions(s, Some(sessions), d, &wanted, |_| Some((frame?, view.pens())), shape, false);
            drawn.iter().filter_map(|one| Some(group_bounds(one.group.as_deref()?, &one.fonts))).collect()
        }
        _ => Vec::new(),
    };
    let boundary = Aabb2 { min: placed.boundary.min - centre, max: placed.boundary.max - centre };
    let at = label_centre(&label, centre, Some(boundary), &beside);
    Some(group_bounds(&moved(&label.group, at), &label.fonts))
}

/// How wide a note or a revision tag on sheet `at` of `d` draws its lines: its sheet's line group's
/// thin lines, or the drawing's.
pub(crate) fn sheet_note_line_mm(d: &Drawing, at: usize) -> f64 {
    let pens = d.sheets.get(at).map_or(Pens::new(d.line_group, d.line_weights), |one| d.sheet_pens(one.id));
    pens.width_mm(Pen::Dimension)
}

/// The dimensions, the notes and the balloons of `views` of `d`, by view and id.
fn dimensions_on(d: &Drawing, views: impl Iterator<Item = u64>) -> Vec<Annotation> {
    let views: BTreeSet<u64> = views.collect();
    let dimensions = d.dimensions.iter().filter(|record| views.contains(&record.view)).map(|record| Annotation::Dimension(record.clone()));
    let notes = d.notes.iter().filter_map(|note| Some(Annotation::Note(note.clone(), note.anchor.view().filter(|view| views.contains(view))?)));
    let balloons = d.balloons.iter().filter(|balloon| views.contains(&balloon.view)).map(|balloon| Annotation::Balloon(balloon.clone()));
    let mut on: Vec<Annotation> = dimensions.chain(notes).chain(balloons).collect();
    on.sort_by_key(|record| (record.view(), record.id()));
    on
}

/// A sheet's scene being put together: what [`assemble`] gives, for its dimensions to join.
struct Assembly {
    /// The sheet's size and fonts: [`Assembly::finish`] puts the groups in it.
    scene: Scene,
    /// The groups that joined, each with its paint band ([`ObjectKind::band`]), in the order they joined.
    groups: Vec<(u8, Group)>,
    /// The groups that joined, as a paper scene counts them.
    records: usize,
    /// One group checked alone on the sheet before it joins, so one past the limits leaves out only
    /// itself, and checking costs one pass over each group.
    alone: Scene,
    states: Vec<ViewState>,
    /// Each of `states`' views' centre and boundary (centred on the view), for its label.
    around: Vec<(Vec2, Option<Aabb2>)>,
    /// The boxes of what joined for each view, centred on it: what its label keeps clear of.
    beside: BTreeMap<u64, Vec<Aabb2>>,
    /// The objects on the sheet, each with its group's paint band, in the order they joined.
    objects: Vec<(u8, SheetObject)>,
    /// The frame and centre of each view whose lines are in the scene.
    placed: BTreeMap<u64, (ViewFrame, Vec2)>,
    /// The centre and the perforation holes of each view in the scene that has some, until
    /// [`Assembly::add_holes`].
    holes: BTreeMap<u64, (Vec2, Holes)>,
    dimensions: Vec<DimensionState>,
    notes: Vec<NoteState>,
    annotation_failures: Vec<AnnotationFailure>,
    /// A mark whose lettering waits for the search for a font to fall back to.
    fonts_pending: bool,
    auto_marks: Vec<AutoMarkState>,
    /// Each manual centre mark, centre line and pitch circle that joined, with its ends or rays.
    centres: Vec<CentreState>,
    /// The middle of each centre mark that joined.
    mark_middles: Vec<Vec2>,
    gap_obstacles: solidcraft_feature_drawing::drawing_centre_mark::GapObstacles,
    /// For each centre annotation a dimension measures, by id, the places of that dimension's lines
    /// and boxes among [`Assembly::gap_obstacles`]: they never break it.
    gap_spares: BTreeMap<u64, Vec<(std::ops::Range<usize>, std::ops::Range<usize>)>>,
    /// The drawing's centre style, set before [`Assembly::add_dimensions`]: which of what joins breaks
    /// a centre annotation that crosses it, and by how far each side.
    centre_style: CentreStyle,
    balloons: Vec<BalloonState>,
    tags: Vec<TagState>,
    sketches: Vec<SketchState>,
    fills: Vec<FillState>,
    /// Each section's cutting line drawn, in the order drawn.
    cuts: Vec<CutState>,
    /// The corners of the box round each text and symbol that joined ([`CutState::over`]).
    over: Vec<[Vec2; 4]>,
}

/// Why a group stayed out of a scene.
enum LeftOut {
    TooManyRecords,
    Invalid(String),
}

impl Assembly {
    fn add(&mut self, group: &Group, fonts: &[Font], centre: Vec2, of: DrawnFor) -> std::result::Result<Aabb2, LeftOut> {
        self.admit(group, fonts, of, || moved(group, centre))
    }

    // Sheet sketches are already in paper coordinates: preserve signed zeroes by cloning.
    fn admit(&mut self, source: &Group, fonts: &[Font], of: DrawnFor, group: impl FnOnce() -> Group) -> std::result::Result<Aabb2, LeftOut> {
        self.alone.add_fonts(fonts.iter().cloned());
        let more = source.records().saturating_add(self.scene.font_records_beyond(&self.alone.fonts));
        if self.records.saturating_add(more) > MAX_RECORDS {
            self.alone.fonts.clear();
            return Err(LeftOut::TooManyRecords);
        }
        self.alone.groups.push(group());
        if let Err(e) = self.alone.validate() {
            self.alone.groups.clear();
            self.alone.fonts.clear();
            return Err(LeftOut::Invalid(e.to_string()));
        }
        self.records += more;
        let bounds = self.alone.groups.first().map_or(Aabb2::EMPTY, |one| group_bounds(one, &self.alone.fonts));
        let band = source.kind.band(of);
        self.groups.extend(self.alone.groups.drain(..).map(|joined| (band, joined)));
        self.scene.add_fonts(std::mem::take(&mut self.alone.fonts));
        Ok(bounds)
    }

    /// Adds `dimensions` (and the notes and balloons of views) after the views, each moved to its view's centre.
    /// One whose view isn't in the scene or that would take it past a paper scene's limits is left out
    /// and says why.
    fn add_dimensions<'a>(&mut self, dimensions: impl Iterator<Item = &'a DrawnDimension>) {
        for one in dimensions {
            let mut why = one.why.clone();
            let mut drawn = false;
            let placed_centre = self.placed.get(&one.view).map(|(_, centre)| *centre);
            match (placed_centre, &one.group) {
                (None, _) => why = Some(NOT_DRAWN.into()),
                // Nothing of it can be drawn, and it says why: it isn't in the scene.
                (Some(_), Some(group)) if left_blank(group, why.as_deref()) => {}
                (Some(centre), Some(group)) => match self.add(group, &one.fonts, centre, DrawnFor::View) {
                    Ok(bounds_mm) => {
                        drawn = true;
                        self.beside.entry(one.view).or_default().push(Aabb2 { min: bounds_mm.min - centre, max: bounds_mm.max - centre });
                        let text: Vec<_> = one.layout.text_boxes.iter().map(|corners| corners.map(|p| p + centre)).collect();
                        self.over.extend(&text);
                        if one.kind == ObjectKind::Dimension {
                            let (lines, boxes) = (self.gap_obstacles.lines.len(), self.gap_obstacles.boxes.len());
                            // A style that breaks at text only leaves the lines out: centre lines run on through them.
                            if self.centre_style.breaks == CentreBreaks::TextAndLines {
                                for points in &one.layout.painted_dimension_lines {
                                    self.gap_obstacles.lines.extend(points.windows(2).filter_map(|p| {
                                        let (a, b) = (*p.first()?, *p.get(1)?);
                                        (a != b).then_some((a + centre, b + centre))
                                    }));
                                }
                            }
                            self.gap_obstacles.boxes.extend(text);
                            let own = (lines..self.gap_obstacles.lines.len(), boxes..self.gap_obstacles.boxes.len());
                            for &annotation in &one.layout.measures {
                                self.gap_spares.entry(annotation).or_default().push(own.clone());
                            }
                        } else if self.centre_style.break_at_text && carries_text(one.kind) {
                            // A note's text and a balloon's circle, when the style breaks at all text.
                            self.gap_obstacles.boxes.extend(text);
                        }
                        self.objects.extend(SheetObject::on_paper(one.dimension, one.kind, bounds_mm, None).map(banded(DrawnFor::View)));
                    }
                    Err(LeftOut::TooManyRecords) => {
                        why = Some(format!("with its lines the sheet is more than a paper scene's {MAX_RECORDS} records"))
                    }
                    Err(LeftOut::Invalid(e)) => why = Some(e),
                },
                (Some(_), None) => {}
            }
            let status = one.status.clone();
            match one.kind {
                ObjectKind::Note => self.notes.push(NoteState { note: one.dimension, view: Some(one.view), status, drawn, why }),
                ObjectKind::Balloon => {
                    let row = one.row.clone().unwrap_or(RowRead::NoList(Vec::new()));
                    let tip_mm = placed_centre.zip(one.tip_mm).map(|(centre, tip)| centre + tip);
                    self.balloons.push(BalloonState { balloon: one.dimension, view: one.view, status, row, drawn, tip_mm, why })
                }
                _ => self.dimensions.push(DimensionState { dimension: one.dimension, view: one.view, status, drawn, why }),
            }
        }
    }

    /// Adds `texts`, the sheet's own notes and revision tags, after the views' dimensions and notes.
    /// One that would take the scene past a paper scene's limits is left out and says why.
    fn add_sheet_texts(&mut self, texts: &[SheetText]) {
        // A placed symbol's text is drawn with the symbol ([`Assembly::add_symbols`]).
        for one in texts.iter().filter(|one| one.group.kind != ObjectKind::PlacedSymbol) {
            let mut why = one.why.clone();
            let kind = one.group.kind;
            let drawn = !left_blank(&one.group, why.as_deref())
                && match self.add(&one.group, &one.fonts, Vec2::ZERO, DrawnFor::Sheet) {
                    Ok(bounds_mm) => {
                        self.objects.extend(SheetObject::on_paper(one.object, kind, bounds_mm, None).map(banded(DrawnFor::Sheet)));
                        self.over.extend(&one.boxes);
                        true
                    }
                    Err(LeftOut::TooManyRecords) => {
                        why = Some(format!("with its text the sheet is more than a paper scene's {MAX_RECORDS} records"));
                        false
                    }
                    Err(LeftOut::Invalid(e)) => {
                        why = Some(e);
                        false
                    }
                };
            match kind {
                ObjectKind::RevisionTag => self.tags.push(TagState { tag: one.object, drawn, why }),
                _ => self.notes.push(NoteState { note: one.object, view: None, status: dimension::Status::Ok, drawn, why }),
            }
        }
    }

    /// With the drawing's centre style breaking at text, the boxes of the rest of what carries text
    /// ([`carries_text`]) join what breaks a centre annotation: the GD&T frames and datum features of
    /// the views placed, the sheet's `texts` (its own notes, its revision tags and the placed symbols'
    /// text), and the views' `labels` with each detail's and section's letters on its parent, where
    /// [`Assembly::add_labels`] will put them. A view's notes and balloons joined with
    /// [`Assembly::add_dimensions`]. Whatever the style, the frames, the datum features and the text of
    /// the weld symbols among `marks` lie over a section's cutting line, if the sheet has one.
    fn add_text_obstacles(&mut self, s: &Session, drawing: &Drawing, marks: &[Mark], texts: &[SheetText], labels: &[SetLabel]) {
        let break_at_text = self.centre_style.break_at_text;
        if !break_at_text && labels.iter().all(|label| label.cut.is_none()) {
            return;
        }
        let mut found = gdt::text_boxes(s, drawing, &self.placed);
        found.extend(manual_weld::text_boxes(marks));
        self.over.extend(found.iter().map(|(_, corners)| *corners));
        if !break_at_text {
            return;
        }
        for text in texts {
            // A text drawn from a view that isn't placed isn't drawn.
            let Some(origin) = self.origin(text.view) else { continue };
            found.extend(text.boxes.iter().map(|corners| (text.group.kind, corners.map(|p| p + origin))));
        }
        for (state, (centre, boundary)) in self.states.iter().zip(&self.around) {
            let Some(label) = labels.iter().find(|label| label.view == state.view && !label.group.items.is_empty()) else { continue };
            let beside = self.beside.get(&state.view).map_or(&[][..], Vec::as_slice);
            found.push((ObjectKind::ViewLabel, text_box(label_centre(label, *centre, *boundary, beside), Vec2::X, label.half)));
        }
        // Each detail's letter and each section's letters on its parent, where add_labels draws them.
        for label in labels {
            if let Some(mark) = &label.mark
                && let Some((centre, _, letter)) = self.detail_mark_place(mark)
            {
                found.push((ObjectKind::ViewLabel, text_box(centre + letter, Vec2::X, mark.half)));
            }
            if let Some(cut) = &label.cut
                && let Some(state) = self.cut_state(label.view, cut)
            {
                found.extend(state.letters_mm().iter().map(|letter| (ObjectKind::ViewLabel, text_box(letter.center(), Vec2::X, cut.half))));
            }
        }
        self.gap_obstacles.boxes.extend(found.into_iter().filter(|(kind, _)| carries_text(*kind)).map(|(_, corners)| corners));
    }

    /// Where what is drawn from view `view` starts on the sheet: its centre, or the sheet's corner for
    /// none; none while the view isn't placed.
    fn origin(&self, view: Option<u64>) -> Option<Vec2> {
        match view {
            None => Some(Vec2::ZERO),
            Some(view) => self.placed.get(&view).map(|(_, centre)| *centre),
        }
    }

    /// Add the sheet's centre annotations after the dimensions have supplied their obstacles.
    fn add_centre_annotations(&mut self, marks: impl IntoIterator<Item = Mark>) {
        let mut marks = marks.into_iter().peekable();
        if marks.peek().is_none() {
            return;
        }
        let obstacles = std::mem::take(&mut self.gap_obstacles);
        let spares = std::mem::take(&mut self.gap_spares);
        let mut gaps = solidcraft_feature_drawing::drawing_centre_mark::GapCutter::new(&obstacles, self.centre_style.break_mm);
        for mark in marks {
            // A dimension never breaks the centre annotation it measures.
            gaps.spare(spares.get(&mark.object).into_iter().flatten().cloned());
            self.add_centre_annotation(mark, &mut gaps);
        }
    }

    /// Adds an annotation independently, retaining its failure without rejecting other content.
    fn add_centre_annotation(&mut self, mark: Mark, gaps: &mut solidcraft_feature_drawing::drawing_centre_mark::GapCutter<'_>) {
        // Its text waits for a font to fall back to: leave it out until the search has answered.
        if mark.pending {
            self.fonts_pending = true;
            return;
        }
        let (ends, middle) = (marks::ends(&mark), marks::middle(&mark));
        let mut why = mark.why;
        if let Some(group) = mark.group {
            // A frame, a datum box or a weld symbol is never cut: its lines cross nothing it must clear.
            let never_cut = matches!(mark.kind, ObjectKind::FeatureFrame | ObjectKind::DatumFeature | ObjectKind::WeldAnnotation);
            let group = match if never_cut { Ok(group) } else { marks::cut_gaps(group, gaps) } {
                Ok(group) => group,
                Err(reason) => {
                    self.annotation_failures.push(AnnotationFailure { object: mark.object, view: mark.view, kind: mark.kind, reason });
                    return;
                }
            };
            match self.add(&group, &mark.fonts, Vec2::ZERO, DrawnFor::View) {
                Ok(bounds_mm) => {
                    if mark.object != mark.view {
                        self.objects.extend(SheetObject::on_paper(mark.object, mark.kind, bounds_mm, None).map(banded(DrawnFor::View)));
                    } else if let Some((reference, line)) = mark.rim
                        && !bounds_mm.is_empty()
                    {
                        self.auto_marks.push(AutoMarkState { view: mark.view, line, reference, bounds_mm, items: group.items });
                    }
                    self.centres.extend(ends);
                    self.mark_middles.extend(middle);
                }
                Err(LeftOut::TooManyRecords) => why = Some(format!("with its lines the sheet exceeds the {MAX_RECORDS} record budget")),
                Err(LeftOut::Invalid(reason)) => why = Some(reason),
            }
        }
        if let Some(reason) = why {
            self.annotation_failures.push(AnnotationFailure { object: mark.object, view: mark.view, kind: mark.kind, reason });
        }
    }

    /// Adds `labels`, each by its view, after the views' annotations, so each keeps clear of its own
    /// view's ([`label_place`]), and gives each view its label's state.
    fn add_labels(&mut self, labels: &[SetLabel]) {
        for (at, (centre, boundary)) in std::mem::take(&mut self.around).into_iter().enumerate() {
            let Some(view) = self.states.get(at).map(|state| state.view) else { continue };
            let Some(label) = labels.iter().find(|label| label.view == view && label.reads) else { continue };
            let beside = self.beside.remove(&view).unwrap_or_default();
            let drawn = self.add_label(label, centre, boundary, &beside);
            if let Some(state) = self.states.get_mut(at) {
                state.label = Some(drawn);
            }
        }
        // Every view is placed by now: each detail's mark and each section's cutting line on its parent.
        for label in labels {
            if let Some(mark) = &label.mark {
                self.add_mark(label.view, mark);
            }
            if let Some(cut) = &label.cut {
                self.add_cut_mark(label.view, cut);
            }
        }
    }

    /// Adds `label`, its view's, for the view centred at `centre` with `boundary` round it and `beside`
    /// drawn for it (both centred on the view), and says whether it was drawn. One with no text set
    /// isn't; one that would take the scene past a paper scene's limits is left out and says why.
    fn add_label(&mut self, label: &SetLabel, centre: Vec2, boundary: Option<Aabb2>, beside: &[Aabb2]) -> LabelState {
        if label.group.items.is_empty() {
            return LabelState { drawn: false, why: label.why.clone() };
        }
        let at = label_centre(label, centre, boundary, beside);
        match self.add(&label.group, &label.fonts, at, DrawnFor::View) {
            Ok(bounds_mm) => {
                self.objects.extend(SheetObject::on_paper(label.view, ObjectKind::ViewLabel, bounds_mm, None).map(banded(DrawnFor::View)));
                self.over.push(text_box(at, Vec2::X, label.half));
                LabelState { drawn: true, why: label.why.clone() }
            }
            Err(LeftOut::TooManyRecords) => {
                LabelState { drawn: false, why: Some(format!("with its text the sheet is more than a paper scene's {MAX_RECORDS} records")) }
            }
            Err(LeftOut::Invalid(e)) => LabelState { drawn: false, why: Some(e) },
        }
    }

    /// Adds detail view `view`'s `mark` on its parent, where the parent is drawn: its outline and its
    /// letter. Nothing is drawn while the parent isn't on the sheet, or the region doesn't fit it.
    fn add_mark(&mut self, view: u64, mark: &DetailMark) {
        let Some((centre, detail, letter)) = self.detail_mark_place(mark) else { return };
        let width_mm = mark.pens.width_mm(Pen::Dimension);
        let mut items = vec![Item::Stroke { path: detail.outline(), closed: true, width_mm, pattern: None }];
        items.extend(moved(&mark.letter, letter).items);
        let group = Group { object: view, kind: ObjectKind::ViewLabel, items };
        if self.add(&group, &mark.fonts, centre, DrawnFor::View).is_ok() {
            // The outline is the detail's object too, its box its boundary: a click on it picks the
            // detail, and the handles that reshape the region sit on it.
            let b = detail.outline_shape().bounds();
            let outline = Aabb2 { min: b.min + centre, max: b.max + centre };
            self.objects.extend(SheetObject::on_paper(view, ObjectKind::ViewLabel, outline, Some(outline)).map(banded(DrawnFor::View)));
        }
    }

    /// Adds section view `view`'s `cut` on its parent, where the parent is drawn: the cutting line
    /// through its points ([`cutting_line_strokes`]), an arrow at each end that crosses the arrows' way
    /// ([`CuttingLine::last_end_arrowed`]), pointing that way (the side the section keeps and sees),
    /// and its letter past each arrow unless it is hidden. Nothing is drawn while
    /// the parent isn't on the sheet.
    fn add_cut_mark(&mut self, view: u64, cut: &SectionCut) {
        let Some(on_sheet) = self.cut_state(view, cut) else { return };
        // Drawn about the parent's centre, as the parent's own lines are, and moved there on joining.
        let state = CutState { centre: Vec2::ZERO, ..on_sheet.clone() };
        let width_mm = cut.pens.width_mm(Pen::SectionLine);
        let mut items = cutting_line_strokes(&state.points_mm(), cut.pens);
        // An arrow at each end that crosses the arrows' way (a half line's last end runs along it),
        // its base on the line's end and its tip the arrows' way: all point the same way, to the side
        // the section keeps and sees.
        // Each letter where [`CutState::letters_mm`] boxes it, so a click finds it where it is drawn.
        let letters = state.letters_mm();
        for (k, (end, tip)) in state.arrows_mm().into_iter().enumerate() {
            items.extend(crate::drawing_dimension_paper::ARROW.place(tip, end, width_mm).map(|(items, _)| items).unwrap_or_default());
            if let (Some(letter), Some(at)) = (&cut.letter, letters.get(k)) {
                items.extend(moved(letter, at.center()).items);
            }
        }
        let group = Group { object: view, kind: ObjectKind::ViewLabel, items };
        // Listed only once drawn: the page grips and picks the line where the sheet shows it.
        if self.add(&group, &cut.fonts, on_sheet.centre, DrawnFor::View).is_ok() {
            self.cuts.push(on_sheet);
        }
    }

    /// Where detail mark `mark` goes on its parent: the parent's centre on the sheet, the detail on
    /// the parent's paper, and the middle of its letter from that centre, at [`MARK_DIRECTION`] past
    /// the outline and a half its size further out, so its nearest corner meets the gap. None while
    /// the parent isn't on the sheet, or the region doesn't fit it. The one rule
    /// [`Assembly::add_mark`] draws by and a centre style that breaks at text reads the letter by.
    fn detail_mark_place(&self, mark: &DetailMark) -> Option<(Vec2, solidcraft_geom::drawing_detail::Detail, Vec2)> {
        let (frame, centre) = self.placed.get(&mark.parent).copied()?;
        let detail = solidcraft_geom::drawing_detail::Detail::new(&frame, mark.boundary, mark.scale, Vec2::ZERO).ok()?;
        let anchor = detail.label_anchor(MARK_DIRECTION, MARK_GAP_MM).ok()?;
        let out = Vec2::from_angle(MARK_DIRECTION);
        Some((centre, detail, cad_geom::vec_geom::label_beyond(anchor, out, mark.half)))
    }

    /// Section `view`'s cut `cut` where its parent stands on the sheet. None while the parent isn't on
    /// the sheet, or when its map folds the arrows' way onto a point, so there is nothing to point.
    /// [`Assembly::add_cut_mark`] draws by it, the page grips by it, and a centre style that breaks at
    /// text reads the letters by it ([`CutState::letters_mm`]).
    fn cut_state(&self, view: u64, cut: &SectionCut) -> Option<CutState> {
        let (frame, centre) = self.placed.get(&cut.parent).copied()?;
        let letter_half = cut.letter.as_ref().map(|_| cut.half);
        let state = CutState { view, parent: cut.parent, line: cut.line.clone(), map: frame.paper_map(), centre, letter_half, over: Arc::default() };
        state.arrows_way().is_some().then_some(state)
    }

    /// Adds the sheet's `tables`, each already where it stands on the sheet, in their own paint band
    /// ([`ObjectKind::band`]), and gives each one's state. One that can't be read, or that would take
    /// the scene past a paper scene's limits, is left out and says why; the rest still draw.
    fn add_tables(&mut self, tables: &SheetTables) -> Vec<TableState> {
        let mut states = Vec::with_capacity(tables.tables.len());
        for (table, read) in &tables.tables {
            let state = |drawn, failed, why| TableState { table: *table, drawn, failed, why };
            states.push(match read {
                Err(why) => state(false, true, Some(why.clone())),
                Ok(on_paper) => match self.add(&on_paper.group, &on_paper.fonts, Vec2::ZERO, DrawnFor::Sheet) {
                    Ok(bounds_mm) => {
                        self.objects.extend(SheetObject::on_paper(*table, on_paper.group.kind, bounds_mm, None).map(banded(DrawnFor::Sheet)));
                        state(true, false, on_paper.why.clone())
                    }
                    Err(LeftOut::TooManyRecords) => {
                        state(false, false, Some(format!("with its lines the sheet is more than a paper scene's {MAX_RECORDS} records")))
                    }
                    Err(LeftOut::Invalid(e)) => state(false, false, Some(e)),
                },
            });
        }
        states
    }

    /// Adds physical fill paint before sketch strokes, through the same whole-sheet admission.
    fn add_fills<F: Borrow<DrawnFill>>(&mut self, fills: impl Iterator<Item = (u64, F)>) {
        for (fill, drawn) in fills {
            let drawn = drawn.borrow();
            let mut status = drawn.status.clone();
            if let Some(group) = &drawn.group {
                match self.admit(group, &[], DrawnFor::Sheet, || group.clone()) {
                    Ok(_) => {}
                    Err(LeftOut::TooManyRecords) => {
                        status =
                            FillStatus::Failed(format!("fill {}: with its paint the sheet exceeds {MAX_RECORDS} paper records", ids::encode(fill)));
                    }
                    Err(LeftOut::Invalid(error)) => status = FillStatus::Failed(format!("fill {}: {error}", ids::encode(fill))),
                }
            }
            self.fills.push(FillState { fill, sketch: drawn.sketch, status });
        }
    }

    /// Adds the sketches after dimensions/fills, using the same whole-sheet admission: a sheet's as
    /// they are, a view's through its view's frame and to its centre, as the view's dimensions go.
    /// A view's sketch whose view isn't in the scene is left out and says so. A view's sketch turns with
    /// its view, by `turn` of the view's id in degrees ([sketch::through]).
    fn add_sketches<K: Borrow<DrawnSketch>>(&mut self, sketches: impl Iterator<Item = (u64, K)>, turn: impl Fn(u64) -> f64) {
        for (sketch, drawn) in sketches {
            let drawn = drawn.borrow();
            let mut status = drawn.status.clone();
            if let Some(group) = &drawn.group {
                let admitted = match drawn.view {
                    None => self.admit(group, &[], DrawnFor::Sheet, || group.clone()),
                    Some(view) => match self.placed.get(&view).copied() {
                        Some((frame, centre)) => match sketch::through(group, &frame, turn(view)) {
                            Ok(placed) => self.admit(group, &[], DrawnFor::View, || moved(&placed, centre)),
                            Err(why) => Err(LeftOut::Invalid(why)),
                        },
                        None => Err(LeftOut::Invalid(NOT_DRAWN.into())),
                    },
                };
                match admitted {
                    Ok(_) => {}
                    Err(LeftOut::TooManyRecords) => {
                        status = SketchStatus::Failed(format!(
                            "sketch {}: with its strokes the sheet exceeds a paper scene's {MAX_RECORDS} records",
                            ids::encode(sketch)
                        ));
                    }
                    Err(LeftOut::Invalid(e)) => status = SketchStatus::Failed(format!("sketch {}: {e}", ids::encode(sketch))),
                }
            }
            self.sketches.push(SketchState { sketch, status });
        }
    }

    /// Adds the placed `symbols` after the sketches: a sheet's as they are, a view's moved to its
    /// view's centre, as its dimensions are, each one of the sheet's objects, so the sheet can pick it.
    /// One whose view isn't in the scene, or that would take the scene past a paper scene's limits, is
    /// left out and says why.
    fn add_symbols(&mut self, symbols: &[SymbolMark], texts: &[SheetText]) {
        for mark in symbols {
            let (object, view) = (mark.placed.id, mark.placed.anchor.view());
            let failure = |reason: String| AnnotationFailure { object, view: view.unwrap_or_default(), kind: ObjectKind::PlacedSymbol, reason };
            let Some(origin) = self.origin(view) else {
                self.annotation_failures.push(failure(NOT_DRAWN.into()));
                continue;
            };
            let group = match symbol::paper_group(&mark.placed, &mark.symbol, mark.line_group, origin) {
                Ok(group) => group,
                Err(reason) => {
                    self.annotation_failures.push(failure(reason));
                    continue;
                }
            };
            let mut group = group;
            let mut fonts = Vec::new();
            if let Some(text) = texts.iter().find(|text| text.object == object && text.group.kind == ObjectKind::PlacedSymbol) {
                group.items.extend(moved(&text.group, origin).items);
                fonts.extend(text.fonts.iter().cloned());
                if let Some(why) = &text.why {
                    self.annotation_failures.push(failure(why.clone()));
                }
            }
            if group.items.is_empty() {
                continue;
            }
            let of = if view.is_some() { DrawnFor::View } else { DrawnFor::Sheet };
            match self.admit(&group, &fonts, of, || group.clone()) {
                Ok(bounds_mm) => {
                    self.objects.extend(SheetObject::on_paper(object, ObjectKind::PlacedSymbol, bounds_mm, None).map(banded(of)));
                    self.over.push(text_box(bounds_mm.center(), Vec2::X, bounds_mm.size() * 0.5));
                }
                Err(LeftOut::TooManyRecords) => {
                    self.annotation_failures.push(failure(format!("with its lines the sheet exceeds the {MAX_RECORDS} record budget")));
                }
                Err(LeftOut::Invalid(reason)) => self.annotation_failures.push(failure(reason)),
            }
        }
    }

    /// Each section's cutting line drawn, with what lies over them all, once everything has joined.
    fn take_cuts(&mut self) -> Vec<CutState> {
        let over: Arc<[[Vec2; 4]]> = std::mem::take(&mut self.over).into();
        let cuts = std::mem::take(&mut self.cuts);
        cuts.into_iter().map(|cut| CutState { over: over.clone(), ..cut }).collect()
    }

    /// Adds the holes of the flat pattern views' perforations (#38911), once everything else is on the
    /// sheet, so they never cost it anything else: view by view from the top of the sheet down, each
    /// view's after its own lines, all of them where they fit and none where they don't, which it says.
    fn add_holes(&mut self) {
        let mut waiting = std::mem::take(&mut self.holes);
        for (_, group) in self.groups.iter_mut().filter(|(_, group)| group.kind == ObjectKind::View) {
            let Some((centre, holes)) = waiting.remove(&group.object) else { continue };
            let Some(state) = self.states.iter_mut().find(|state| state.view == group.object) else { continue };
            // What they add to the sheet, as their group joins the view's: a hole a detail cuts can take
            // more records than a whole one.
            let more = holes.circles.as_ref().map_or(0, |circles| circles.records().saturating_sub(1));
            let circles = holes.circles.filter(|_| self.records.saturating_add(more) <= MAX_RECORDS);
            let Some(circles) = circles else {
                state.left_out = Some(ViewOmission::PerforationLimit(holes.count));
                continue;
            };
            // Checked alone, as each group is before it joins.
            self.alone.groups.push(moved(&circles, centre));
            let checked = self.alone.validate();
            let joined = self.alone.groups.pop();
            match checked {
                Ok(()) => {
                    group.items.extend(joined.into_iter().flat_map(|one| one.items));
                    self.records = self.records.saturating_add(more);
                    state.records = state.records.map(|own| own.saturating_add(more));
                }
                Err(e) => state.left_out = Some(ViewOmission::Perforations(format!("its perforation holes are left out: {e}"))),
            }
        }
    }

    /// The scene with its groups in paint order ([`in_paint_order`]), checked whole, and its objects in
    /// the same order. The views' perforation holes join here, the last of all ([`Assembly::add_holes`]).
    #[allow(clippy::type_complexity)]
    fn finish(mut self) -> Result<(Scene, Vec<ViewState>, Vec<SheetObject>, Vec<DimensionState>, Vec<NoteState>, Vec<BalloonState>)> {
        self.add_holes();
        let mut scene = self.scene;
        let (groups, objects) = in_paint_order(self.groups, self.objects, &scene.fonts);
        scene.groups = groups;
        scene.validate().map_err(|e| bad(CMD, e.to_string()))?;
        Ok((scene, self.states, objects, self.dimensions, self.notes, self.balloons))
    }
}

/// What paints together inside a band, lowest first, as the sheet adds it: the views' dimensions,
/// notes and balloons, then their marks, their centre lines and their labels; tables, then fills;
/// the sheet's own notes, then its sketches and its symbols. None for what already stands in an order
/// that doesn't hang on ids: the borders, the title block, and the views ([`paint_by_position`]).
fn turn_in_band(kind: ObjectKind) -> Option<u8> {
    match kind {
        ObjectKind::SheetBorder | ObjectKind::DrawingBorder | ObjectKind::View | ObjectKind::TitleBlock | ObjectKind::Provenance => None,
        ObjectKind::SheetImage
        | ObjectKind::Dimension
        | ObjectKind::Note
        | ObjectKind::Balloon
        | ObjectKind::RevisionTag
        | ObjectKind::PartsList
        | ObjectKind::RevisionTable => Some(0),
        ObjectKind::CentreMark | ObjectKind::FeatureFrame | ObjectKind::DatumFeature | ObjectKind::WeldAnnotation | ObjectKind::Fill => Some(1),
        ObjectKind::CentreLine | ObjectKind::Sketch => Some(2),
        ObjectKind::ViewLabel | ObjectKind::PlacedSymbol => Some(3),
    }
}

/// `groups` and `objects` without their bands, band by band, and inside a band by
/// [`turn_in_band`]. What has one turn paints from the top of the sheet down, then left to right, and
/// by what it draws where two fill one box. The sheet's records arrive in id order, and ids are
/// random: the same drawing made twice would otherwise export two different files (#30857). An object
/// goes where its group does, as a pick takes the last of equal ones, which is the one painted last.
fn in_paint_order(groups: Vec<(u8, Group)>, mut objects: Vec<(u8, SheetObject)>, fonts: &[Font]) -> (Vec<Group>, Vec<SheetObject>) {
    let mut placed: Vec<(u8, Option<(u8, Aabb2)>, Group)> =
        groups.into_iter().map(|(band, group)| (band, turn_in_band(group.kind).map(|turn| (turn, group_bounds(&group, fonts))), group)).collect();
    let drawn = |group: &Group| serde_json::to_string(&(group.kind, &group.items)).unwrap_or_default();
    // Stable, so what has no turn, and what draws the same, keeps the order it joined in.
    placed.sort_by(|(band_a, at_a, a), (band_b, at_b, b)| {
        band_a.cmp(band_b).then_with(|| match (at_a, at_b) {
            (Some((turn_a, p)), Some((turn_b, q))) => turn_a
                .cmp(turn_b)
                .then_with(|| q.max.y.total_cmp(&p.max.y))
                .then_with(|| p.min.x.total_cmp(&q.min.x))
                .then_with(|| q.min.y.total_cmp(&p.min.y))
                .then_with(|| p.max.x.total_cmp(&q.max.x))
                .then_with(|| drawn(a).cmp(&drawn(b))),
            (at_a, at_b) => at_a.is_some().cmp(&at_b.is_some()),
        })
    });
    let groups: Vec<Group> = placed.into_iter().map(|(.., group)| group).collect();
    let mut places = std::collections::HashMap::with_capacity(groups.len());
    for (at, group) in groups.iter().enumerate() {
        places.entry((group.object, group.kind)).or_insert(at);
    }
    objects.sort_by_key(|(band, object)| {
        let turn = turn_in_band(object.kind);
        (*band, turn, turn.and_then(|_| places.get(&(object.object, object.kind)).copied()))
    });
    (groups, objects.into_iter().map(|(_, object)| object).collect())
}

/// An object on the sheet with the paint band of its group, drawn `of` a view or the sheet.
fn banded(of: DrawnFor) -> impl Fn(SheetObject) -> (u8, SheetObject) {
    move |object| (object.kind.band(of), object)
}

fn is_iso_a_sheet(record: &Sheet) -> bool {
    matches!(record.sheet.size, SheetSize::Standard(PaperSize::A0 | PaperSize::A1 | PaperSize::A2 | PaperSize::A3 | PaperSize::A4 | PaperSize::A5))
}

/// On ISO A-size sheets, the projection symbol's centre lines use the sheet's line group, falling
/// back to the drawing's group.
fn projection_symbol_line_group(record: &Sheet, drawing_group: LineGroup) -> Option<LineGroup> {
    is_iso_a_sheet(record).then_some(record.line_group.unwrap_or(drawing_group))
}

/// The scene of sheet `record`: its border, then `images`, then each of `views` (its id, centre and
/// lines, in id order) moved to its centre, with its title block (`logos` under its lines), its symbol
/// in `projection` and its cells' text as [`block_text`] set it, which its band puts on top
/// ([`Assembly::finish`]). A view that would take the scene past a paper scene's limits is left out
/// and says why, and the views after it are still drawn when they fit. The views' labels join after
/// their annotations ([`Assembly::add_labels`]), so each keeps clear of them. A flat pattern view joins
/// without its perforations' holes, which [`Assembly::finish`] adds.
fn assemble<D: Borrow<Drawn>>(
    record: &Sheet,
    projection: Projection,
    symbol_line_group: Option<LineGroup>,
    text: &Set,
    images: &[Group],
    logos: &[Item],
    views: impl Iterator<Item = (u64, Vec2, D)>,
) -> Result<Assembly> {
    let size_mm = record.sheet.size_mm().map_err(|e| bad(CMD, e.to_string()))?;
    let layout = record.border.as_ref().map(|border| border.layout(&record.sheet)).transpose().map_err(|e| bad(CMD, e.to_string()))?;
    let mut border = layout.as_ref().map_or_else(Vec::new, |layout| layout.paper(record.id));
    // The block sits on the border. It joins with the border (its text's fonts too), so no view takes
    // its records, and its band paints it over the views.
    let block = match (&record.title_block, &layout) {
        (Some(block), Some(layout)) => {
            let placed = block.layout(layout).map_err(|e| bad(CMD, e.to_string()))?;
            let mut group =
                solidcraft_doc::drawing::projection_symbol::title_block_paper_in_line_group(&placed, record.id, projection, symbol_line_group);
            group.items.splice(0..0, logos.iter().cloned());
            group.items.extend(text.runs.iter().cloned().map(Item::Text));
            Some(group)
        }
        _ => None,
    };
    // The frame's labels are the border's: its text follows the lines of the drawing border's own group,
    // which a sheet with a border always has.
    if let Some(first) = border.first_mut() {
        first.items.extend(text.frame.iter().cloned().map(Item::Text));
    }
    let fonts = text.fonts.clone();
    // Keep the border's bounds separate from each image's placed rectangle.
    let bounds_mm = border.iter().map(|group| group_bounds(group, &[])).fold(Aabb2::EMPTY, |all, one| all.union(&one));
    let border_object = SheetObject::on_paper(record.id, ObjectKind::DrawingBorder, bounds_mm, None);
    let image_objects = images.iter().filter_map(|group| SheetObject::on_paper(group.object, group.kind, group_bounds(group, &[]), None));
    let objects = border_object.into_iter().chain(image_objects).map(banded(DrawnFor::Sheet)).collect();
    border.extend_from_slice(images);
    border.extend(block);
    let records = border.iter().map(Group::records).fold(0usize, usize::saturating_add);
    let groups = border.into_iter().map(|group| (group.kind.band(DrawnFor::Sheet), group)).collect();
    let mut scene = Scene::new(size_mm, Vec::new());
    let alone = Scene::new(size_mm, Vec::with_capacity(1));
    // The block's fonts, each once: all they hold counts, as the table held none before.
    scene.add_fonts(fonts);
    let records = records.saturating_add(alone.font_records_beyond(&scene.fonts));
    let (states, around, beside, placed) = (Vec::new(), Vec::new(), BTreeMap::new(), BTreeMap::new());
    let (dimensions, notes, balloons) = (Vec::new(), Vec::new(), Vec::new());
    let (tags, sketches, fills) = (Vec::new(), Vec::new(), Vec::new());
    let mut assembly = Assembly {
        scene,
        groups,
        records,
        alone,
        states,
        around,
        beside,
        objects,
        placed,
        holes: BTreeMap::new(),
        dimensions,
        notes,
        balloons,
        tags,
        sketches,
        fills,
        annotation_failures: Vec::new(),
        fonts_pending: false,
        auto_marks: Vec::new(),
        centres: Vec::new(),
        mark_middles: Vec::new(),
        gap_obstacles: Default::default(),
        cuts: Vec::new(),
        over: Vec::new(),
        gap_spares: BTreeMap::new(),
        centre_style: CentreStyle::DEFAULT,
    };
    let views: Vec<(u64, Vec2, D)> = views.collect();
    // Only when the sheet's views would exceed `MAX_RECORDS` do we decimate over-sampled polyline
    // runs (such as 720-segment torus silhouettes or collinear spline chords) to each view's paper
    // chord tolerance. Sheets that already fit within `MAX_RECORDS` stay byte-for-byte identical.
    let total_records =
        views.iter().filter_map(|(_, _, d)| d.borrow().group.as_ref().map(|g| g.records())).fold(assembly.records, usize::saturating_add);
    let compact_sheet = total_records > MAX_RECORDS;
    let (first_group, first_object) = (assembly.groups.len(), assembly.objects.len());
    let mut joined: Vec<ViewRun> = Vec::with_capacity(views.len());
    for (view, centre, drawn) in views {
        let (groups_before, objects_before) = (assembly.groups.len(), assembly.objects.len());
        let drawn: &Drawn = drawn.borrow();
        let mut status = drawn.status.clone();
        let (mut lines, mut records) = (None, None);
        if let Some(group) = &drawn.group {
            let compacted;
            let group = match drawn.chord_mm.filter(|_| compact_sheet) {
                Some(chord_mm) => {
                    compacted = simplify_view_group(group, chord_mm);
                    &compacted
                }
                None => group.as_ref(),
            };
            records = Some(group.records());
            match assembly.add(group, &drawn.fonts, centre, DrawnFor::View) {
                Ok(bounds) => {
                    lines = Some(bounds);
                    if let Some(frame) = drawn.frame {
                        assembly.placed.insert(view, (frame, centre));
                    }
                    if drawn.holes.count > 0 {
                        assembly.holes.insert(view, (centre, drawn.holes.clone()));
                    }
                }
                Err(LeftOut::TooManyRecords) => {
                    // The counts show that the sheet is full, not that this view alone is too big.
                    status = Status::Failed(format!(
                        "its lines need {} records and the sheet already holds {} of a paper scene's {MAX_RECORDS}: put it on another sheet, or choose a smaller scale",
                        group.records(),
                        assembly.records
                    ));
                }
                // Named by the line it refuses, rather than a guess that another scale mends it.
                Err(LeftOut::Invalid(e)) => status = Status::Failed(refused_line(drawn, centre).unwrap_or(e)),
            }
        }
        let boundary_mm = drawn.boundary.map(|b| Aabb2 { min: b.min + centre, max: b.max + centre });
        assembly
            .objects
            .extend(SheetObject::on_paper(view, ObjectKind::View, lines.unwrap_or(Aabb2::EMPTY), boundary_mm).map(banded(DrawnFor::View)));
        assembly.around.push((centre, drawn.boundary));
        assembly.states.push(ViewState {
            view,
            status,
            stats: drawn.stats,
            why: drawn.why.clone(),
            uncut_bodies: drawn.uncut_bodies.clone(),
            label: None,
            hatches: drawn.hatches.clone(),
            unhatched: drawn.unhatched.clone(),
            records,
            cuts_nothing: drawn.cuts_nothing && drawn.status == Status::Drawn,
            left_out: drawn
                .tessellation_failure
                .as_ref()
                .filter(|_| drawn.status == Status::Drawn)
                .map(|f| ViewOmission::Tessellation(f.reason.clone())),
        });
        // What tells two views at one centre apart without their ids: what they drew.
        let bounds = lines.map_or([0.0; 4], |b| [b.min.y, b.min.x, b.max.y, b.max.x]);
        let count = |n: usize| n as f64;
        let key = [centre.y, centre.x, bounds[0], bounds[1], bounds[2], bounds[3], records.map_or(0.0, count), count(drawn.holes.count)];
        joined.push(ViewRun { key, groups: assembly.groups.len() - groups_before, objects: assembly.objects.len() - objects_before });
    }
    paint_by_position(&mut assembly.groups, &mut assembly.objects, (first_group, first_object), &joined);
    Ok(assembly)
}

/// One view's place in the paint order: its centre and what it drew (see [`paint_by_position`]),
/// and how many groups and objects it added to the sheet.
struct ViewRun {
    key: [f64; 8],
    groups: usize,
    objects: usize,
}

/// Reorders the views' groups and objects, which start at `first` in the runs `joined` gives, to
/// paint from the top of the sheet down, then left to right, and by what they drew where two share
/// a centre. The views arrive in id order, and ids are random: the same drawing made twice would
/// otherwise export two different files (#30857). Objects follow the groups, as a pick takes the
/// last of equal ones, which is the one painted last.
fn paint_by_position(groups: &mut Vec<(u8, Group)>, objects: &mut Vec<(u8, SheetObject)>, first: (usize, usize), joined: &[ViewRun]) {
    let mut order: Vec<usize> = (0..joined.len()).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (&joined[a].key, &joined[b].key);
        // Top of the sheet first: the larger y.
        b[0].total_cmp(&a[0])
            .then_with(|| a[1..].iter().zip(&b[1..]).map(|(x, y)| x.total_cmp(y)).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal))
    });
    fn reorder<T>(items: &mut Vec<T>, first: usize, counts: impl Iterator<Item = usize>, order: &[usize]) {
        let mut own = items.split_off(first).into_iter();
        let mut runs: Vec<Option<Vec<T>>> = counts.map(|count| Some(own.by_ref().take(count).collect())).collect();
        items.extend(order.iter().flat_map(|&at| runs[at].take().unwrap_or_default()));
    }
    reorder(groups, first.0, joined.iter().map(|run| run.groups), &order);
    reorder(objects, first.1, joined.iter().map(|run| run.objects), &order);
}

// Existing private sketch admission cases use this adapter over the canonical Assembly.
#[cfg(test)]
fn assemble_with_sketches<D: Borrow<Drawn>, K: Borrow<DrawnSketch>>(
    record: &Sheet,
    projection: Projection,
    images: &[Group],
    views: impl Iterator<Item = (u64, Vec2, D)>,
    sketches: impl Iterator<Item = (u64, K)>,
) -> Result<(Scene, Vec<ViewState>, Vec<SheetObject>, Vec<SketchState>)> {
    let mut assembly = assemble(record, projection, projection_symbol_line_group(record, LineGroup::DEFAULT), &Set::default(), images, &[], views)?;
    assembly.add_sketches(sketches, |_| 0.0);
    let sketches = std::mem::take(&mut assembly.sketches);
    let (scene, views, objects, _, _, _) = assembly.finish()?;
    Ok((scene, views, objects, sketches))
}

/// The box round what `group` draws: along its lines' paths and its text's outlines, in `fonts`,
/// and round its pictures.
pub(crate) fn group_bounds(group: &Group, fonts: &[Font]) -> Aabb2 {
    group.items.iter().fold(Aabb2::EMPTY, |bounds, item| bounds.union(&item_bounds(item, fonts)))
}

/// The box round what one item of a group paints, as [`group_bounds`] counts it: a text by its glyphs'
/// outlines in `fonts`, empty when its font isn't among them.
pub(crate) fn item_bounds(item: &Item, fonts: &[Font]) -> Aabb2 {
    let mut bounds = Aabb2::EMPTY;
    let mut add = |path: &[Seg2]| path.iter().for_each(|seg| bounds = bounds.union(&seg.bounds()));
    match item {
        Item::Stroke { path, .. } => add(path),
        Item::Fill { region } => region.loops().for_each(|ring| add(&ring.segs)),
        Item::Text(run) => {
            if let Some(font) = font_in(fonts, &run.font) {
                run.outlines(font).for_each(|ring| add(&ring.segs));
            }
        }
        Item::Picture(picture) => bounds = bounds.union(&picture.rect),
    }
    bounds
}

/// `group` moved `by` on paper: each point plus `by`, exactly, so the same lines moved to the same
/// centre are the same bytes however they got there. A piece far shorter than the paper can show
/// can have its ends rounded to one point by the shift: it is left out ([`shifted`]).
pub(crate) fn moved(group: &Group, by: Vec2) -> Group {
    let ring = |l: &Loop2| Loop2 { segs: shifted(&l.segs, by) };
    let items = group.items.iter().filter_map(|item| {
        Some(match item {
            Item::Stroke { path, closed, width_mm, pattern } => {
                let (path, closed) = moved_path(path, *closed, by)?;
                Item::Stroke { path, closed, width_mm: *width_mm, pattern: pattern.clone() }
            }
            Item::Fill { region } => Item::Fill { region: Region2 { outer: ring(&region.outer), holes: region.holes.iter().map(ring).collect() } },
            Item::Text(run) => Item::Text(TextRun { origin: run.origin + by, ..run.clone() }),
            Item::Picture(picture) => Item::Picture(Picture {
                rect: Aabb2 { min: picture.rect.min + by, max: picture.rect.max + by },
                clip: picture.clip.map(|clip| detail_window::moved(clip, by)),
                ..*picture
            }),
        })
    });
    Group { object: group.object, kind: group.kind, items: items.collect() }
}

/// The pieces of `path` moved `by`. A shift changes no radius, sweep, weight or degree, so a piece the
/// paper scene takes ([`Seg2Geom::check`]) but refuses once moved, however large the limit, had its
/// points rounded to one point: it is left out. Any other piece is kept for the scene to judge.
fn shifted(path: &[Seg2], by: Vec2) -> Vec<Seg2> {
    // A shift keeps an arc's radius and angles: no turn, no mirror.
    let moved = |seg: &Seg2| seg.mapped(|p| p + by, ArcMap::turn(0.0, false));
    // The moved piece first: a good piece passes it, so one check is all it costs.
    let collapsed = |was: &Seg2, now: &Seg2| now.check(f64::MAX).is_err() && was.check(MAX_COORDINATE_MM).is_ok();
    path.iter().map(|was| (was, moved(was))).filter(|(was, now)| !collapsed(was, now)).map(|(_, now)| now).collect()
}

/// A stroke's `path` moved `by` ([`shifted`]) and whether it closes: nothing when the shift left out
/// all its pieces, and open when it left a closed path one straight line, which never closes on itself.
fn moved_path(path: &[Seg2], closed: bool, by: Vec2) -> Option<(Vec<Seg2>, bool)> {
    let kept = shifted(path, by);
    if kept.is_empty() && !path.is_empty() {
        return None;
    }
    let closed = closed && (kept.len() == path.len() || !matches!(kept.as_slice(), [Seg2::Line { .. }]));
    Some((kept, closed))
}

/// The first line of view `drawn` the sheet can't take once moved to `centre`, named by what drew it,
/// and why ([`check_path`]); none when the sheet takes every stroke or nothing owns the one refused.
fn refused_line(drawn: &Drawn, centre: Vec2) -> Option<String> {
    let (group, owners) = (drawn.group.as_deref()?, drawn.owners.as_deref()?);
    let (at, why) = group.items.iter().enumerate().find_map(|(at, item)| {
        let Item::Stroke { path, closed, .. } = item else { return None };
        let (path, closed) = moved_path(path, *closed, centre)?;
        check_path(&path, closed).err().map(|why| (at, why))
    })?;
    let (shown, source) = owners.items.get(at).copied().flatten()?;
    let body = owners.bodies.get(shown).map_or("a body", |b| b.body.as_str());
    let line = match source {
        Source::Edge { edge, .. } => format!("{body}'s edge {edge}"),
        Source::Silhouette { face } => format!("the silhouette of {body}'s face {face}"),
    };
    Some(format!("{line} can't be drawn on the sheet: {why}"))
}

/// The text cells of sheet `sheet` of `d` as `s`'s design shows them ([`title_block_text::shown`]).
fn cell_texts(s: &Session, d: &Drawing, sheet: u64) -> Vec<CellText> {
    let Some(at) = d.sheets.iter().position(|x| x.id == sheet && x.title_block.is_some()) else { return Vec::new() };
    let state = s.model.state();
    title_block_text::shown(s, &mut Tree::new(&s.doc, &state), d, at)
}

/// Sheet `record`'s title block text, its cells as `cells` gives them, set on paper in `lettering`'s
/// font and language, a date's hint in the drawing's `dates` format (kept out of the lettering, as no dimension or note shows
/// a date and a change of it draws none of them again): nothing without a block. Also whether a text
/// waits for a font to fall back to, which only the window's sheet leaves to the search's thread
/// (`wait` false).
fn block_text(record: &Sheet, lettering: &Lettering, (dates, as_saved): (DateFormat, bool), cells: &[CellText], wait: bool) -> Result<(Set, bool)> {
    let fonts = PaperFonts::new(&lettering.font, &lettering.language, wait);
    let (mut set, mut pending) = match (&record.title_block, record.title_block_layout().map_err(|e| bad(CMD, e.to_string()))?) {
        (Some(block), Some(placed)) => {
            let laid = title_block_text::lay(block, &placed, &fonts, cells, &lettering.language, dates, as_saved);
            (laid.set(), laid.pending)
        }
        _ => (Set::default(), false),
    };
    // The frame's labels go with the border, which a sheet has with no title block.
    if let Some(border) = &record.border {
        let layout = border.layout(&record.sheet).map_err(|e| bad(CMD, e.to_string()))?;
        let laid = title_block_text::lay_frame(&layout, &fonts);
        let frame = laid.set();
        (set.frame, pending) = (frame.runs, pending || laid.pending);
        set.fonts.extend(frame.fonts);
    }
    Ok((set, pending))
}

/// The tables of sheet `record` of `d`, read from `s`'s design and measured in `lettering`'s font
/// and language, as [`block_text`] sets the block's text; `wait` as there.
fn sheet_tables(s: &Session, d: &Drawing, record: &Sheet, lettering: &Lettering, wait: bool) -> SheetTables {
    crate::drawing_table_paper::sheet_tables(s, d, record, &PaperFonts::new(&lettering.font, &lettering.language, wait))
}

/// Sheet `sheet` of `d`.
fn resolve_paper(d: &Drawing, id: u64) -> Result<std::borrow::Cow<'_, Sheet>> {
    d.resolved_sheet(sheet_of(d, id)?).map_err(|error| bad(CMD, error.to_string()))
}

fn sheet_of(d: &Drawing, sheet: u64) -> Result<&Sheet> {
    d.sheets.iter().map(|s| &**s).find(|s| s.id == sheet).ok_or_else(|| bad(CMD, format!("the drawing has no sheet {}", ids::encode(sheet))))
}

/// The views on sheet `sheet` of `d`, one of `s`'s design's drawings, in id order, each as it draws
/// ([`DrawnView`]: with what `s`'s design hides, for a view that shows only what the design shows)
/// and with its centre.
pub(crate) fn views_on(s: &Session, d: &Drawing, sheet: u64) -> Result<Vec<(u64, DrawnView, Vec2)>> {
    Ok(resolved_on(d, sheet)?.into_iter().map(|(id, view, centre)| (id, DrawnView::of(s, d, view), centre)).collect())
}

/// The views on sheet `sheet` of `d`, in id order, each with its settings resolved and its centre.
fn resolved_on(d: &Drawing, sheet: u64) -> Result<Vec<(u64, ResolvedView, Vec2)>> {
    let fail = |e: DocError| bad(CMD, e.to_string());
    let mut on: Vec<u64> = d.views.iter().filter(|v| v.sheet == sheet).map(|v| v.id).collect();
    on.sort_unstable();
    on.into_iter()
        .map(|id| -> Result<(u64, ResolvedView, Vec2)> { Ok((id, d.resolve_view(id).map_err(fail)?, d.view_centre(id).map_err(fail)?)) })
        .collect()
}

/// A symbol placed on a sheet or one of its views, with what it is drawn from: its definition and
/// the line group its strokes are in (its view's, else its sheet's, else the drawing's).
#[derive(Clone, Debug, PartialEq)]
struct SymbolMark {
    placed: Arc<PlacedSymbol>,
    symbol: Arc<Symbol>,
    line_group: LineGroup,
}

/// The symbols placed on sheet `sheet` of `d` and on its views, in id order. A placement whose
/// definition is missing is left out: the drawing's rules name it.
fn symbols_on(d: &Drawing, sheet: u64) -> Vec<SymbolMark> {
    let mut on: Vec<SymbolMark> = d
        .placed_symbols
        .iter()
        .filter(|placed| d.sheet_of(&placed.anchor).and_then(|at| d.sheets.get(at)).is_some_and(|one| one.id == sheet))
        .filter_map(|placed| {
            let symbol = d.symbols.iter().find(|symbol| symbol.id == placed.symbol)?;
            let line_group = match placed.anchor.view() {
                Some(view) => d.resolve_view(view).ok()?.line_group.value,
                None => d.sheets.iter().find(|one| one.id == sheet)?.line_group.unwrap_or(d.line_group),
            };
            Some(SymbolMark { placed: placed.clone(), symbol: symbol.clone(), line_group })
        })
        .collect();
    on.sort_unstable_by_key(|mark| mark.placed.id);
    on
}

/// The sketches on sheet `sheet`: its own, and its views' (drawn through their view).
fn sketches_on(d: &Drawing, sheet: u64) -> Vec<&Arc<SheetSketch>> {
    let mut on: Vec<_> = d.sketches.iter().filter(|record| d.sketch_sheet(record) == Some(sheet)).collect();
    on.sort_unstable_by_key(|record| record.id);
    on
}

fn fills_on(d: &Drawing, sheet: u64) -> Vec<&Arc<SketchFill>> {
    let on: BTreeSet<_> = sketches_on(d, sheet).into_iter().map(|sketch| sketch.id).collect();
    let mut fills: Vec<_> = d.fills.iter().filter(|fill| on.contains(&fill.sketch)).collect();
    fills.sort_unstable_by_key(|fill| fill.id);
    fills
}

/// `e`'s message without the command's name: a view's reason in a sheet scene.
fn reason(e: EngineError) -> String {
    match e {
        EngineError::BadParams { msg, .. } => msg,
        e => e.to_string(),
    }
}

/// The provider's active drawing cache and the parked caches of drawings shown in other Sheet
/// tiles. Views share their drawing's lines and request tokens across display cameras.
#[derive(Default)]
pub struct Cache {
    /// The drawing it is for.
    drawing: Option<u64>,
    /// Other drawings displayed by live Sheet tiles. Only this root owns the map; parked
    /// entries have no nested caches or kept lines. The host's bounded view registry caps it.
    parked: BTreeMap<u64, Box<Cache>>,
    /// The sheet last extracted: the one [`step`] brings up to date.
    sheet: Option<u64>,
    /// Each view's last drawing, by id.
    views: BTreeMap<u64, Entry>,
    /// The most recent large projections for line-group changes. This store is not
    /// copied into previews, saved drawings or the cache of a closed drawing.
    widths: VecDeque<(u64, u64, Arc<WidthLines>)>,
    #[cfg(test)]
    width_min_bytes: Option<usize>,
    /// Each dimension's last drawing, by id.
    dimensions: BTreeMap<u64, DimensionEntry>,
    sketches: BTreeMap<u64, SketchEntry>,
    fills: BTreeMap<u64, FillEntry>,
    fill_regions: BTreeMap<u64, FillRegionEntry>,
    /// Metadata only: refresh once per document Arc, without evaluating expressions.
    source: Option<(Arc<Document>, Arc<SourceInputs>)>,
    context: Option<(Arc<Drawing>, Arc<SketchContext>)>,
    /// The shown set of the world state views were last drawn from, worked out once for it.
    shown: Option<(Arc<ModelState>, std::result::Result<ShownSet, Unmeasured>)>,
    /// The bodies the views out of date have prepared for their exact lines, and the meshes they
    /// drew the others from, lent to every view's job while views wait, so a sheet's views prepare
    /// each body once (#25781), also those drawn at the same time (#43319). While a job holds them
    /// nothing is let go of. Once no view waits the meshes go
    /// ([`PreparedBodies::rest`]); the rest serves a view drawn again from the same model state, at
    /// another scale or in another style, until the model changes.
    prepared: Option<Arc<PreparedBodies>>,
    /// Recently drawn sections' prepared cut bodies and scale-independent HLR drawings.
    section_prepared: SectionCaches,
    /// Held only between building a new section and accepting or rolling back its command.
    pub(crate) staged_section: Option<Box<StagedSection>>,
    last: Option<Assembled>,
    /// The name of the drawing's file its notes were last read under ([`title_block_text::file_name`]).
    file: Option<String>,
    /// The world state a deferred drawing may draw from: its last [`update`].
    updated: Option<Arc<ModelState>>,
    /// Numbers each view drawn and each read of dimensions, so a scene is assembled again only when
    /// one of its views or dimensions was.
    serial: u64,
    /// The views' lines of each drawing closed, for when it opens again. They outlive the rest.
    kept: KeptLines,
    /// The work asked of [`begin`] last, and the views asked of [`begin_beside`] since: the results
    /// [`finish`] may take.
    requested: Vec<Request>,
    /// The drawing whose page drew `views`, in a preview's copy of the session ([`preview_cache`]): apart
    /// from `drawing`, as the copy holds only the views still valid and nothing else of the page.
    preview_of: Option<u64>,
    /// The bodies pictures are drawn from, for the last world state and design they were read for.
    bodies: Option<Bodies>,
    /// The picture being drawn.
    picturing: Option<Picturing>,
    /// Each image's pixels on the sheet last extracted, by source, and the image being made.
    images: images::Images,
    imaging: Option<images::Imaging>,
    /// The pixel tests a view's pictures may cost together, as the files' pictures carry theirs
    /// ([`crate::drawing_picture::ViewPictures`]): the renderer's [`MAX_PICTURE_PIXEL_TESTS`] when None.
    max_pixel_tests: Option<u64>,
    /// Views drawn, for tests: a move draws none.
    #[cfg(test)]
    projections: usize,
    #[cfg(test)]
    sketch_solves: usize,
    #[cfg(test)]
    fill_solves: usize,
    #[cfg(test)]
    fill_expansions: usize,
    /// Picture bands drawn, for tests: a step draws as many as its budget allows.
    #[cfg(test)]
    bands: usize,
}

/// Work asked for and not taken yet.
struct Request {
    number: u64,
    /// The view whose lines it works out, how it resolved and the world state it draws; none for a
    /// picture's setup or an image's decode.
    view: Option<(u64, DrawnView, Arc<ModelState>)>,
}

/// Only keep substantial projections. Retain no model, raster, hatching or painted group.
/// The source is the input to paper_lines, with the complete per-source piece sequence.
struct WidthLines {
    state: std::sync::Weak<ModelState>,
    lines: crate::drawing_view::Lines,
    bytes: usize,
}

// Judge the retained projection itself. A finely tessellated solid may leave very little ink.
// Keep tiny projections from evicting large ones in the eight available slots.
const WIDTH_MIN_BYTES: usize = 128 << 10;
const WIDTH_KEPT_BYTES: usize = 128 << 20;
const WIDTH_KEPT_VIEWS: usize = 8;

impl WidthLines {
    fn bytes(lines: &crate::drawing_view::Lines) -> usize {
        fn buffer<T>(items: &Vec<T>) -> usize {
            items.capacity().saturating_mul(std::mem::size_of::<T>())
        }
        // Five possible fallback counters in one B-tree node, Arc headers and the store slot.
        let mut bytes = std::mem::size_of::<Self>().saturating_add(1024);
        bytes = bytes.saturating_add(buffer(&lines.lines)).saturating_add(buffer(&lines.threads)).saturating_add(buffer(&lines.made.covered_edges));
        for line in &lines.lines {
            bytes = bytes.saturating_add(buffer(&line.pieces));
            for piece in &line.pieces {
                bytes = bytes.saturating_add(buffer(&piece.path));
            }
        }
        lines.threads.iter().fold(bytes, |n, thread| n.saturating_add(buffer(&thread.pieces)))
    }
}

struct WidthEdit {
    source: Option<Arc<WidthLines>>,
    min_bytes: usize,
}

struct SectionPrepared {
    cut: Cut,
    measured: Option<MeasuredSection>,
    prepared: Box<PreparedBodies>,
    retained: (usize, usize),
}

// Each entry also holds its cut model state, even if it prepared no exact lines.
const MAX_CACHED_SECTIONS: usize = 16;

#[derive(Default)]
struct SectionCaches {
    recent: VecDeque<(u64, SectionPrepared)>,
}

impl SectionCaches {
    fn take(&mut self, id: u64, cut: &Cut) -> SectionPrepared {
        self.remove(id).filter(|section| section.cut == *cut).unwrap_or_else(|| SectionPrepared {
            cut: cut.clone(),
            measured: None,
            prepared: Box::default(),
            retained: (0, 0),
        })
    }

    fn remove(&mut self, id: u64) -> Option<SectionPrepared> {
        let index = self.recent.iter().position(|(view, _)| *view == id)?;
        self.recent.remove(index).map(|(_, section)| section)
    }

    fn keep(&mut self, id: u64, mut section: SectionPrepared) {
        let _ = self.remove(id);
        section.prepared.rest();
        let (bytes, lines) = section.prepared.retained_hlr();
        if bytes > PreparedBodies::KEPT_BYTES || lines > PreparedBodies::KEPT_LINES {
            return;
        }
        section.retained = (bytes, lines);
        self.recent.push_front((id, section));
        let (mut bytes, mut lines) = (0usize, 0usize);
        let count = self
            .recent
            .iter()
            .take(MAX_CACHED_SECTIONS)
            .take_while(|(_, section)| {
                let (next_bytes, next_lines) = section.retained;
                bytes = bytes.saturating_add(next_bytes);
                lines = lines.saturating_add(next_lines);
                bytes <= PreparedBodies::KEPT_BYTES && lines <= PreparedBodies::KEPT_LINES
            })
            .count();
        self.recent.truncate(count);
    }

    /// Each section's store, the one drawn longest ago first.
    fn stores_oldest_first(&mut self) -> Vec<&mut PreparedBodies> {
        self.recent.iter_mut().rev().map(|(_, section)| &mut *section.prepared).collect()
    }

    /// Counts again what each section keeps, after the sheet let go of some of it.
    fn recount(&mut self) {
        for (_, section) in &mut self.recent {
            section.retained = section.prepared.retained_hlr();
        }
    }

    fn prune(&mut self, drawing: &Drawing) {
        self.recent.retain(|(id, _)| drawing.views.iter().any(|view| view.id == *id));
    }
}

#[derive(PartialEq)]
struct SourceInputs {
    units: String,
    defs: Vec<ParamDef>,
}

/// All sketch records participate in the document's cumulative solve-admission budgets.
/// Share this context across entries; view moves do not change it. A record edit conservatively
/// invalidates the sheet's solves, including cached failures caused by another record's budget.
struct SketchContext {
    drawing: Arc<Drawing>,
}

/// Solving admits the complete drawing's structure and cumulative sketch budgets. Every such
/// input participates, even when it belongs to another sheet. A valid numeric move or a new scale
/// of an otherwise unchanged view cannot affect admission (a view's sketch is solved in its plane,
/// and its view's frame places it later): keep its context and avoid solving sketches again.
fn same_sketch_context(was: &Drawing, now: &Drawing) -> bool {
    if was.sketches.len() != now.sketches.len()
        || !was.sketches.iter().zip(&now.sketches).all(|(a, b)| Arc::ptr_eq(a, b))
        || was.views.len() != now.views.len()
    {
        return false;
    }
    let valid = |place| match place {
        ViewPlace::At([x, y]) => is_paper_coordinate(x) && is_paper_coordinate(y),
        ViewPlace::Aligned(along) => is_paper_coordinate(along),
    };
    for (a, b) in was.views.iter().zip(&now.views) {
        if Arc::ptr_eq(a, b) {
            continue;
        }
        if std::mem::discriminant(&a.place) != std::mem::discriminant(&b.place) || !valid(a.place) || !valid(b.place) {
            return false;
        }
        let mut unmoved = (**b).clone();
        unmoved.place = a.place;
        unmoved.settings.scale = a.settings.scale;
        if **a != unmoved {
            return false;
        }
    }
    let mut unmoved = now.clone();
    unmoved.views = was.views.clone();
    *was == unmoved
}

#[derive(Clone)]
struct SketchEntry {
    source: Arc<SourceInputs>,
    context: Arc<SketchContext>,
    drawn: DrawnSketch,
    serial: u64,
}

#[derive(Clone)]
struct FillEntry {
    source: Arc<SourceInputs>,
    context: Arc<SketchContext>,
    drawn: DrawnFill,
    serial: u64,
}

struct FillRegionEntry {
    source: Arc<SourceInputs>,
    context: Arc<SketchContext>,
    regions: FillRegions,
}

/// What a view's lines show: each body of the world state by the occurrences that place it, its
/// definition's body name, whether it is a reference, its geometry where it stands, and its cosmetic
/// threads (which change no geometry, yet draw lines of their own). A world state
/// with the same draws the same lines, so an appearance, or an edit taken back, draws nothing. It
/// keys the whole set, not a view's own bodies: which bodies share a mesh, so the lines' last bits,
/// hangs on all of them ([`crate::mesh_lines`]). Then the same of what each of the view's overlays
/// draws (#13048), empty for one that can't be drawn, so an edit that moves only an overlay's parts
/// draws the view again.
#[derive(Debug, PartialEq)]
pub(crate) struct SourceKey(Vec<Vec<(Vec<u64>, String, bool, u64, Vec<ThreadInfo>)>>);

impl SourceKey {
    /// None when there is nothing to show, or a body's geometry has no key: a view drawn from it
    /// always draws again.
    fn of<'a>(
        shown: &std::result::Result<ShownSet, Unmeasured>,
        overlays: impl IntoIterator<Item = std::result::Result<&'a ShownSet, Unmeasured>>,
    ) -> Option<Arc<SourceKey>> {
        let keys = |set: &ShownSet| {
            let body = |one: &Shown| {
                let body = set.body(one)?;
                if body.reference_error().is_some() {
                    return None;
                }
                let threads = set.state.threads.iter().filter(|t| t.body == body.name).cloned().collect();
                Some((one.path.clone(), one.body.clone(), one.reference, body.geometry_key()?, threads))
            };
            set.bodies.iter().map(body).collect::<Option<Vec<_>>>()
        };
        let mut sets = vec![keys(shown.as_ref().ok()?)?];
        for overlay in overlays {
            sets.push(match overlay {
                Ok(set) => keys(set)?,
                Err(_) => Vec::new(),
            });
        }
        Some(Arc::new(SourceKey(sets)))
    }
}

/// A view's last drawing, and what it was drawn from: the world state (held, so its address can't
/// be reused while it is compared), what that showed, and the view as it drew. Kept whole when its
/// drawing closes, all but its world state ([`Kept::closing`]), so what is added here is kept too.
#[derive(Clone)]
struct Entry {
    state: Arc<ModelState>,
    shows: Option<Arc<SourceKey>>,
    view: DrawnView,
    drawn: Drawn,
    /// Centre annotations last shown with these lines, in view-local paper coordinates.
    marks: Vec<Mark>,
    /// What `marks` were drawn from.
    centre_key: ViewCentreKey,
    serial: u64,
    /// Its pictures' pixels, by source, carried over from its last drawing until drawn again.
    pixels: BTreeMap<u64, Pixels>,
    /// Its reason was replaced when it took a model state that shows the same
    /// ([`keep_what_shows_the_same`]): what drawing it said besides (a section's uncut parts, a
    /// hatch left out) is no longer in it, so a command's read draws it again for its words.
    retold: bool,
}

impl Entry {
    /// The entry without its pictures' pixels, for a copy that shows none; its lines are shared.
    fn without_pixels(&self) -> Entry {
        Entry {
            state: self.state.clone(),
            shows: self.shows.clone(),
            view: self.view.clone(),
            drawn: self.drawn.clone(),
            marks: self.marks.clone(),
            centre_key: self.centre_key.clone(),
            serial: self.serial,
            pixels: BTreeMap::new(),
            retold: self.retold,
        }
    }
}

/// One picture's pixels as [`step`] drew them, centred on its view as its lines are, or why it
/// couldn't be drawn; and what they were drawn from.
#[derive(Clone, Debug)]
struct Pixels {
    grid: PixelGrid,
    rows: std::result::Result<Arc<[u8]>, String>,
    from: DrawnFrom,
    /// The pixel tests it cost: its view's pictures together stay within the renderer's limit.
    tests: u64,
}

impl Pixels {
    /// Drawn from what its picture would be drawn from now.
    fn current(&self, now: &DrawnFrom) -> bool {
        self.from.same(now)
    }
}

/// What a picture's pixels are drawn from: its view's drawing (by serial, which holds the picture's
/// rectangle), the bodies' looks, and the dpi of the sheet the page shows, which sets its grid. The
/// one rule for whether pixels, a picture being drawn or one asked for are still the ones wanted.
#[derive(Clone, Debug)]
struct DrawnFrom {
    serial: u64,
    looks: Arc<Looks>,
    /// None while no sheet is open: no grid, so nothing is drawn.
    dpi: Option<f64>,
}

impl DrawnFrom {
    /// For the pictures of the view `entry` draws, of bodies that look as `looks` says, at `dpi`
    /// ([`dpi_now`]).
    fn of(entry: &Entry, looks: &Arc<Looks>, dpi: Option<f64>) -> DrawnFrom {
        DrawnFrom { serial: entry.serial, looks: looks.clone(), dpi }
    }

    fn same(&self, other: &DrawnFrom) -> bool {
        self.serial == other.serial && Arc::ptr_eq(&self.looks, &other.looks) && self.dpi == other.dpi
    }
}

/// The dpi of the sheet the page shows ([`extract`]'s last), of the drawing open; None with none.
fn dpi_now(s: &Session) -> Option<f64> {
    let (Ok(d), Some(sheet)) = (s.drawing(CMD), s.drawing_scenes.sheet) else { return None };
    sheet_of(d, sheet).ok().map(|sheet| sheet.dpi)
}

/// How the bodies of a world state stand and look in a picture: each body's geometry key and its
/// colours, in the world state's order. Pictures drawn from equal looks are the same pixels. None,
/// equal to no other, when a body's geometry has no key or the bodies couldn't be read.
#[derive(Debug)]
struct Looks(Option<Vec<(u64, Look)>>);

/// A body's colours in a picture, as [`ProductScene`] gives them.
type Look = ([u8; 3], f64, Option<OpaqueSurface>, Option<Transmission>, Vec<FaceAppearance>);

impl PartialEq for Looks {
    fn eq(&self, other: &Looks) -> bool {
        matches!((&self.0, &other.0), (Some(a), Some(b)) if a == b)
    }
}

impl Looks {
    /// `scene`'s, the bodies of world state `state` in its order.
    fn of(state: &ModelState, scene: Option<&ProductScene>) -> Looks {
        let Some(scene) = scene.filter(|scene| scene.meshes.len() == state.bodies.len()) else { return Looks(None) };
        let look = |(body, mesh): (&solidcraft_doc::ModelBody, &solidcraft_render::ProductMesh)| {
            // A partial picture must not reuse pixels from a complete one with the same geometry.
            if mesh.mesh.triangle_count() == 0 {
                return None;
            }
            // Every field named, so a field the renderer gains stops the build here, to be decided: the
            // name never changes pixels, and the geometry key stands for the mesh.
            let solidcraft_render::ProductMesh { name: _, mesh: _, color, opacity, surface, transmission, faces } = mesh;
            Some((body.geometry_key()?, (*color, *opacity, *surface, *transmission, faces.clone())))
        };
        Looks(state.bodies.iter().zip(&scene.meshes).map(look).collect())
    }
}

/// Every body the design places as its pictures draw them ([`crate::product_scene::for_drawing`]),
/// and how they look, read once for the world state and design they are for.
struct Bodies {
    state: Arc<ModelState>,
    doc: Arc<Document>,
    scene: std::result::Result<Arc<ProductScene>, String>,
    looks: Arc<Looks>,
    missing: Vec<MissingReference>,
}

/// The picture [`step`] is drawing, a band at a time, and what it is drawn from.
struct Picturing {
    view: u64,
    source: u64,
    from: DrawnFrom,
    grid: PixelGrid,
    tests: u64,
    rows: PictureRows,
}

impl Entry {
    /// Drawn from another world state than `state` that showed `now`.
    fn shows_the_same(&self, state: &Arc<ModelState>, now: &SourceKey) -> bool {
        !Arc::ptr_eq(&self.state, state) && self.shows.as_deref() == Some(now)
    }
}

/// What one view's centre marks and lines are drawn from, besides its frame and the model: its saved
/// centre annotations, its automatic marks with the kinds they follow, and the drawing's centre style.
/// A linear dimension's extension lines start past them, so it is read again when any of it changes.
#[derive(Clone, Debug, Default, PartialEq)]
struct ViewCentreKey {
    marks: Vec<Arc<solidcraft_doc::drawing::centre_mark::CentreMark>>,
    lines: Vec<Arc<solidcraft_doc::drawing::centre_line::CentreLine>>,
    circles: Vec<Arc<solidcraft_doc::drawing::centre_circle::CentreCircle>>,
    automatic: Option<FollowedMarks>,
    style: Option<CentreStyle>,
}

/// A view's automatic centre marks as they draw: its own rule, and the kinds it follows, which a
/// change to a parent's or to the drawing's can change.
type FollowedMarks = (solidcraft_doc::drawing::view::AutoMarks, solidcraft_doc::drawing::auto_marks::AutoKinds);

/// View `view`'s automatic centre marks as they draw now: none while they are off.
fn followed_marks(d: &Drawing, view: u64) -> Option<FollowedMarks> {
    let rule = d.view(view)?.centre_marks.clone()?;
    Some((rule, d.auto_kinds(view)))
}

impl ViewCentreKey {
    fn of(d: &Drawing, view: u64) -> Self {
        Self {
            marks: d.centre_marks.iter().filter(|m| m.view == view).cloned().collect(),
            lines: d.centre_lines.iter().filter(|l| l.view == view).cloned().collect(),
            circles: d.centre_circles.iter().filter(|c| c.view == view).cloned().collect(),
            automatic: followed_marks(d, view),
            style: Some(d.centre_style()),
        }
    }
}

/// Whether `record`'s layout depends on its view's centre marks and centrelines.
fn uses_centre_strokes(record: &Annotation) -> bool {
    matches!(record, Annotation::Dimension(dim) if matches!(dim.kind, DimensionKind::Linear { .. }))
}

/// Computes view-local centre marks, centrelines and pitch circles for one `view` through `frame`,
/// scanning the host model only when the view has an automatic centre-marks rule.
fn fresh_centre_marks(s: &Session, d: &Drawing, view: u64, frame: Option<ViewFrame>) -> Vec<Mark> {
    let Some(frame) = frame else { return Vec::new() };
    let frames = BTreeMap::from([(view, (frame, Vec2::ZERO))]);
    let automatic = d.view(view).is_some_and(|v| v.centre_marks.is_some()) && crate::drawing_view::unsupported_centre_view(d, view).is_none();
    let shown = if automatic {
        let copy = (!s.pending_moves.is_empty()).then(|| designed(s));
        Some(crate::drawing_view::shown(copy.as_ref().unwrap_or(s)))
    } else {
        None
    };
    marks::centre_groups(s, d, &frames, shown.as_ref())
}

/// View-local centre-mark and centreline strokes for `view`, reading `entry.marks` when current
/// and recomputing them when the view's saved centre annotations changed since `entry` was built.
fn centre_strokes_for_view(s: &Session, d: &Drawing, view: u64, entry: &Entry) -> Vec<(Vec2, Vec2)> {
    if entry.centre_key == ViewCentreKey::of(d, view) {
        marks::centre_strokes(&entry.marks)
    } else {
        marks::centre_strokes(&fresh_centre_marks(s, d, view, entry.drawn.frame))
    }
}

/// A dimension's last drawing, or a note's or a balloon's, and what it was drawn from: its record, the
/// world state, its view's drawing (by serial, which holds its frame), the centre annotations it
/// measures or its leaders end on, the drawing's lettering, for a linear dimension its view's centre
/// annotations, and, for one that reads the document, the document's revision
/// ([`Annotation::reads_document`]). Kept as a view's entry is ([`Entry`]).
#[derive(Clone)]
struct DimensionEntry {
    state: Arc<ModelState>,
    record: Annotation,
    view_serial: u64,
    centres: Vec<Option<MeasuredCentre>>,
    lettering: Lettering,
    centre: ViewCentreKey,
    revision: u64,
    drawn: DrawnDimension,
    serial: u64,
}

/// A centre annotation a dimension measures or a note's leader ends on, as the drawing held it when
/// the record was read: a dimension reads where it is and how far its strokes run along the extension
/// lines, and a leader where it is, so an edit of it reads the record again, and an edit of anything
/// else on the sheet doesn't. Held, so an `Arc` the
/// drawing still shares is the same record, as [`Annotation::is`] holds a dimension's.
#[derive(Clone)]
enum MeasuredCentre {
    Mark(Arc<solidcraft_doc::drawing::centre_mark::CentreMark>),
    Line(Arc<solidcraft_doc::drawing::centre_line::CentreLine>),
    Circle(Arc<solidcraft_doc::drawing::centre_circle::CentreCircle>),
}

impl MeasuredCentre {
    /// The centre annotations `record` measures in `d`, in `DimensionKind::centre_annotations`'s
    /// order, or a note's leaders end on (#32487), each none once deleted: none at all for a balloon.
    fn of(d: &Drawing, record: &Annotation) -> Vec<Option<MeasuredCentre>> {
        let named = match record {
            Annotation::Dimension(dimension) => dimension.kind.centre_annotations(),
            Annotation::Note(note, _) => note.centre_annotations(),
            Annotation::Balloon(_) => return Vec::new(),
        };
        let held = |id: u64| {
            let mark = d.centre_marks.index_of(id).and_then(|at| d.centre_marks.get(at)).map(|m| MeasuredCentre::Mark(m.clone()));
            let line = || d.centre_lines.index_of(id).and_then(|at| d.centre_lines.get(at)).map(|l| MeasuredCentre::Line(l.clone()));
            let circle = || d.centre_circles.index_of(id).and_then(|at| d.centre_circles.get(at)).map(|c| MeasuredCentre::Circle(c.clone()));
            mark.or_else(line).or_else(circle)
        };
        named.into_iter().map(held).collect()
    }

    /// Whether `was` and `now` hold the same records, each the same `Arc`.
    fn same(was: &[Option<MeasuredCentre>], now: &[Option<MeasuredCentre>]) -> bool {
        let one = |pair: (&Option<MeasuredCentre>, &Option<MeasuredCentre>)| match pair {
            (Some(MeasuredCentre::Mark(a)), Some(MeasuredCentre::Mark(b))) => Arc::ptr_eq(a, b),
            (Some(MeasuredCentre::Line(a)), Some(MeasuredCentre::Line(b))) => Arc::ptr_eq(a, b),
            (Some(MeasuredCentre::Circle(a)), Some(MeasuredCentre::Circle(b))) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        was.len() == now.len() && was.iter().zip(now).all(one)
    }
}

/// What a scene is assembled from: the sheet's record, the projection and line group of its symbol,
/// the images and logos on the sheet, each view on it with its entry's serial (0: not drawn yet)
/// and its centre, each dimension read so far with its entry's serial, and the saved centre
/// annotations.
#[derive(PartialEq)]
struct Inputs {
    sheet: Sheet,
    projection: Projection,
    symbol_line_group: Option<LineGroup>,
    images: Vec<Group>,
    logos: Vec<Item>,
    views: Vec<(u64, u64, Vec2)>,
    dimensions: Vec<(u64, u64)>,
    marks: Vec<Arc<solidcraft_doc::drawing::centre_mark::CentreMark>>,
    lines: Vec<Arc<solidcraft_doc::drawing::centre_line::CentreLine>>,
    circles: Vec<Arc<solidcraft_doc::drawing::centre_circle::CentreCircle>>,
    /// The drawing's own centre style, if it has one: a change to it draws the marks again.
    centre_style: Option<solidcraft_doc::drawing::centre_mark::CentreStyle>,
    /// The GD&T frames and datum features in the views, and the standard they are drawn in.
    frames: Vec<Arc<solidcraft_doc::drawing::gdt::FeatureFrame>>,
    datums: Vec<Arc<solidcraft_doc::drawing::gdt::DatumFeature>>,
    /// The weld annotations in the views, with what each draws from.
    welds: Vec<Arc<solidcraft_doc::drawing::weld::WeldAnnotation>>,
    /// The drafting profile id and length decimals when the sheet has weld annotations.
    weld_profile: Option<(String, u8)>,
    gdt_standard: solidcraft_geom::gdt::Standard,
    /// Views whose centre references cannot be read from the host design.
    centre_foreign_views: Vec<u64>,
    /// Views whose flat pattern has no model edges for centre references.
    centre_flat_views: Vec<u64>,
    /// Each view's automatic marks, with the kinds they follow.
    automatic: Vec<(u64, FollowedMarks)>,
    sketches: Vec<(u64, u64)>,
    fills: Vec<(u64, u64)>,
    /// The symbols placed on the sheet or its views, with what each draws from.
    symbols: Vec<SymbolMark>,
}

/// The last answer of [`extract`], for the sheet, drawing, design, world state, lettering and serial
/// it was for: the same six again return it as it is. Its title block's cells and their text set on
/// paper hold for the same first five ([`Assembled::reads`]), so views drawn set no text, and its
/// scene is used again for the same inputs, cells and faces.
struct Assembled {
    sheet: u64,
    drawing: Arc<Drawing>,
    doc: Arc<Document>,
    state: Arc<ModelState>,
    lettering: Lettering,
    /// The drawing's file, which its fields can name: saving under another name changes nothing else here.
    file: Option<String>,
    cells: Vec<CellText>,
    text: Arc<Set>,
    /// The sheet's own notes and revision tags, set with its block.
    notes: Arc<Vec<SheetText>>,
    /// Its views' labels, set with its block.
    labels: Arc<Vec<SetLabel>>,
    /// The sheet's tables, read with the block's text and for the same five.
    tables: Arc<SheetTables>,
    /// Whether a text of the block, of a note on the sheet, of a label or of a table waits for a font to fall back to: until it
    /// doesn't, the block is set again on each [`extract`], and the sheet put together with it is never reused.
    pending: bool,
    serial: u64,
    inputs: Inputs,
    reference_statuses: Vec<(u64, bool, Option<String>)>,
    /// What the design hid for each of its views that shows only what the design shows, in their
    /// order (#22107): an eye toggle changes none of the rest, and its views are then out of date.
    designs: Vec<Option<Arc<DesignHidden>>>,
    answer: SheetView,
}

impl Assembled {
    /// Whether it was read from sheet `sheet` of `d`, `doc`, `state` and `lettering`, in the file `file`,
    /// all as they are.
    fn reads(&self, sheet: u64, d: &Arc<Drawing>, doc: &Arc<Document>, state: &Arc<ModelState>, lettering: &Lettering, file: Option<&str>) -> bool {
        self.sheet == sheet
            && self.file.as_deref() == file
            && self.lettering == *lettering
            && Arc::ptr_eq(&self.drawing, d)
            && Arc::ptr_eq(&self.doc, doc)
            && Arc::ptr_eq(&self.state, state)
    }
}

/// The heap a sheet keeps between drawings at most, all its stores together: the design's and each
/// section's prepared bodies, meshes, the index over them, the scenes `hlr` drew and original
/// strokes kept for another break edit, and projections for line-group changes ([`Cache::keep_within`]). Each store has its own caps too;
/// this one bounds their sum.
const SHEET_KEPT_BYTES: usize = 512 << 20;

impl Cache {
    /// Lets go of what the sheet keeps until its stores together hold at most `most` bytes: each
    /// kind in turn, quickest to make again first ([`KeptKind::ALL`]), from the section drawn longest
    /// ago to the design's own store last. Reserve a bounded share for recent line-group edits.
    /// Within the balance, optional break-edit sources go first, oldest view first;
    /// discarding them changes no drawing, and preflight can project them again when needed.
    fn keep_within(&mut self, most: usize) {
        let budget = most.min(WIDTH_KEPT_BYTES);
        let mut remaining = budget;
        self.widths.retain(|(id, serial, source)| {
            if source.bytes > remaining || !self.views.get(id).is_some_and(|e| e.serial == *serial && !e.retold) {
                return false;
            }
            remaining -= source.bytes;
            true
        });
        let most = most - (budget - remaining);
        let mut stores: Vec<&mut PreparedBodies> = self.section_prepared.stores_oldest_first();
        // While a view's job holds them they can't go: the last view taken in counts them.
        if let Some(prepared) = self.prepared.as_mut().and_then(Arc::get_mut) {
            stores.push(prepared);
        }
        let sources = self.views.values().map(|entry| entry.drawn.break_source_bytes()).fold(0usize, usize::saturating_add);
        let held = stores.iter().flat_map(|store| KeptKind::ALL.map(|kind| store.kept_bytes(kind))).fold(sources, usize::saturating_add);
        let mut over = held.saturating_sub(most);
        if over > 0 && sources > 0 {
            let mut views: Vec<_> = self.views.values_mut().collect();
            views.sort_by_key(|entry| entry.serial);
            for entry in views {
                if over == 0 {
                    break;
                }
                over = over.saturating_sub(entry.drawn.break_source_bytes());
                entry.drawn.unbroken = None;
            }
        }
        for kind in KeptKind::ALL {
            for store in &mut stores {
                if over == 0 {
                    break;
                }
                let before = store.kept_bytes(kind);
                store.shrink(kind, before.saturating_sub(over));
                over = over.saturating_sub(before.saturating_sub(store.kept_bytes(kind)));
            }
        }
        self.section_prepared.recount();
    }

    /// The bodies prepared so far, for a view of `state`, which they are carried to
    /// ([`PreparedBodies::carry`]). While a job draws another state from them it keeps them, and this
    /// state starts with none.
    fn lend_prepared(&mut self, state: &Arc<ModelState>) -> Arc<PreparedBodies> {
        let prepared = self.prepared.get_or_insert_with(Arc::default);
        if !prepared.carried_to(state) {
            if Arc::get_mut(prepared).is_none() {
                *prepared = Arc::default();
            }
            if let Some(prepared) = Arc::get_mut(prepared) {
                prepared.carry(state);
            }
        }
        prepared.clone()
    }

    /// [`PreparedBodies::rest`], once no view's job holds them.
    fn rest_prepared(&mut self) {
        if let Some(prepared) = self.prepared.as_mut().and_then(Arc::get_mut) {
            prepared.rest();
        }
    }

    /// Makes `request` the one asked for, in place of every earlier one.
    fn ask(&mut self, request: Request) {
        self.requested = vec![request];
    }

    /// Whether `number` is still asked for, which it is no longer.
    fn answered(&mut self, number: u64) -> bool {
        let before = self.requested.len();
        self.requested.retain(|request| request.number != number);
        self.requested.len() < before
    }

    /// Takes back what a view's job prepared when [`finish_view`] drops its lines (cancelled, or asked
    /// from what has changed since): the next view's job carries it to its own world state
    /// ([`PreparedBodies::carry`]) instead of preparing every body again. What another view put back
    /// meanwhile stays.
    fn take_back(&mut self, view: u64, prepared: Option<Arc<PreparedBodies>>, section: Option<Box<SectionPrepared>>) {
        if self.prepared.is_none() {
            self.prepared = prepared;
        } else {
            drop(prepared);
        }
        if let Some(section) = section
            && !self.section_prepared.recent.iter().any(|(id, _)| *id == view)
        {
            self.section_prepared.keep(view, *section);
        }
        self.keep_within(SHEET_KEPT_BYTES);
    }

    /// What [`as_shown`] reads of the drawing open, for a copy of the session that exports it
    /// ([`Session::scratch_as_shown`]): the world state its last [`update`] took, each view's and
    /// dimension's last drawing, and the serial they were numbered to, so the copy's numbers never
    /// repeat theirs. Also the lines kept for `open` when it closed, if nothing has read it since it
    /// opened again, so the copy takes them back as the session would ([`Self::take_kept`]). Not the lines
    /// kept for other drawings, the last answer or a request in flight, which only the session's own
    /// page uses; the drawing and sheet are set by the read.
    pub(crate) fn shown_copy(&self, open: Option<u64>) -> Cache {
        let source = if self.drawing == open { Some(self) } else { open.and_then(|id| self.parked.get(&id).map(Box::as_ref)) };
        let Some(source) = source else { return Cache { kept: self.kept.copy_of(open), ..Cache::default() } };
        Cache {
            views: source.views.clone(),
            dimensions: source.dimensions.clone(),
            sketches: source.sketches.clone(),
            fills: source.fills.clone(),
            updated: source.updated.clone(),
            serial: source.serial,
            kept: self.kept.copy_of(open),
            // The inputs the sketches and fills above were solved from, so the copy compares the same
            // `Arc`s and does not call an unchanged one out of date.
            source: source.source.clone(),
            context: source.context.clone(),
            ..Cache::default()
        }
    }

    /// Takes from `read`, the cache of a copy that read the drawing beside the window, each view it
    /// drew of `state` that this cache doesn't hold as it draws now, with that view's dimensions and
    /// notes, numbered again from this cache's serial.
    fn take_views(&mut self, read: Cache, state: &Arc<ModelState>) {
        for (id, mut entry) in read.views {
            if !Arc::ptr_eq(&entry.state, state) || self.fresh(id, state, &entry.view) {
                continue;
            }
            let was = entry.serial;
            self.serial = self.serial.wrapping_add(1);
            let view_serial = self.serial;
            entry.serial = view_serial;
            entry.pixels = self.views.remove(&id).map(|held| held.pixels).unwrap_or_default();
            self.views.insert(id, entry);
            for (record, held) in read.dimensions.iter().filter(|(_, held)| held.view_serial == was && held.record.view() == id) {
                self.dimensions.insert(*record, DimensionEntry { view_serial, serial: view_serial, ..held.clone() });
            }
        }
        self.keep_within(SHEET_KEPT_BYTES);
    }

    /// Drawing `drawing`'s entries kept when it closed, back as its views' and dimensions', numbered
    /// again from the cache's serial, which started over at the close. Drawn from a world state that
    /// has gone ([`Kept::closing`]), so each view is out of date until [`keep_what_shows_the_same`]
    /// finds it shows the same, and each dimension is read again once its view is up to date (its
    /// `view_serial`, from before the close, never matches its view's new one either). A held drawing
    /// draws neither, so it shows them as they were.
    fn take_kept(&mut self, drawing: u64) {
        self.section_prepared = SectionCaches::default();
        let Kept { views, dimensions, sketches, fills } = self.kept.take(drawing);
        for (id, mut entry) in views {
            self.serial += 1;
            entry.serial = self.serial;
            self.views.insert(id, entry);
        }
        for (id, mut entry) in dimensions {
            self.serial += 1;
            entry.serial = self.serial;
            self.dimensions.insert(id, entry);
        }
        for (id, kept) in fills {
            self.serial = self.serial.wrapping_add(1);
            self.fills.insert(id, FillEntry { source: kept.source, context: kept.context, drawn: kept.drawn, serial: self.serial });
        }
        for (id, kept) in sketches {
            self.serial = self.serial.wrapping_add(1);
            let entry = SketchEntry { source: kept.source, context: kept.context, drawn: kept.drawn, serial: self.serial };
            self.sketches.insert(id, entry);
        }
    }

    /// `d` is deferred, and `state` isn't the one its last [`update`] took.
    fn holds(&self, d: &Drawing, state: &Arc<ModelState>) -> bool {
        d.updates == Updates::Deferred && !self.updated.as_ref().is_some_and(|updated| Arc::ptr_eq(updated, state))
    }

    /// Hands view `id` back to its job: it keeps its lines, drawn from a world state that has gone (as
    /// [`Self::take_kept`]'s are), so it is out of date until its job draws it and its records again.
    /// A change to the cache, so [`extract`] doesn't give its last answer again.
    fn redraw(&mut self, id: u64) {
        if let Some(entry) = self.views.get_mut(&id) {
            entry.state = Arc::default();
            self.serial += 1;
        }
    }

    /// Each view of `on` with its centre and its box from there as the cache last drew it, or none: what
    /// [`neighbours`] reads.
    fn boxes(&self, on: &[(u64, DrawnView, Vec2)]) -> Vec<(u64, Vec2, Option<Aabb2>)> {
        on.iter().map(|(id, _, centre)| (*id, *centre, self.views.get(id).and_then(|e| e.drawn.boundary))).collect()
    }

    /// Whether view `id`, drawing as `view` now, was last drawn so, from `state`.
    fn fresh(&self, id: u64, state: &Arc<ModelState>, view: &DrawnView) -> bool {
        self.views.get(&id).is_some_and(|e| Arc::ptr_eq(&e.state, state) && e.view == *view && !e.drawn.mesh_recovered())
    }

    /// Only a line-group change may borrow the previous projection. The normal
    /// job still checks its request and document revision before accepting the result.
    fn width_edit(&self, id: u64, state: &Arc<ModelState>, view: &DrawnView) -> Option<WidthEdit> {
        let strokes = |style| matches!(style, VisualStyle::Visible | VisualStyle::VisibleHidden);
        if view.flat.is_some()
            || view.cut.as_ref().is_some_and(|cut| cut.faces_only.is_some())
            || !view.overlays.value.is_empty()
            || !strokes(view.visual_style.value)
            || !strokes(view.reference_style.value)
        {
            return None;
        }
        let source = self.widths.iter().find(|(v, ..)| *v == id).and_then(|(_, serial, source)| {
            let entry = self.views.get(&id)?;
            if entry.serial != *serial
                || entry.retold
                || entry.drawn.status != Status::Drawn
                || entry.drawn.tessellation_failure.is_some()
                || !Arc::ptr_eq(&entry.state, state)
                || entry.view.line_group == view.line_group
            {
                return None;
            }
            let mut expected = entry.view.clone();
            expected.view.line_group = view.line_group;
            (expected == *view).then(|| source.clone())
        });
        let min_bytes = WIDTH_MIN_BYTES;
        #[cfg(test)]
        let min_bytes = self.width_min_bytes.unwrap_or(min_bytes);
        Some(WidthEdit { source, min_bytes })
    }

    /// What sheet `record` of `d`, holding the views `on` ([`views_on`]), is assembled from now.
    fn inputs(&self, d: &Drawing, record: &Sheet, on: &[(u64, DrawnView, Vec2)]) -> Inputs {
        let serial = |id: &u64| self.views.get(id).map_or(0, |e| e.serial);
        let ids: BTreeSet<_> = on.iter().map(|(id, _, _)| *id).collect();
        let marks = d.centre_marks.iter().filter(|mark| ids.contains(&mark.view)).cloned().collect();
        let lines = d.centre_lines.iter().filter(|line| ids.contains(&line.view)).cloned().collect();
        let circles = d.centre_circles.iter().filter(|circle| ids.contains(&circle.view)).cloned().collect();
        let frames = d.feature_frames.iter().filter(|f| ids.contains(&f.view)).cloned().collect();
        let datums = d.datum_features.iter().filter(|x| ids.contains(&x.view)).cloned().collect();
        let welds: Vec<_> = d.weld_annotations.iter().filter(|w| ids.contains(&w.view)).cloned().collect();
        let weld_profile = (!welds.is_empty()).then(|| {
            let profile = d.drafting_profile();
            (profile.id.clone(), profile.length_decimals)
        });
        let automatic =
            d.views.iter().filter(|view| ids.contains(&view.id)).filter_map(|view| Some((view.id, followed_marks(d, view.id)?))).collect();
        let images = crate::drawing_pictures::groups(d, record.id);
        let logos = crate::drawing_pictures::logo_items(d, record.id);
        let views = on.iter().map(|(id, _, centre)| (*id, serial(id), *centre)).collect();
        let centre_foreign_views = on.iter().filter_map(|(id, _, _)| crate::drawing_view::centre_on_another_design(d, *id).then_some(*id)).collect();
        let centre_flat_views = on.iter().filter_map(|(id, _, _)| crate::drawing_view::no_model_edges(d, *id).map(|_| *id)).collect();
        let read = dimensions_on(d, on.iter().map(|(id, ..)| *id));
        let dimensions = read.iter().filter_map(|record| self.dimensions.get(&record.id()).map(|e| (record.id(), e.serial))).collect();
        let sketches = sketches_on(d, record.id).iter().map(|record| (record.id, self.sketches.get(&record.id).map_or(0, |e| e.serial))).collect();
        let fills = fills_on(d, record.id).iter().map(|record| (record.id, self.fills.get(&record.id).map_or(0, |e| e.serial))).collect();
        Inputs {
            sheet: record.clone(),
            projection: d.projection,
            symbol_line_group: projection_symbol_line_group(record, d.line_group),
            images,
            logos,
            views,
            dimensions,
            sketches,
            fills,
            symbols: symbols_on(d, record.id),
            marks,
            lines,
            circles,
            centre_style: d.centre_style,
            frames,
            datums,
            welds,
            weld_profile,
            gdt_standard: d.gdt_standard_in_use(),
            centre_foreign_views,
            centre_flat_views,
            automatic,
        }
    }

    /// The views of the last scene assembled, while it is still its sheet's scene: the sheet as `d`
    /// has it, holding the same views, none drawn again since. So a view in it is on that sheet.
    fn assembled(&self, d: &Drawing) -> Option<&[ViewState]> {
        let last = self.last.as_ref()?;
        // Only the views' ids and centres are read, so each is taken with its own choices alone.
        let on: Vec<(u64, DrawnView, Vec2)> =
            resolved_on(d, last.sheet).ok()?.into_iter().map(|(id, view, centre)| (id, DrawnView::own(view), centre)).collect();
        (self.inputs(d, resolve_paper(d, last.sheet).ok()?.as_ref(), &on) == last.inputs).then_some(last.answer.views.as_slice())
    }

    fn fresh_sketch(&self, id: u64, source: &Arc<SourceInputs>, context: &Arc<SketchContext>) -> bool {
        self.sketches.get(&id).is_some_and(|e| Arc::ptr_eq(&e.source, source) && Arc::ptr_eq(&e.context, context))
    }

    fn fresh_fill(&self, id: u64, source: &Arc<SourceInputs>, context: &Arc<SketchContext>) -> bool {
        self.fills.get(&id).is_some_and(|entry| Arc::ptr_eq(&entry.source, source) && Arc::ptr_eq(&entry.context, context))
    }

    fn sketch_inputs(&mut self, doc: &Arc<Document>, drawing: &Arc<Drawing>) -> (Arc<SourceInputs>, Arc<SketchContext>) {
        let source = match &self.source {
            Some((was, source)) if Arc::ptr_eq(was, doc) => source.clone(),
            _ => {
                let next = SourceInputs { units: doc.units.clone(), defs: doc.param_defs() };
                match &self.source {
                    Some((_, source)) if **source == next => source.clone(),
                    _ => Arc::new(next),
                }
            }
        };
        self.source = Some((doc.clone(), source.clone()));
        let context = match &self.context {
            Some((was, context)) if Arc::ptr_eq(was, drawing) || same_sketch_context(&context.drawing, drawing) => context.clone(),
            _ => Arc::new(SketchContext { drawing: drawing.clone() }),
        };
        self.context = Some((drawing.clone(), context.clone()));
        (source, context)
    }

    /// Keeps `records` as `lines` drew them from the centre annotations of `d`, at the document's
    /// `revision`, numbered with the cache's serial.
    #[allow(clippy::too_many_arguments)]
    fn keep_dimensions(
        &mut self,
        records: Vec<Annotation>,
        lines: Vec<DrawnDimension>,
        state: &Arc<ModelState>,
        view_serial: u64,
        lettering: &Lettering,
        revision: u64,
        d: &Drawing,
    ) {
        let serial = self.serial;
        let mut keys: BTreeMap<u64, ViewCentreKey> = BTreeMap::new();
        for (record, drawn) in records.into_iter().zip(lines) {
            let centres = MeasuredCentre::of(d, &record);
            let centre = if uses_centre_strokes(&record) {
                keys.entry(record.view()).or_insert_with(|| ViewCentreKey::of(d, record.view())).clone()
            } else {
                ViewCentreKey::default()
            };
            let entry =
                DimensionEntry { state: state.clone(), record, view_serial, centres, lettering: lettering.clone(), centre, revision, drawn, serial };
            self.dimensions.insert(entry.record.id(), entry);
        }
    }

    /// The dimensions and notes of the views `on`, by view and id, to read again: each whose view is
    /// up to date, last drawn from another record, model, drawing of its view, or lettering, or a note
    /// read at another `revision`.
    fn stale_dimensions(
        &self,
        d: &Drawing,
        on: &[(u64, DrawnView, Vec2)],
        state: &Arc<ModelState>,
        lettering: &Lettering,
        revision: u64,
    ) -> Vec<Annotation> {
        self.dimensions_where(d, on, state, lettering, revision, |current| current.is_none())
    }

    /// The dimensions of the views `on`, by view and id, read as they are now but with text that
    /// waits for its font: [`extract`] sets it, as it has no lines to draw again.
    fn waiting_dimensions(
        &self,
        d: &Drawing,
        on: &[(u64, DrawnView, Vec2)],
        state: &Arc<ModelState>,
        lettering: &Lettering,
        revision: u64,
    ) -> Vec<Annotation> {
        self.dimensions_where(d, on, state, lettering, revision, |current| current.is_some_and(|e| e.drawn.pending))
    }

    /// The dimensions and notes of the up-to-date views `on` that `keep` takes, given each one's entry
    /// when it was read from this record, model, drawing of its view and lettering, and a note's at this
    /// `revision`.
    fn dimensions_where(
        &self,
        d: &Drawing,
        on: &[(u64, DrawnView, Vec2)],
        state: &Arc<ModelState>,
        lettering: &Lettering,
        revision: u64,
        keep: impl Fn(Option<&DimensionEntry>) -> bool,
    ) -> Vec<Annotation> {
        let fresh = on.iter().filter(|(id, view, _)| self.fresh(*id, state, view));
        let serials: BTreeMap<u64, u64> = fresh.filter_map(|(id, ..)| self.views.get(id).map(|e| (*id, e.serial))).collect();
        // An ordinate set laid out to keep off other views that have moved or changed since, or among a
        // paper of another size, is read again: its own sheet's (`on` may hold several sheets').
        let near = all_neighbours(d, &self.boxes(on));
        let centre_keys: BTreeMap<u64, ViewCentreKey> = serials.keys().map(|&id| (id, ViewCentreKey::of(d, id))).collect();
        let current = |record: &Annotation, serial: u64| {
            let kept_off = match record {
                Annotation::Dimension(r) if keeps_off_views(r) => near.get(&r.view).map_or(&[][..], Vec::as_slice),
                _ => &[][..],
            };
            let read_now = |e: &&DimensionEntry| {
                e.record.is(record)
                    && Arc::ptr_eq(&e.state, state)
                    && e.view_serial == serial
                    && MeasuredCentre::same(&e.centres, &MeasuredCentre::of(d, record))
                    && e.lettering == *lettering
                    && e.drawn.neighbours == kept_off
                    && (!uses_centre_strokes(record) || centre_keys.get(&record.view()).is_some_and(|k| e.centre == *k))
            };
            self.dimensions.get(&record.id()).filter(read_now).filter(|e| !record.reads_document() || e.revision == revision)
        };
        let mut found = dimensions_on(d, serials.keys().copied());
        found.retain(|record| serials.get(&record.view()).is_some_and(|serial| keep(current(record, *serial))));
        found
    }
}

/// Where one view of a drawing stands with the provider ([`standing`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ViewStanding {
    pub view: u64,
    pub sheet: u64,
    /// `current`, `out_of_date` (not drawn yet, or drawn from another model or with other settings
    /// than it has now), `placeholder` or `failed`.
    pub status: &'static str,
    /// Why, for a placeholder or a failed view.
    pub reason: Option<String>,
}

/// Where the drawing open stands with the provider ([`standing`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    /// Each view, in id order.
    pub views: Vec<ViewStanding>,
    /// The dimensions, notes and balloons its sheets show as they last were ([`out_of_date_annotations`]).
    pub annotations: Vec<u64>,
}

/// Each view of `d`, the drawing open, in id order, as the provider last drew it, whichever sheet it
/// is on, and the dimensions and notes shown as they last were. It reads the cache, caught up first
/// ([`catch_up`]): nothing is drawn. A view that drew but didn't fit its sheet's scene is as the last
/// assembly left it, while that is still its sheet's scene ([`Cache::assembled`]).
pub fn standing(s: &mut Session, d: &Drawing) -> Standing {
    forget_closed(s);
    let state = s.world_state().ok();
    if let Some(state) = &state {
        catch_up(s, d, d.views.iter().map(|v| v.id), state);
    }
    let lettering = Lettering::of(s, d);
    let revision = s.revision;
    let cache = &s.drawing_scenes;
    let assembled = cache.assembled(d).unwrap_or_default();
    let in_assembly = |id: u64| assembled.binary_search_by_key(&id, |v| v.view).ok().and_then(|at| assembled.get(at));
    let one = |view: &Arc<View>| {
        let fresh = drawn_view(s, d, view.id).is_ok_and(|drawn| state.as_ref().is_some_and(|state| cache.fresh(view.id, state, &drawn)));
        let (status, reason) = match cache.views.get(&view.id).filter(|_| fresh) {
            Some(entry) => {
                let status = in_assembly(view.id).map_or(&entry.drawn.status, |v| &v.status);
                (if *status == Status::Drawn { "current" } else { status.name() }, status.reason())
            }
            None => ("out_of_date", None),
        };
        ViewStanding { view: view.id, sheet: view.sheet, status, reason }
    };
    let views: Vec<ViewStanding> = d.views.iter().map(one).collect();
    let stale: Vec<u64> = views.iter().filter(|v| v.status == "out_of_date").map(|v| v.view).collect();
    // Every sheet's views as `extract` takes one sheet's (`views_on`), but each on its own, so one
    // that can't be placed leaves out only its own dimensions and notes.
    let on: Vec<(u64, DrawnView, Vec2)> =
        d.views.iter().filter_map(|v| Some((v.id, drawn_view(s, d, v.id).ok()?, d.view_centre(v.id).ok()?))).collect();
    let stale_dimensions = state.as_ref().map_or_else(Vec::new, |state| cache.stale_dimensions(d, &on, state, &lettering, revision));
    // By id alone: its readers ask after a dimension, note or balloon by its id.
    let up_to_date = stale_dimensions.iter().map(|record| (record.id(), record.kind()));
    let annotations = out_of_date_annotations(d, &stale, up_to_date).into_iter().map(|(id, _)| id).collect();
    Standing { views, annotations }
}

/// Sheet `sheet` of the drawing open, as the provider last drew it: at once, as nothing is drawn
/// here. The first call for a sheet gives its border, with every view out of date.
pub fn extract(s: &mut Session, sheet: u64) -> Result<SheetView> {
    extract_waiting(s, sheet, false)
}

/// [`extract`]; `wait`: the fonts its texts fall back to are searched for here, as [`build`] does,
/// for a reader that keeps what it gets ([`as_shown`]).
fn extract_waiting(s: &mut Session, sheet: u64, wait: bool) -> Result<SheetView> {
    forget_closed(s);
    let d = s.drawing(CMD)?.clone();
    let state = s.world_state()?;
    let lettering = Lettering::of(s, &d);
    let on = views_on(s, &d, sheet)?;
    let handed_back = set_waiting_dimensions(s, &d, &on, &state, &lettering, wait);
    let revision = s.revision;
    let has_marks = !d.centre_marks.is_empty()
        || !d.centre_lines.is_empty()
        || !d.centre_circles.is_empty()
        || !d.feature_frames.is_empty()
        || !d.datum_features.is_empty()
        || !d.weld_annotations.is_empty()
        || d.views.iter().any(|v| v.centre_marks.is_some());
    let reference_statuses: Vec<_> =
        if has_marks { s.model.results.iter().map(|r| (r.id, r.skipped, r.error.clone())).collect() } else { Vec::new() };
    let designs: Vec<Option<Arc<DesignHidden>>> = on.iter().map(|(_, view, _)| view.design.clone()).collect();
    let file = title_block_text::file_name(s, &d);
    let last = s.drawing_scenes.last.as_ref().filter(|last| !last.pending && last.reads(sheet, &d, &s.doc, &state, &lettering, file.as_deref()));
    if let Some(last) = last
        && last.serial == s.drawing_scenes.serial
        && last.reference_statuses == reference_statuses
        && last.designs == designs
        && !on.iter().any(|(id, ..)| s.drawing_scenes.views.get(id).is_some_and(|e| e.drawn.mesh_recovered()))
    {
        return Ok(last.answer.clone());
    }
    let resolved = resolve_paper(&d, sheet)?;
    let record = resolved.as_ref();
    // The title block's cells, the sheet's notes, its views' labels and its tables are read and set again only for another
    // sheet, drawing, design, file name, model or lettering (a name or a mass can change them), not for each view drawn.
    let (cells, text, notes, labels, tables, pending) = match last {
        Some(last) => (last.cells.clone(), last.text.clone(), last.notes.clone(), last.labels.clone(), last.tables.clone(), false),
        None => {
            let cells = cell_texts(s, &d, sheet);
            let (text, block_pending) = block_text(record, &lettering, (d.dates, d.prints_as_saved), &cells, wait)?;
            let (notes, notes_pending) = sheet_texts(s, &d, sheet, &lettering, wait);
            let (labels, labels_pending) = view_labels(&d, d.views.iter().map(|v| &**v).filter(|v| labels_on(&d, v, sheet)), &lettering, wait);
            let tables = sheet_tables(s, &d, record, &lettering, wait);
            let pending = block_pending || notes_pending || labels_pending || tables.pending;
            (cells, Arc::new(text), Arc::new(notes), Arc::new(labels), Arc::new(tables), pending)
        }
    };
    let doc = s.doc.clone();
    s.drawing_scenes.sheet = Some(sheet);
    catch_up(s, &d, on.iter().map(|(id, ..)| *id), &state);
    let cache = &mut s.drawing_scenes;
    let sketches = sketches_on(&d, sheet);
    let fills = fills_on(&d, sheet);
    let (source, context) = cache.sketch_inputs(&s.doc, &d);
    let stale_sketches = sketches.iter().filter(|record| !cache.fresh_sketch(record.id, &source, &context)).map(|record| record.id).collect();
    let kept: BTreeSet<u64> = d.sketches.iter().map(|record| record.id).collect();
    cache.sketches.retain(|id, _| kept.contains(id));
    let stale_fills = fills.iter().filter(|fill| !cache.fresh_fill(fill.id, &source, &context)).map(|fill| fill.id).collect();
    let kept: BTreeSet<_> = d.fills.iter().map(|fill| fill.id).collect();
    cache.fills.retain(|id, _| kept.contains(id));
    let kept: BTreeSet<_> = d.fills.iter().map(|fill| fill.sketch).collect();
    cache.fill_regions.retain(|id, _| kept.contains(id));
    let stale = on.iter().filter(|(id, view, _)| !cache.fresh(*id, &state, view)).map(|(id, ..)| *id).collect();
    let out_of_date = cache.stale_dimensions(&d, &on, &state, &lettering, revision);
    let of = |kind: ObjectKind| out_of_date.iter().filter(|record| record.kind() == kind).map(Annotation::id).collect::<Vec<u64>>();
    let (stale_dimensions, stale_notes, stale_balloons) = (of(ObjectKind::Dimension), of(ObjectKind::Note), of(ObjectKind::Balloon));
    let mut waiting_for_fonts = pending || handed_back || !cache.waiting_dimensions(&d, &on, &state, &lettering, revision).is_empty();
    let inputs = cache.inputs(&d, record, &on);
    let mut marks_pending = false;
    let (
        scene,
        views,
        objects,
        dimensions,
        notes_drawn,
        balloons,
        table_states,
        tags,
        sketches,
        fills,
        annotation_failures,
        cuts,
        auto_marks,
        centres,
        mark_middles,
        generation,
    ) = match cache.last.take() {
        // Text set while a font was looked for can differ with the same cells and faces.
        Some(last)
            if !last.pending
                && !pending
                && (inputs.welds.is_empty() || last.lettering == lettering)
                // A frame writes its tolerance in the drawing's units, with its decimal mark.
                && (inputs.frames.is_empty() || (last.lettering.units == lettering.units && last.lettering.marker == lettering.marker))
                && last.inputs == inputs
                && last.cells == cells
                // The block's text whole: a label's words or a date's hint can change with no cell's value.
                && (Arc::ptr_eq(&last.text, &text) || last.text.same(&text))
                && last.notes == notes
                && last.labels == labels
                && last.tables == tables
                && last.reference_statuses == reference_statuses
                && ((inputs.marks.is_empty()
                    && inputs.lines.is_empty()
                    && inputs.frames.is_empty()
                    && inputs.datums.is_empty()
                    && inputs.welds.is_empty()
                    && inputs.automatic.is_empty())
                    || Arc::ptr_eq(&last.state, &state)) =>
        {
            let answer = last.answer;
            (
                answer.scene,
                answer.views,
                answer.objects,
                answer.dimensions,
                answer.notes,
                answer.balloons,
                answer.tables,
                answer.tags,
                answer.sketches,
                answer.fills,
                answer.annotation_failures,
                answer.cuts,
                answer.auto_marks,
                answer.centres,
                answer.mark_middles,
                answer.generation,
            )
        }
        _ => {
            // Views and annotations no longer in the drawing are forgotten: each holds a world state.
            let kept: BTreeSet<u64> = d.views.iter().map(|v| v.id).collect();
            cache.views.retain(|id, _| kept.contains(id));
            cache.dimensions.retain(|id, _| d.dimension(*id).is_some() || d.notes.by_id(*id).is_some() || d.balloons.by_id(*id).is_some());
            let drawn = on.iter().filter_map(|(id, _, centre)| cache.views.get(id).map(|e| (*id, *centre, &e.drawn)));
            let mut assembly = assemble(record, inputs.projection, inputs.symbol_line_group, &text, &inputs.images, &inputs.logos, drawn)?;
            assembly.centre_style = d.centre_style();
            assembly.add_dimensions(inputs.dimensions.iter().filter_map(|(id, _)| cache.dimensions.get(id).map(|e| &e.drawn)));
            // Resolve centre marks against the accepted view frames before sheet content joins.
            let datum_lines = dimension_lines(inputs.dimensions.iter().filter_map(|(id, _)| cache.dimensions.get(id).map(|e| &e.drawn)));
            let (mark_groups, fresh_marks) = provider_marks(s, &d, &on, &state, &assembly.placed, &assembly.states, &datum_lines);
            assembly.add_text_obstacles(s, &d, &mark_groups, &notes, &labels);
            assembly.add_centre_annotations(mark_groups);
            marks_pending = assembly.fonts_pending;
            let cache = &mut s.drawing_scenes;
            for (view, marks) in fresh_marks {
                if let Some(entry) = cache.views.get_mut(&view) {
                    entry.marks = marks;
                    entry.centre_key = ViewCentreKey::of(&d, view);
                }
            }
            assembly.add_labels(&labels);
            let table_states = assembly.add_tables(&tables);
            assembly.add_sheet_texts(&notes);
            let sketched = sketches.iter().filter_map(|record| cache.sketches.get(&record.id).map(|e| (record.id, &e.drawn)));
            let filled = fills.iter().filter_map(|record| cache.fills.get(&record.id).map(|entry| (record.id, &entry.drawn)));
            assembly.add_fills(filled);
            assembly.add_sketches(sketched, |view| view_turn(&d, view));
            assembly.add_symbols(&inputs.symbols, &notes);
            let fills = std::mem::take(&mut assembly.fills);
            let sketches = std::mem::take(&mut assembly.sketches);
            let tags = std::mem::take(&mut assembly.tags);
            let annotation_failures = std::mem::take(&mut assembly.annotation_failures);
            let cuts = assembly.take_cuts();
            let auto_marks = std::mem::take(&mut assembly.auto_marks);
            let centres = std::mem::take(&mut assembly.centres);
            let mark_middles = std::mem::take(&mut assembly.mark_middles);
            let (scene, views, objects, dimensions, notes, balloons) = assembly.finish()?;
            let generation = GENERATION.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
            (
                Arc::new(scene),
                views,
                objects.into(),
                dimensions,
                notes,
                balloons,
                table_states,
                tags,
                sketches,
                fills,
                annotation_failures,
                cuts.into(),
                auto_marks.into(),
                centres,
                mark_middles,
                generation,
            )
        }
    };
    waiting_for_fonts |= marks_pending;
    let (pictures, drawing_pictures) = sheet_pictures(s, &d, &on, &state);
    let answer = SheetView {
        scene,
        generation,
        views,
        stale,
        objects,
        dimensions,
        stale_dimensions,
        notes: notes_drawn,
        stale_notes,
        balloons,
        stale_balloons,
        tables: table_states,
        tags,
        waiting_for_fonts,
        annotation_failures,
        auto_marks,
        centres,
        mark_middles,
        sketches,
        stale_sketches,
        fills,
        stale_fills,
        pictures,
        drawing_pictures,
        cuts,
    };
    let cache = &mut s.drawing_scenes;
    // Views, dimensions and notes no longer in the drawing are forgotten: each holds a world state.
    let kept: BTreeSet<u64> = d.views.iter().map(|v| v.id).collect();
    cache.views.retain(|id, _| kept.contains(id));
    cache.dimensions.retain(|id, _| d.dimension(*id).is_some() || d.notes.by_id(*id).is_some() || d.balloons.by_id(*id).is_some());
    let serial = cache.serial;
    cache.last = Some(Assembled {
        sheet,
        drawing: d,
        doc,
        state,
        lettering,
        file,
        cells,
        text,
        notes,
        labels,
        tables,
        pending: pending || marks_pending,
        serial,
        inputs,
        reference_statuses,
        designs,
        answer: answer.clone(),
    });
    Ok(answer)
}

/// Fresh marks resolve through their accepted view frame and model state. Stale views retain
/// their last shown marks in view-local paper coordinates, including across a close and reopen.
fn provider_marks(
    s: &Session,
    d: &Drawing,
    on: &[(u64, DrawnView, Vec2)],
    state: &Arc<ModelState>,
    placed: &BTreeMap<u64, (ViewFrame, Vec2)>,
    states: &[ViewState],
    dimensions: &gdt::DimensionLines,
) -> (Vec<Mark>, BTreeMap<u64, Vec<Mark>>) {
    let fresh: BTreeSet<_> = on.iter().filter(|(id, view, _)| s.drawing_scenes.fresh(*id, state, view)).map(|(id, ..)| *id).collect();
    let frames: BTreeMap<_, _> = placed.iter().filter(|(id, _)| fresh.contains(id)).map(|(id, (frame, _))| (*id, (*frame, Vec2::ZERO))).collect();
    // A view drawing another configuration or placement is never scanned; its rule reports why.
    let automatic = frames
        .keys()
        .any(|id| d.view(*id).is_some_and(|view| view.centre_marks.is_some()) && crate::drawing_view::unsupported_centre_view(d, *id).is_none());
    let shown = if automatic {
        let copy = (!s.pending_moves.is_empty()).then(|| designed(s));
        crate::drawing_view::shown(copy.as_ref().unwrap_or(s))
    } else {
        Err(Unmeasured::NoBodies)
    };
    let resolved = marks::groups(s, d, &frames, automatic.then_some(&shown), dimensions, false);
    let owner = |object| {
        d.centre_mark(object)
            .map(|m| m.view)
            .or_else(|| d.centre_line(object).map(|l| l.view))
            .or_else(|| d.centre_circle(object).map(|c| c.view))
            .or_else(|| d.feature_frame(object).map(|f| f.view))
            .or_else(|| d.datum_feature(object).map(|x| x.view))
            .or_else(|| d.weld_annotation(object).map(|w| w.view))
            .or_else(|| d.view(object).map(|view| view.id))
    };
    let mut by_view: BTreeMap<u64, Vec<Mark>> = BTreeMap::new();
    for group in resolved {
        if let Some(view) = owner(group.object) {
            by_view.entry(view).or_default().push(group);
        }
    }
    let mut updates = BTreeMap::new();
    let mut groups = Vec::new();
    for (view, (_, centre)) in placed {
        let local = if fresh.contains(view) {
            let local = by_view.remove(view).unwrap_or_default();
            updates.insert(*view, local.clone());
            local
        } else {
            s.drawing_scenes.views.get(view).map_or_else(Vec::new, |entry| entry.marks.clone())
        };
        groups.extend(local.into_iter().filter(|mark| owner(mark.object) == Some(*view)).map(|mut mark| {
            mark.group = mark.group.as_ref().map(|group| moved(group, *centre));
            mark
        }));
    }
    for state in states.iter().filter(|state| !placed.contains_key(&state.view)) {
        let local = if fresh.contains(&state.view) {
            let mut local = by_view.remove(&state.view).unwrap_or_default();
            local.extend(marks::unframed(d, state.view, &state.status));
            updates.insert(state.view, local.clone());
            local
        } else {
            s.drawing_scenes.views.get(&state.view).map_or_else(Vec::new, |entry| entry.marks.clone())
        };
        groups.extend(local.into_iter().filter(|mark| owner(mark.object) == Some(state.view)).map(|mut mark| {
            if mark.group.take().is_some() {
                mark.why.get_or_insert_with(|| state.status.reason().unwrap_or_else(|| "its view has no frame".to_string()));
            }
            mark
        }));
    }
    // A retained host-model group must not survive if its view now names another design.
    for group in &mut groups {
        let weld = group.kind == ObjectKind::WeldAnnotation;
        let why = if crate::drawing_view::centre_on_another_design(d, group.view) {
            Some(if weld {
                "weld annotations on a view of another design are not supported yet"
            } else {
                "centre annotations on a view of another design are not supported yet"
            })
        } else if crate::drawing_view::no_model_edges(d, group.view).is_some() {
            Some(if weld {
                "weld annotations on a flat pattern view are not supported yet"
            } else {
                "centre annotations on a flat pattern view are not supported yet"
            })
        } else {
            None
        };
        if let Some(why) = why {
            group.group = None;
            group.why = Some(why.into());
        }
    }
    groups.sort_by_key(|group| (matches!(group.kind, ObjectKind::CentreLine), group.object));
    (groups, updates)
}
/// How long one [`step`] draws a picture's bands: about half a frame at 60 Hz, so the window keeps
/// drawing while a picture is. A step draws at least one band, and stops after the band that ends
/// past it.
const PICTURE_STEP: std::time::Duration = std::time::Duration::from_millis(8);

/// Does the provider's next piece of work on the sheet last extracted (`Next`), and says whether more
/// is waiting: a short piece of work for the UI's tick, one view's projection, one read of a view's
/// dimensions, one fill or sketch, or an image's or a picture's bands for about [`PICTURE_STEP`].
/// Text that waits for its font is no work for it: [`extract`] sets it, and its answer says so
/// ([`SheetView::waiting_for_fonts`]).
pub fn step(s: &mut Session) -> bool {
    let started = web_time::Instant::now();
    step_within(s, &mut || started.elapsed() >= PICTURE_STEP)
}

/// [`step`], whose picture bands stop once `spent` says so: it is asked after each band.
fn step_within(s: &mut Session, spent: &mut dyn FnMut() -> bool) -> bool {
    let Some((d, on, state)) = drawable(s) else { return false };
    let Some(work) = next(s, &d, &on, &state) else {
        s.drawing_scenes.picturing = None;
        return false;
    };
    match work {
        Next::View(id, view) => {
            let near = neighbours(&d, id, &s.drawing_scenes.boxes(&on));
            s.drawing_scenes.requested.clear();
            let done = job_for(s, &d, id, view.clone(), state.clone(), near).run();
            finish_view(s, done);
        }
        Next::Dimensions(stale) => step_dimensions(s, &d, &on, &state, stale),
        Next::Fills => step_fill(s, &d),
        Next::Sketches => step_sketch(s, &d),
        // Its decode is [`begin`]'s job beside the window, done here first with none in hand.
        Next::Images => images::step(s, spent),
        // [`begin`]'s job beside the window; done here first with none in hand, as on the web.
        Next::PictureSetup(waiting) => {
            if let Some(job) = picture_job(s, waiting, &state) {
                finish_picture(s, job.run());
            }
            draw_bands(s, spent);
        }
        Next::Bands => draw_bands(s, spent),
    }
    next(s, &d, &on, &state).is_some()
}

fn fills_waiting(s: &mut Session, d: &Arc<Drawing>) -> bool {
    let Some(sheet) = s.drawing_scenes.sheet else { return false };
    let (source, context) = s.drawing_scenes.sketch_inputs(&s.doc, d);
    fills_on(d, sheet).iter().any(|record| !s.drawing_scenes.fresh_fill(record.id, &source, &context))
}

fn step_fill(s: &mut Session, d: &Arc<Drawing>) {
    let Some(sheet) = s.drawing_scenes.sheet else { return };
    let (source, context) = s.drawing_scenes.sketch_inputs(&s.doc, d);
    let fill_waiting: Vec<_> = fills_on(d, sheet).into_iter().filter(|record| !s.drawing_scenes.fresh_fill(record.id, &source, &context)).collect();
    let Some(record) = fill_waiting.first() else { return };
    let fresh_regions = s
        .drawing_scenes
        .fill_regions
        .get(&record.sketch)
        .is_some_and(|entry| Arc::ptr_eq(&entry.source, &source) && Arc::ptr_eq(&entry.context, &context));
    if !fresh_regions {
        let regions = d.resolve_sheet_fill_regions(&s.doc, record.sketch).map_err(|error| error.to_string());
        s.drawing_scenes.fill_regions.insert(record.sketch, FillRegionEntry { source: source.clone(), context: context.clone(), regions });
        #[cfg(test)]
        {
            s.drawing_scenes.fill_solves += 1;
        }
    }
    let regions = s.drawing_scenes.fill_regions.get(&record.sketch).map(|entry| &entry.regions);
    let drawn = draw_fill(d, record, regions);
    let cache = &mut s.drawing_scenes;
    cache.serial = cache.serial.wrapping_add(1);
    cache.fills.insert(record.id, FillEntry { source, context, drawn, serial: cache.serial });
    #[cfg(test)]
    {
        cache.fill_expansions += 1;
    }
}

fn sketches_waiting(s: &mut Session, d: &Arc<Drawing>) -> bool {
    let Some(sheet) = s.drawing_scenes.sheet else { return false };
    let (source, context) = s.drawing_scenes.sketch_inputs(&s.doc, d);
    sketches_on(d, sheet).iter().any(|record| !s.drawing_scenes.fresh_sketch(record.id, &source, &context))
}

/// One bounded sketch solve after the view jobs and annotation reads have finished.
fn step_sketch(s: &mut Session, d: &Arc<Drawing>) {
    let Some(sheet) = s.drawing_scenes.sheet else { return };
    let (source, context) = s.drawing_scenes.sketch_inputs(&s.doc, d);
    let waiting: Vec<_> = sketches_on(d, sheet).into_iter().filter(|record| !s.drawing_scenes.fresh_sketch(record.id, &source, &context)).collect();
    let Some(record) = waiting.first() else { return };
    let drawn = draw_sketch(s, d, record);
    let cache = &mut s.drawing_scenes;
    cache.serial = cache.serial.wrapping_add(1);
    cache.sketches.insert(record.id, SketchEntry { source, context, drawn, serial: cache.serial });
    #[cfg(test)]
    {
        cache.sketch_solves += 1;
    }
}

/// What [`step`] and [`begin`] draw from: the drawing open, the views of the sheet last extracted
/// and the world state, once the cache has caught up with it ([`catch_up`]). None while a deferred
/// drawing holds, or with nothing to draw from.
fn drawable(s: &mut Session) -> Option<(Arc<Drawing>, Vec<(u64, DrawnView, Vec2)>, Arc<ModelState>)> {
    forget_closed(s);
    let (Ok(d), Some(sheet)) = (s.drawing(CMD).cloned(), s.drawing_scenes.sheet) else { return None };
    let on = views_on(s, &d, sheet).ok()?;
    let state = s.world_state().ok()?;
    catch_up(s, &d, on.iter().map(|(id, ..)| *id), &state);
    (!s.drawing_scenes.holds(&d, &state)).then_some((d, on, state))
}

/// The provider's next piece of work, in its one order: [`begin`] hands out the long kinds and
/// [`step`] does whichever comes, so the two never take work out of turn.
enum Next<'a> {
    /// The first view out of date of `on`, as it resolves: its lines, with its dimensions read in the
    /// same swap.
    View(u64, &'a DrawnView),
    /// The dimensions and notes out of date on views up to date, by view and id ([`step_dimensions`]).
    Dimensions(Vec<Annotation>),
    /// The first fill out of date on the sheet ([`step_fill`]).
    Fills,
    /// The first sketch out of date on the sheet ([`step_sketch`]).
    Sketches,
    /// The first image on the sheet without its pixels: its decode, then its rows' bands
    /// ([`images::step`]).
    Images,
    /// The setup of the first picture out of date ([`waiting_picture`]).
    PictureSetup((u64, Picture, DrawnFrom)),
    /// More bands of the picture being drawn, the first out of date.
    Bands,
}

/// What [`drawable`]'s `d`, `on` and `state` have the provider do next; None when nothing waits.
fn next<'a>(s: &mut Session, d: &Arc<Drawing>, on: &'a [(u64, DrawnView, Vec2)], state: &Arc<ModelState>) -> Option<Next<'a>> {
    if let Some((id, view, _)) = on.iter().find(|(id, view, _)| !s.drawing_scenes.fresh(*id, state, view)) {
        return Some(Next::View(*id, view));
    }
    // No view left to draw: the meshes go, and what a view drawn again can still use stays, within
    // what the sheet keeps.
    s.drawing_scenes.rest_prepared();
    s.drawing_scenes.section_prepared.prune(d);
    s.drawing_scenes.keep_within(SHEET_KEPT_BYTES);
    let stale = s.drawing_scenes.stale_dimensions(d, on, state, &Lettering::of(s, d), s.revision);
    if !stale.is_empty() {
        return Some(Next::Dimensions(stale));
    }
    if fills_waiting(s, d) {
        return Some(Next::Fills);
    }
    if sketches_waiting(s, d) {
        return Some(Next::Sketches);
    }
    if images::waiting(s) {
        return Some(Next::Images);
    }
    let (view, picture, from) = waiting_picture(s, on, state)?;
    let drawing = |p: &Picturing| p.view == view && p.source == picture.source && p.from.same(&from);
    Some(if s.drawing_scenes.picturing.as_ref().is_some_and(drawing) { Next::Bands } else { Next::PictureSetup((view, picture, from)) })
}

/// A shown set, and the world state it was worked out for.
type ShownFor = (Arc<ModelState>, std::result::Result<ShownSet, Unmeasured>);

/// Work beside the window, one view's lines, a picture's setup or an image's decode: [`begin`] asks
/// for it, [`Job::run`] does it anywhere, and [`finish`] takes it.
pub struct Job(Work);

enum Work {
    // Boxed as in `Worked`: a view's and a picture's job each carry a session, about 16 KB.
    View(Box<ViewJob>),
    Picture(Box<PictureJob>),
    Image(Box<images::ImageJob>),
}

/// A job's work, for [`finish`].
pub struct Done(Worked);

enum Worked {
    // Boxed: a view's lines and a picture's start are about 0.8 and 1.4 KB, and a `Done` moves between threads.
    View(Box<ViewDone>),
    Picture(Box<PictureDone>),
    Image(Box<images::ImageDone>),
}

impl Job {
    /// The view whose lines this works out, or none for a picture's setup or an image's decode: for
    /// a log line.
    pub fn view(&self) -> Option<u64> {
        match &self.0 {
            Work::View(job) => Some(job.ticket.view),
            Work::Picture(_) | Work::Image(_) => None,
        }
    }

    /// Does the job's work: the one long piece of it, on any thread.
    pub fn run(self) -> Done {
        Done(match self.0 {
            Work::View(job) => Worked::View(Box::new(job.run())),
            Work::Picture(job) => Worked::Picture(Box::new(job.run())),
            Work::Image(job) => Worked::Image(Box::new(job.run())),
        })
    }
}

/// One view's lines, worked out beside the window.
struct ViewJob {
    width: Option<WidthEdit>,
    /// The session as its view draws the design: as it places its parts, or in another state of it.
    /// For a view of another configuration, the design its copy is made from.
    copy: Session,
    /// Why the view can't be drawn, when the copy it draws from can't be made ([`copy_for`]).
    refused: Option<Unmeasured>,
    /// What a view of another configuration draws ([`ViewSessions::choice`]): its copy evaluates the
    /// design, so [`Job::run`] makes it, off the window's thread.
    later: Option<Choice>,
    /// Whether its view draws the design as it places its parts, whose shown set the cache keeps.
    placed: bool,
    /// The design as it places its parts, where its view's overlays' copies are made from (#13048),
    /// when `copy` isn't it: a view in another position, with overlays. Boxed to avoid embedding
    /// a second session in the view job.
    base: Option<Box<Session>>,
    /// The drawing open when the job was asked for: its records of the view's dimensions and notes.
    drawing: Arc<Drawing>,
    ticket: Ticket,
    /// The cache's shown set, reused when it is for the copy's world state.
    shown: Option<ShownFor>,
    /// The bodies earlier views of that world state prepared for their exact lines, when the view
    /// draws the design as it places its parts; else none, and its own aren't kept. Views drawn at
    /// the same time share them.
    prepared: Option<Arc<PreparedBodies>>,
    /// For a placed section view, its own cut bodies' prepared cache, kept apart from `prepared`.
    /// Boxed: a job moves between threads.
    section_prepared: Option<Box<SectionPrepared>>,
    /// The boxes of the other views on its sheet as the cache last drew them, from its centre: what its
    /// ordinate sets keep off ([`neighbours`]).
    neighbours: Vec<Aabb2>,
}

/// What a job was asked from: its request, the view as it resolved, and the session's world state,
/// revision, model revision and the drawing's lettering then.
struct Ticket {
    request: u64,
    drawing: u64,
    view: u64,
    resolved: DrawnView,
    state: Arc<ModelState>,
    revision: u64,
    /// [`Session::model_revision`]: what a selection, a hide or a section leaves alone.
    model_revision: u64,
    lettering: Lettering,
}

/// A view job's work: the view's lines and what they show, its dimensions and notes through its new
/// frame, and the shown set they were drawn from.
struct ViewDone {
    width: Option<Arc<WidthLines>>,
    ticket: Ticket,
    drawn: Drawn,
    shows: Option<Arc<SourceKey>>,
    dimensions: Vec<Annotation>,
    lines: Vec<DrawnDimension>,
    /// The view's centre annotations in view-local paper coordinates.
    marks: Vec<Mark>,
    /// The shown set of the design as it places its parts, for the cache; none from another state.
    shown: Option<ShownFor>,
    /// The bodies prepared for exact lines, this view's too, for the cache; none from another state.
    prepared: Option<Arc<PreparedBodies>>,
    /// For a placed section view, its updated per-view prepared cache.
    section_prepared: Option<Box<SectionPrepared>>,
}

impl ViewJob {
    /// Works the view's lines, dimensions and notes out: the one long piece of work, on any thread,
    /// on the design's kernel.
    fn run(self) -> ViewDone {
        let runs_on = self.copy.doc.runs_on.clone();
        runs_on.run(|| self.work_out())
    }

    fn work_out(self) -> ViewDone {
        let ViewJob { mut width, copy, refused, later, placed, base, drawing, ticket, shown, prepared, mut section_prepared, neighbours } = self;
        // A view of another configuration: its copy, made here ([`copy_for`]). A panic while it is made
        // fails the view, as `Session::execute` fails a command, and the view is then up to date: its
        // job isn't asked for again until the design changes.
        let made = later.map(|choice| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let made = copy_for(&copy, &choice);
                // Planted after the copy is evaluated, so its results are already in the shared cache.
                #[cfg(test)]
                copy_panics::check();
                made
            }))
        });
        let panicked = matches!(made, Some(Err(_)));
        let (made, failing, refused) = match made {
            Some(Ok(Ok(made))) => (Some(made.session), made.failing, None),
            Some(Ok(Err(why))) => (None, Vec::new(), Some(why)),
            // Drawn as its placeholder, then failed, below.
            Some(Err(_)) => (None, Vec::new(), Some(Unmeasured::NotConfigured)),
            None => (None, Vec::new(), refused),
        };
        // The session the view draws from, and the design its overlays' copies are made from.
        let (from, design) = (made.as_ref().unwrap_or(&copy), base.as_deref().unwrap_or(&copy));
        // A design whose parts can't be placed draws its views as placeholders (`shown` says why).
        let state = from.world_state().unwrap_or_else(|_| from.model.state());
        let shown = match (refused, shown) {
            (Some(why), _) => Err(why),
            (None, Some((was, shown))) if Arc::ptr_eq(&was, &state) => shown,
            _ => crate::drawing_view::shown(from),
        };
        let mut sessions = ViewSessions::new(design);
        let overlays = match &shown {
            Ok(set) => crate::drawing_view::overlays(&mut sessions, &ticket.resolved, &set.of_view(&ticket.resolved)),
            Err(_) => Vec::new(),
        };
        let overlays = with_sessions(&sessions, overlays);
        // What the sheet's earlier views prepared is lent to this one, and what it prepares to the next.
        let scratch_prepared = PreparedBodies::default();
        let active_prepared = prepared.as_deref().unwrap_or(&scratch_prepared);
        let mut drawn = draw_with_width(
            from,
            &failing,
            &shown,
            &overlays,
            active_prepared,
            section_prepared.as_deref_mut(),
            ticket.view,
            &ticket.resolved,
            width.as_mut(),
        );
        if panicked {
            drawn.status = Status::Failed(COPY_PANICKED.into());
        }
        let shows = SourceKey::of(&shown, overlays.iter().map(|overlay| overlay.as_ref().map(|(_, set)| set).map_err(|why| *why)));
        // The view's dimensions and notes through its new frame, taken in the same swap as its lines.
        let frame = drawn.frame.map(|frame| (frame, ticket.resolved.pens()));
        let dimensions = dimensions_on(&drawing, std::iter::once(ticket.view));
        let frames = drawn.frame.map(|frame| BTreeMap::from([(ticket.view, (frame, Vec2::ZERO))])).unwrap_or_default();
        let centre_marks = if drawn.frame.is_some() { marks::centre_groups(from, &drawing, &frames, Some(&shown)) } else { Vec::new() };
        let centre_strokes = marks::centre_strokes(&centre_marks);
        // `from` is the session the view draws from (its row's copy, or the design when the row can't be
        // put on it), so its records are read on it.
        let lines = draw_dimensions(from, None, &drawing, &dimensions, |_| frame, |_| drawn.shape(&neighbours, &centre_strokes), false);
        let marks = if drawn.frame.is_some() {
            let mut all = gdt::groups(from, &drawing, &frames, &dimension_lines(lines.iter()));
            all.extend(centre_marks);
            all.extend(manual_weld::groups(from, &drawing, &frames, false));
            all
        } else {
            marks::unframed(&drawing, ticket.view, &drawn.status)
        };
        let shown = placed.then_some((state, shown));
        let prepared = placed.then_some(prepared).flatten();
        let section_prepared = placed.then_some(section_prepared).flatten();
        let width = width.and_then(|edit| edit.source).filter(|_| drawn.status == Status::Drawn && drawn.tessellation_failure.is_none());
        ViewDone { width, ticket, drawn, shows, dimensions, lines, marks, shown, prepared, section_prepared }
    }
}

/// Why a view whose job panicked while making its copy is failed ([`Job::run`]).
const COPY_PANICKED: &str = "internal error while making the copy of the design it draws";

/// Makes the copies [`Job::run`] makes panic on this thread, for tests of what a panic there does.
#[cfg(test)]
pub(crate) mod copy_panics {
    use std::cell::Cell;

    thread_local! {
        static ON: Cell<bool> = const { Cell::new(false) };
    }

    pub(crate) fn check() {
        if ON.with(Cell::get) {
            panic!("a planted panic in a view's copy");
        }
    }

    /// Puts it back when dropped, also when the test panics.
    struct Restore(bool);

    impl Drop for Restore {
        fn drop(&mut self) {
            ON.with(|on| on.set(self.0));
        }
    }

    /// Runs `f` with every copy a job makes panicking.
    pub(crate) fn with<R>(f: impl FnOnce() -> R) -> R {
        let _restore = Restore(ON.with(|on| on.replace(true)));
        f()
    }
}

/// Asks for the work [`step`] would do next that takes long, to do beside the window: the first view
/// out of date on the sheet last extracted or, once its dimensions are read too, the decode of the
/// first image waiting, then the setup of the first picture out of date. None when nothing such is
/// waiting (an image decoded and a picture set up draw their bands in [`step`]), or while a deferred
/// drawing holds. One request per drawing: asking for that drawing again replaces its earlier
/// request, without cancelling another visible drawing's work.
pub fn begin(s: &mut Session) -> Option<Job> {
    let (d, on, state) = drawable(s)?;
    match next(s, &d, &on, &state)? {
        Next::View(id, view) => {
            let near = neighbours(&d, id, &s.drawing_scenes.boxes(&on));
            s.drawing_scenes.requested.clear();
            Some(Job(Work::View(Box::new(job_for(s, &d, id, view.clone(), state, near)))))
        }
        Next::Images => images::job(s).map(|job| Job(Work::Image(Box::new(job)))),
        Next::PictureSetup(waiting) => picture_job(s, waiting, &state).map(|job| Job(Work::Picture(Box::new(job)))),
        Next::Dimensions(_) | Next::Fills | Next::Sketches | Next::Bands => None,
    }
}

/// Asks for one more view to draw beside those [`begin`] asked for, which stay asked for: the next one
/// out of date that draws from the bodies they share ([`PreparedBodies`]). None when there is no such
/// view, when nothing is being drawn, or when the model has changed since. Left for [`begin`]:
///
/// - a section, an overlay or another state of the design, which makes bodies of its own to hold;
/// - a view that looks the way one being drawn does, such as a detail of it, which can take what `hlr`
///   finds for that one.
///
/// The sheet ends the same whichever view is finished first: a dimension set laid out before a view
/// beside it was drawn is read again ([`Cache::stale_dimensions`]).
pub fn begin_beside(s: &mut Session) -> Option<Job> {
    let (d, on, state) = drawable(s)?;
    let running: Vec<_> = s.drawing_scenes.requested.iter().map(|request| request.view.as_ref()).collect::<Option<_>>()?;
    if running.is_empty() || running.iter().any(|(_, _, of)| !Arc::ptr_eq(of, &state)) {
        return None;
    }
    let looks = |view: &DrawnView| (view.drawn().x, view.drawn().y);
    let sessions = ViewSessions::new(s);
    let (id, view, _) = on.iter().find(|(id, view, _)| {
        view.cut.is_none()
            && view.overlays.value.is_empty()
            && !s.drawing_scenes.fresh(*id, &state, view)
            && running.iter().all(|(other, drawn, _)| other != id && looks(drawn) != looks(view))
            && sessions.choice(view).is_placed()
    })?;
    let near = neighbours(&d, *id, &s.drawing_scenes.boxes(&on));
    Some(Job(Work::View(Box::new(job_for(s, &d, *id, view.clone(), state, near)))))
}

/// Asks for view `id` of drawing `d`, resolved as `view`, of the world `state`, beside what is asked
/// for already.
fn job_for(s: &mut Session, d: &Arc<Drawing>, id: u64, view: DrawnView, state: Arc<ModelState>, neighbours: Vec<Aabb2>) -> ViewJob {
    let request = REQUEST.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    s.drawing_scenes.requested.push(Request { number: request, view: Some((id, view.clone(), state.clone())) });
    let lettering = Lettering::of(s, d);
    let choice = ViewSessions::new(s).choice(&view);
    let placed = choice.is_placed();
    let width = if placed && s.pending_moves.is_empty() && s.drawing_scenes.drawing == Some(d.id) {
        s.drawing_scenes.width_edit(id, &state, &view)
    } else {
        None
    };
    let (copy, refused, later, shown, base) = if placed {
        (designed(s), None, None, s.drawing_scenes.shown.clone(), None)
    } else if choice.evaluates() {
        (designed(s), None, Some(choice), None, None)
    } else {
        let base = (!view.overlays.value.is_empty()).then(|| Box::new(designed(s)));
        match copy_for(s, &choice) {
            Ok(copy) => (copy.session, None, None, None, base),
            Err(why) => (designed(s), Some(why), None, None, None),
        }
    };
    // What was prepared of another world state serves this one as far as its bodies are the same
    // ([`PreparedBodies::carry`]). A section view borrows its own per-view cache and leaves the
    // sheet's uncut prepared bodies for other views; a view of another state of the design borrows
    // none.
    let (prepared, section_prepared) = if placed {
        if let Some(cut) = &view.cut {
            let sp = s.drawing_scenes.section_prepared.take(id, cut);
            (None, Some(Box::new(sp)))
        } else {
            (Some(s.drawing_scenes.lend_prepared(&state)), None)
        }
    } else {
        (None, None)
    };
    let ticket =
        Ticket { request, drawing: d.id, view: id, resolved: view, state, revision: s.revision, model_revision: s.model_revision(), lettering };
    ViewJob { width, copy, refused, later, placed, base, drawing: d.clone(), ticket, shown, prepared, section_prepared, neighbours }
}

/// Takes a job's work into the cache when it is still asked for and nothing it was asked from
/// has changed since. A change that only moves what is shown (a selection, a hide, a section) is not
/// one: the lines are of the model, and a view that follows the design's eyes resolves differently.
/// Otherwise it is dropped and nothing changes, but for the bodies a view's job prepared, kept for
/// the next view (`Cache::take_back`). Says whether it was taken.
pub fn finish(s: &mut Session, done: Done) -> bool {
    forget_closed(s);
    let drawing = match &done.0 {
        Worked::View(done) => done.ticket.drawing,
        Worked::Picture(done) => done.ticket.drawing,
        Worked::Image(done) => done.drawing(),
    };
    let previous = s.open_drawing;
    if previous != Some(drawing) {
        if !s.drawing_scenes.parked.contains_key(&drawing) {
            return false;
        }
        s.open_drawing = Some(drawing);
        forget_closed(s);
    }
    let accepted = match done.0 {
        Worked::View(done) => finish_view(s, *done),
        Worked::Picture(done) => finish_picture(s, *done),
        Worked::Image(done) => images::finish(s, *done),
    };
    if previous != Some(drawing) {
        s.open_drawing = previous;
        forget_closed(s);
    }
    accepted
}

/// [`finish`] for a view's lines: nothing they were asked from has changed, the drawing, the model
/// (by [`Session::model_revision`], so a selection or a hide doesn't throw the lines away) and the
/// view as it resolves.
fn finish_view(s: &mut Session, done: ViewDone) -> bool {
    let ViewDone { width, ticket, drawn, shows, dimensions, lines, marks, shown, prepared, section_prepared } = done;
    if !s.drawing_scenes.answered(ticket.request) {
        s.drawing_scenes.take_back(ticket.view, prepared, section_prepared);
        return false;
    }
    // Any change to the document since, even one undone, moves the model revision: so the drawing,
    // its dimensions' records and its lettering (units, font, language) are as they were. What is
    // only shown differently (selection, hidden items, a section) moves the revision alone: the view
    // as it resolves says whether the design's eyes matter to it. The dimensions are kept at the
    // full `ticket.revision`, so a record that reads the document is read again after such a change.
    let holds = s.model_revision() == ticket.model_revision
        && s.world_state().is_ok_and(|state| Arc::ptr_eq(&state, &ticket.state))
        && s.drawing(CMD).ok().and_then(|d| drawn_view(s, d, ticket.view).ok()).is_some_and(|view| view == ticket.resolved);
    // The drawing it was asked from, held: its dimensions keep the centre annotations they measure.
    let drawing = s.drawing(CMD).ok().filter(|_| holds).cloned();
    let Some(drawing) = drawing else {
        s.drawing_scenes.take_back(ticket.view, prepared, section_prepared);
        return false;
    };
    let centre_key = ViewCentreKey::of(&drawing, ticket.view);
    let cache = &mut s.drawing_scenes;
    if shown.is_some() {
        cache.shown = shown;
    }
    if prepared.is_some() {
        cache.prepared = prepared;
    }
    if let Some(sp) = section_prepared {
        cache.section_prepared.keep(ticket.view, *sp);
    }
    cache.serial = cache.serial.wrapping_add(1);
    let serial = cache.serial;
    // Its last pictures show, stale, until they are drawn again.
    let pixels = cache.views.remove(&ticket.view).map(|e| e.pixels).unwrap_or_default();
    let entry = Entry { state: ticket.state.clone(), shows, view: ticket.resolved, drawn, marks, centre_key, serial, pixels, retold: false };
    cache.views.insert(ticket.view, entry);
    cache.widths.retain(|(id, ..)| *id != ticket.view);
    if let Some(source) = width {
        cache.widths.push_front((ticket.view, serial, source));
        cache.widths.truncate(WIDTH_KEPT_VIEWS);
    }
    cache.keep_dimensions(dimensions, lines, &ticket.state, serial, &ticket.lettering, ticket.revision, &drawing);
    // Include the new view's optional original strokes, also when it was the last view to draw
    // (a sheet with none waiting asks [`next`] nothing more).
    cache.keep_within(SHEET_KEPT_BYTES);
    #[cfg(test)]
    {
        cache.projections += 1;
    }
    true
}

/// Forgets the current drawing's requests: their lines, when they come, are dropped. Another live
/// drawing's request remains independent.
pub fn cancel(s: &mut Session) {
    forget_closed(s);
    s.drawing_scenes.requested.clear();
}

/// A copy of `s` as the design places its parts: an occurrence move not captured yet is left out.
pub(crate) fn designed(s: &Session) -> Session {
    let mut copy = s.scratch();
    copy.clear_pending_moves();
    copy
}

/// Reads the dimensions and notes of `stale` (`Next::Dimensions`) on the first view that has any,
/// through its frame.
fn step_dimensions(s: &mut Session, d: &Drawing, on: &[(u64, DrawnView, Vec2)], state: &Arc<ModelState>, stale: Vec<Annotation>) {
    let (lettering, revision) = (Lettering::of(s, d), s.revision);
    let Some(view) = stale.first().map(Annotation::view) else { return };
    // Its copy evaluates the design, which only its job does: its job reads them again with its lines.
    if by_their_jobs(s, on).contains(&view) {
        s.drawing_scenes.redraw(view);
        return;
    }
    let these: Vec<_> = stale.into_iter().filter(|record| record.view() == view).collect();
    // Refresh the view's centre marks before any dimension relayout reads them, so adding, editing,
    // or removing a centre mark or centreline updates extension-line starts on a settled sheet.
    let centre_key = ViewCentreKey::of(d, view);
    if s.drawing_scenes.views.get(&view).is_some_and(|e| e.centre_key != centre_key) {
        let fresh = fresh_centre_marks(s, d, view, s.drawing_scenes.views.get(&view).and_then(|e| e.drawn.frame));
        if let Some(entry) = s.drawing_scenes.views.get_mut(&view) {
            entry.marks.retain(|m| !matches!(m.kind, ObjectKind::CentreMark | ObjectKind::CentreLine));
            entry.marks.extend(fresh);
            entry.centre_key = centre_key;
        }
    }
    let entry = s.drawing_scenes.views.get(&view);
    let frame = entry.and_then(|e| Some((e.drawn.frame?, e.view.pens())));
    let view_serial = entry.map_or(0, |e| e.serial);
    let near = neighbours(d, view, &s.drawing_scenes.boxes(on));
    let centre_strokes = entry.map_or_else(Vec::new, |e| marks::centre_strokes(&e.marks));
    let shape = |_| entry.map_or_else(ViewShape::default, |e| e.drawn.shape(&near, &centre_strokes));
    let lines = draw_dimensions(s, Some(&mut ViewSessions::new(s)), d, &these, |_| frame, shape, false);
    let cache = &mut s.drawing_scenes;
    cache.serial = cache.serial.wrapping_add(1);
    cache.keep_dimensions(these, lines, state, view_serial, &lettering, revision, d);
}

/// The views of `on` whose copy evaluates the design ([`Choice::evaluates`]): the window's frame paths
/// never read their records, as that would make the copy; their jobs do.
fn by_their_jobs(s: &Session, on: &[(u64, DrawnView, Vec2)]) -> BTreeSet<u64> {
    let sessions = ViewSessions::new(s);
    on.iter().filter(|(_, view, _)| sessions.choice(view).evaluates()).map(|(id, ..)| *id).collect()
}

/// Brings the cache to `d`, the drawing open, and `state`, before anything reads or draws from it:
/// the lines kept when `d` closed come back, and each of the views `on` that shows the same takes
/// `state` ([`keep_what_shows_the_same`]). [`extract`], [`step`], [`begin`] and [`standing`] all start
/// here, so each says the same of a view.
fn catch_up(s: &mut Session, d: &Drawing, on: impl Iterator<Item = u64> + Clone, state: &Arc<ModelState>) {
    s.drawing_scenes.select_drawing(d.id);
    keep_what_shows_the_same(s, on, state);
}

impl Cache {
    fn select_drawing(&mut self, drawing: u64) {
        if self.drawing != Some(drawing) {
            self.take_kept(drawing);
            self.drawing = Some(drawing);
        }
    }
}

pub(crate) struct StagedSection {
    drawing: u64,
    id: u64,
    cut: Cut,
    measured: MeasuredSection,
}

#[cfg(test)]
thread_local! {
    static CANCEL_STAGED_SECTION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The outer command can still reject the edit. Leave the live cache and its eviction order alone.
pub(crate) fn stage_new_section(s: &mut Session, drawing: u64, id: u64, cut: &Cut, measured: MeasuredSection) {
    s.drawing_scenes.staged_section = Some(Box::new(StagedSection { drawing, id, cut: cut.clone(), measured }));
    #[cfg(test)]
    if CANCEL_STAGED_SECTION.replace(false) {
        solidcraft_doc::progress::current().unwrap().cancel();
    }
}

/// Lend only a committed cut to its first draw. A nested command can still be rolled back by its caller.
pub(crate) fn finish_new_section(s: &mut Session, staged: StagedSection) {
    let cache = &mut s.drawing_scenes;
    let StagedSection { drawing, id, cut, measured } = staged;
    if s.open_drawing != Some(drawing) || cache.drawing.is_some_and(|current| current != drawing) {
        return;
    }
    cache.select_drawing(drawing);
    let mut section = cache.section_prepared.take(id, &cut);
    section.measured = Some(measured);
    cache.section_prepared.keep(id, section);
    cache.keep_within(SHEET_KEPT_BYTES);
}

/// Sets the text of each dimension and note on `on` that waited for its font, once the search has
/// answered: one read of those alone, kept only when its text is set, so a text still waiting
/// changes nothing. Says whether it handed any back to its view's job: that text still waits, though
/// its view, now out of date, no longer counts it.
fn set_waiting_dimensions(
    s: &mut Session,
    d: &Drawing,
    on: &[(u64, DrawnView, Vec2)],
    state: &Arc<ModelState>,
    lettering: &Lettering,
    wait: bool,
) -> bool {
    let revision = s.revision;
    let waiting = s.drawing_scenes.waiting_dimensions(d, on, state, lettering, revision);
    // Those of a view whose copy evaluates the design are read again by its job, with its lines.
    let jobs = by_their_jobs(s, on);
    let (waiting, theirs): (Vec<Annotation>, Vec<Annotation>) = waiting.into_iter().partition(|record| !jobs.contains(&record.view()));
    for record in &theirs {
        s.drawing_scenes.redraw(record.view());
    }
    let handed_back = !theirs.is_empty();
    if waiting.is_empty() {
        return handed_back;
    }
    let cache = &s.drawing_scenes;
    let frame = |view: u64| cache.views.get(&view).and_then(|e| Some((e.drawn.frame?, e.view.pens())));
    let near = all_neighbours(d, &cache.boxes(on));
    let centre_strokes: BTreeMap<u64, Vec<(Vec2, Vec2)>> = cache.views.iter().map(|(&id, e)| (id, centre_strokes_for_view(s, d, id, e))).collect();
    let shape = |view: u64| {
        let neighbours = near.get(&view).map_or(&[][..], Vec::as_slice);
        let strokes = centre_strokes.get(&view).map_or(&[][..], Vec::as_slice);
        cache.views.get(&view).map_or_else(ViewShape::default, |e| e.drawn.shape(neighbours, strokes))
    };
    let lines = draw_dimensions(s, Some(&mut ViewSessions::new(s)), d, &waiting, frame, shape, wait);
    let set: Vec<(Annotation, DrawnDimension)> = waiting.into_iter().zip(lines).filter(|(_, drawn)| !drawn.pending).collect();
    let cache = &mut s.drawing_scenes;
    for (record, drawn) in set {
        let Some(view_serial) = cache.dimensions.get(&record.id()).map(|e| e.view_serial) else { continue };
        cache.serial += 1;
        cache.keep_dimensions(vec![record], vec![drawn], state, view_serial, lettering, revision, d);
    }
    handed_back
}

/// Each view of `on` drawn from another world state that showed what `state` shows takes `state`:
/// drawn as it draws now, it is then up to date ([`Cache::fresh`]) and draws nothing. What a view
/// shows is what it draws: the design as it places its parts, whose shown set is worked out once and
/// kept for [`step`] to draw from, or its exploded view's (#13048), one for each exploded view behind.
/// Each is worked out only when a view drawing it is behind. A view of another configuration is left
/// behind: its copy evaluates the design, which only its job does ([`Job::run`]).
fn keep_what_shows_the_same(s: &mut Session, on: impl Iterator<Item = u64> + Clone, state: &Arc<ModelState>) {
    // Each by the key of the session it draws from, so a view of the active row is the design's.
    let behind: Vec<(u64, Choice, DrawnView)> = {
        let sessions = ViewSessions::new(s);
        on.filter_map(|id| {
            let entry = s.drawing_scenes.views.get(&id).filter(|e| e.shows.is_some() && !Arc::ptr_eq(&e.state, state))?;
            Some((id, sessions.choice(&entry.view), entry.view.clone()))
        })
        .collect()
    };
    let mut now: BTreeMap<Choice, std::result::Result<ShownSet, Unmeasured>> = BTreeMap::new();
    if behind.iter().any(|(_, choice, ..)| choice.is_placed()) {
        let shown = match s.drawing_scenes.shown.take() {
            Some((was, shown)) if Arc::ptr_eq(&was, state) => shown,
            _ => crate::drawing_view::shown(s),
        };
        now.insert(Choice::default(), shown.clone());
        s.drawing_scenes.shown = Some((state.clone(), shown));
    }
    // What each shows now, with its overlays, as its job keys it ([`Job::run`]).
    let mut keys = Vec::with_capacity(behind.len());
    {
        let mut sessions = ViewSessions::new(s);
        for (id, choice, view) in behind {
            if choice.evaluates() {
                continue;
            }
            let shown = now.entry(choice.clone()).or_insert_with(|| sessions.drawing(&choice).and_then(|(from, _)| crate::drawing_view::shown(from)));
            let overlays = match &*shown {
                Ok(set) => {
                    let chosen = set.of_view(&view);
                    // Equal geometry alone cannot promise a complete shaded view.
                    // Leave cold definitions for the view job to check off the window thread.
                    if view.uses_picture_meshes() && chosen.bodies.iter().filter_map(|b| chosen.body(b)).any(|body| !body.reference_ready()) {
                        continue;
                    }
                    crate::drawing_view::overlays(&mut sessions, &view, &chosen)
                }
                Err(_) => Vec::new(),
            };
            // What it says now: a joint deleted may leave its picture as it was, and an overlay that
            // still can't be drawn is still said, as a fresh drawing says it. A view whose row fails to
            // build features is of another configuration, which is left behind, so none fail here. A
            // section's uncut note isn't read again here, as before.
            let why = view_reason(s, &view, &[], None, overlays.iter().map(|(_, set)| set.as_ref().err().copied()));
            let overlays = overlays.iter().map(|(_, set)| set.as_ref().map_err(|why| *why));
            keys.push((id, SourceKey::of(shown, overlays), why));
        }
    }
    let cache = &mut s.drawing_scenes;
    for (id, now, why) in keys {
        let Some(now) = now else { continue };
        if let Some(entry) = cache.views.get_mut(&id).filter(|e| e.shows_the_same(state, &now)) {
            entry.state = state.clone();
            // A new reason is a new drawing of the view, so the sheet is assembled again.
            if entry.drawn.why != why {
                cache.serial += 1;
                (entry.serial, entry.drawn.why, entry.retold) = (cache.serial, why, true);
            }
        }
    }
}

/// The bodies pictures are drawn from now, and their looks, read once for `state` and the design:
/// as the design places its parts, as the lines are drawn ([`designed`]). Looks equal to the last
/// ones keep their identity, so a change that leaves them as they were keeps every picture current.
/// Bodies that can't be read now (the model is mid-gesture) say why and leave the last looks as they
/// were, so the pictures drawn from them aren't drawn again for it.
fn bodies(s: &mut Session, state: &Arc<ModelState>) -> (std::result::Result<Arc<ProductScene>, String>, Arc<Looks>) {
    if let Some(b) = &s.drawing_scenes.bodies
        && Arc::ptr_eq(&b.state, state)
        && Arc::ptr_eq(&b.doc, &s.doc)
        && !b.missing.iter().any(MissingReference::recovered)
    {
        return (b.scene.clone(), b.looks.clone());
    }
    let copy = designed(s);
    let scene = crate::product_scene::for_drawing(&copy).map_err(|e| e.to_string());
    let mut missing = Vec::new();
    let looks = copy.world_state().map_or(Looks(None), |placed| {
        let looks = Looks::of(&placed, scene.as_ref().ok());
        if looks.0.is_none()
            && let Ok(scene) = &scene
        {
            // A failed read returned a placeholder instead of the body's cached mesh.
            // Compare the actual slot in case a retry already published a mesh.
            for (body, slot) in placed.bodies.iter().zip(&scene.meshes) {
                if !body.cached_mesh().is_some_and(|mesh| Arc::ptr_eq(&mesh, &slot.mesh)) {
                    missing.push(body.missing_reference());
                }
            }
        }
        looks
    });
    let looks = match &s.drawing_scenes.bodies {
        Some(was) if scene.is_err() || *was.looks == looks => was.looks.clone(),
        _ => Arc::new(looks),
    };
    let scene = scene.map(Arc::new);
    s.drawing_scenes.bodies = Some(Bodies { state: state.clone(), doc: s.doc.clone(), scene: scene.clone(), looks: looks.clone(), missing });
    (scene, looks)
}

/// A view's pictures in its group, centred on it, bottom first.
fn pictures_of(drawn: &Drawn) -> impl Iterator<Item = &Picture> {
    drawn.group.iter().flat_map(|g| &g.items).filter_map(|item| if let Item::Picture(p) = item { Some(p) } else { None })
}

/// The first picture of a view of `on`, up to date itself, whose pixels aren't current, and what it
/// would be drawn from now. The bodies are read only when a view has a picture.
fn waiting_picture(s: &mut Session, on: &[(u64, DrawnView, Vec2)], state: &Arc<ModelState>) -> Option<(u64, Picture, DrawnFrom)> {
    let fresh = |s: &Session| on.iter().filter(|(id, view, _)| s.drawing_scenes.fresh(*id, state, view)).map(|(id, ..)| *id).collect::<Vec<_>>();
    let shaded: Vec<u64> =
        fresh(s).into_iter().filter(|id| s.drawing_scenes.views.get(id).is_some_and(|e| pictures_of(&e.drawn).next().is_some())).collect();
    if shaded.is_empty() {
        return None;
    }
    let (looks, dpi) = (bodies(s, state).1, dpi_now(s));
    shaded.into_iter().find_map(|id| {
        let entry = s.drawing_scenes.views.get(&id)?;
        let now = DrawnFrom::of(entry, &looks, dpi);
        let mut pictures = pictures_of(&entry.drawn);
        let picture = pictures.find(|p| !entry.pixels.get(&p.source).is_some_and(|px| px.current(&now)))?;
        Some((id, *picture, now))
    })
}

/// The grid the page draws `picture` on: its own at `dpi`, or at `dpi / k` for the least whole `k`
/// that keeps it within [`WINDOW_PICTURE_PIXELS`].
fn window_grid(picture: &Picture, dpi: f64) -> std::result::Result<PixelGrid, String> {
    let size = picture.rect.size();
    let at = |dpi: f64| (size.x * dpi / 25.4) * (size.y * dpi / 25.4);
    // The least k the area allows, then the next few, as each side rounds up to whole pixels.
    let least = (at(dpi) / WINDOW_PICTURE_PIXELS as f64).sqrt().floor();
    let least = if least.is_finite() && least >= 1.0 { least.min(1e6) as u32 } else { 1 };
    for k in least..least.saturating_add(4) {
        match picture.grid(dpi / f64::from(k)) {
            Ok(grid) if grid.pixels() <= WINDOW_PICTURE_PIXELS => return Ok(grid),
            Ok(_) | Err(PixelGridError::TooLarge { .. }) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err(format!("its picture is more than {WINDOW_PICTURE_PIXELS} pixels at any dpi"))
}

/// The grid the page draws `picture` on at the sheet's `dpi` ([`window_grid`]), or why it has none.
fn page_grid(picture: &Picture, dpi: Option<f64>) -> std::result::Result<PixelGrid, String> {
    dpi.ok_or_else(|| "its sheet isn't open".to_string()).and_then(|dpi| window_grid(picture, dpi))
}

/// The grid of a picture with no pixels: none, at its rectangle's corner.
fn no_pixels(picture: &Picture) -> PixelGrid {
    PixelGrid { x0: picture.rect.min.x, y0: picture.rect.min.y, pitch: 1.0, width: 0, height: 0 }
}

/// Draws bands of the picture being drawn until `spent` says so, and keeps it once whole. A picture
/// set up for anything else is replaced by the next setup, so it is never kept stale; one that can't
/// be drawn keeps why ([`finish_picture`]), so it isn't tried again until its view or its bodies
/// change.
fn draw_bands(s: &mut Session, spent: &mut dyn FnMut() -> bool) {
    let cache = &mut s.drawing_scenes;
    let Some(picturing) = cache.picturing.as_mut() else { return };
    let rows = loop {
        #[cfg(test)]
        {
            cache.bands += 1;
        }
        match picturing.rows.band() {
            Ok(None) if !spent() => {}
            Ok(None) => return,
            Ok(Some(rows)) => break Ok(Arc::from(rows)),
            Err(why) => break Err(why),
        }
    };
    let Some(Picturing { view, source, from, grid, tests, .. }) = cache.picturing.take() else { return };
    keep_pixels(s, view, source, Pixels { grid, rows, from, tests });
}

/// A picture's setup, worked out beside the window: the shown set, the parts its view draws and the
/// rows to draw, from a copy of the session and the bodies read for it.
struct PictureJob {
    copy: Session,
    ticket: PictureTicket,
    /// The body choices, frame and any cut that produced the lines.
    owners: Arc<Owners>,
    /// Its grid on the page, or the grid it has none on and why.
    grid: std::result::Result<PixelGrid, (PixelGrid, String)>,
    scene: std::result::Result<Arc<ProductScene>, String>,
    /// The pixel tests its view's other pictures cost, as they are now.
    others: u64,
    /// The pixel tests its view's pictures may cost together.
    max_pixel_tests: u64,
}

/// What a picture's setup was asked from: its request, its view, what the picture is drawn from,
/// and the session's world state and model revision then.
struct PictureTicket {
    request: u64,
    drawing: u64,
    model_revision: u64,
    state: Arc<ModelState>,
    view: u64,
    picture: Picture,
    from: DrawnFrom,
}

/// A picture's setup done: its grid, its pixel tests and its rows to draw, or its grid and why it
/// can't be drawn.
struct PictureDone {
    ticket: PictureTicket,
    started: std::result::Result<(PixelGrid, u64, PictureRows), (PixelGrid, String)>,
}

impl PictureJob {
    /// Sets the picture up from the frame and the parts its lines were drawn by ([`view_pictures`],
    /// centred on the view), within its view's pixel-test limit.
    fn run(self) -> PictureDone {
        let PictureJob { copy, ticket, owners, grid, scene, others, max_pixel_tests } = self;
        let started = grid.and_then(|grid| {
            let fail = |why: String| (grid, why);
            let scene = scene.map_err(fail)?;
            let from = owners.picture.as_ref().ok_or_else(|| fail("its view no longer draws it".into()))?;
            let pictures = view_pictures(from, &owners.bodies, Vec2::ZERO);
            let source = ticket.picture.source;
            let (_, wanted) = pictures.into_iter().find(|(s, _)| *s == source).ok_or_else(|| fail("its view no longer draws it".into()))?;
            let cut = from
                .section
                .as_ref()
                .map(|state| crate::product_scene::extract_state(&copy, state, Some(&ticket.state)))
                .transpose()
                .map_err(|e| fail(reason(e)))?;
            let whole = cut.as_ref().unwrap_or(&scene);
            let mut rows = PictureRows::new(whole, &wanted, &grid, GridWindow { x0: 0, y0: 0, x1: grid.width, y1: grid.height }).map_err(fail)?;
            let tests = rows.pixel_tests();
            if others.saturating_add(tests) > max_pixel_tests {
                return Err(fail(over_budget(max_pixel_tests)));
            }
            rows.prepare().map_err(fail)?;
            Ok((grid, tests, rows))
        });
        PictureDone { ticket, started }
    }
}

/// Asks for the setup of `waiting` ([`waiting_picture`]) on its grid at the sheet's dpi: the latest
/// request from now on. None when its view isn't drawn.
fn picture_job(s: &mut Session, waiting: (u64, Picture, DrawnFrom), state: &Arc<ModelState>) -> Option<PictureJob> {
    let (view, picture, from) = waiting;
    let entry = s.drawing_scenes.views.get(&view)?;
    let owners = entry.drawn.owners.clone()?;
    let others = entry.pixels.iter().filter(|(source, p)| **source != picture.source && p.current(&from)).map(|(_, p)| p.tests).sum();
    let max_pixel_tests = s.drawing_scenes.max_pixel_tests.unwrap_or(MAX_PICTURE_PIXEL_TESTS);
    let grid = page_grid(&picture, from.dpi).map_err(|why| (no_pixels(&picture), why));
    let scene = bodies(s, state).0;
    let request = REQUEST.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    s.drawing_scenes.ask(Request { number: request, view: None });
    let ticket = PictureTicket { request, drawing: s.open_drawing?, model_revision: s.model_revision(), state: state.clone(), view, picture, from };
    Some(PictureJob { copy: designed(s), ticket, owners, grid, scene, others, max_pixel_tests })
}

/// [`finish`] for a picture's setup: nothing it was asked from has changed, the design, the model
/// (by [`Session::model_revision`], so a selection or a hide doesn't throw the setup away) and what
/// the picture is drawn from. Then [`step`] draws its bands, or it keeps why it can't be
/// drawn.
fn finish_picture(s: &mut Session, done: PictureDone) -> bool {
    let PictureDone { ticket, started } = done;
    if !s.drawing_scenes.answered(ticket.request) {
        return false;
    }
    let holds = s.model_revision() == ticket.model_revision
        && s.world_state().is_ok_and(|state| Arc::ptr_eq(&state, &ticket.state))
        && (s.drawing_scenes.views.get(&ticket.view).zip(s.drawing_scenes.bodies.as_ref()))
            .is_some_and(|(entry, b)| ticket.from.same(&DrawnFrom::of(entry, &b.looks, dpi_now(s))));
    if !holds {
        return false;
    }
    let PictureTicket { view, picture, from, .. } = ticket;
    match started {
        Ok((grid, tests, rows)) => s.drawing_scenes.picturing = Some(Picturing { view, source: picture.source, from, grid, tests, rows }),
        Err((grid, why)) => {
            s.drawing_scenes.picturing = None;
            keep_pixels(s, view, picture.source, Pixels { grid, rows: Err(why), from, tests: 0 });
        }
    }
    true
}

/// Keeps `pixels` as picture `source` of view `view`, and forgets its pixels of pictures it no
/// longer draws. The cache's serial moves, so [`extract`] answers again.
fn keep_pixels(s: &mut Session, view: u64, source: u64, pixels: Pixels) {
    let cache = &mut s.drawing_scenes;
    let Some(entry) = cache.views.get_mut(&view) else { return };
    let drawn: BTreeSet<u64> = pictures_of(&entry.drawn).map(|p| p.source).collect();
    entry.pixels.retain(|source, _| drawn.contains(source));
    entry.pixels.insert(source, pixels);
    cache.serial += 1;
}

/// Each picture of the views `on` as the page shows it, then each image's on the sheet, and whether
/// one is waiting to be drawn: not while a deferred drawing holds, as nothing is drawn then.
fn sheet_pictures(s: &mut Session, d: &Drawing, on: &[(u64, DrawnView, Vec2)], state: &Arc<ModelState>) -> (Arc<[SheetPicture]>, bool) {
    let held = s.drawing_scenes.holds(d, state);
    let (mut pictures, waiting) = view_sheet_pictures(s, on, state, held);
    let (images, images_waiting) = images::pictures(s, d, held);
    pictures.extend(images);
    (pictures.into(), waiting || images_waiting)
}

/// Each picture of the views `on` as the page shows it, moved to its view's centre, and whether one
/// is waiting to be drawn. The bodies are read only when a view has a picture.
fn view_sheet_pictures(s: &mut Session, on: &[(u64, DrawnView, Vec2)], state: &Arc<ModelState>, held: bool) -> (Vec<SheetPicture>, bool) {
    if !on.iter().any(|(id, ..)| s.drawing_scenes.views.get(id).is_some_and(|e| pictures_of(&e.drawn).next().is_some())) {
        return (Vec::new(), false);
    }
    let (looks, dpi) = (bodies(s, state).1, dpi_now(s));
    let cache = &s.drawing_scenes;
    let (mut pictures, mut waiting) = (Vec::new(), false);
    for (id, view, centre) in on {
        let Some(entry) = cache.views.get(id) else { continue };
        let fresh = cache.fresh(*id, state, view);
        for picture in pictures_of(&entry.drawn) {
            let pixels = entry.pixels.get(&picture.source);
            let current = fresh && pixels.is_some_and(|p| p.current(&DrawnFrom::of(entry, &looks, dpi)));
            waiting |= !current && !held;
            let (grid, rows, why) = match pixels {
                Some(p) => (p.grid, p.rows.as_ref().ok().cloned(), p.rows.as_ref().err().cloned()),
                None => match page_grid(picture, dpi) {
                    Ok(grid) => (grid, None, None),
                    Err(why) => (no_pixels(picture), None, Some(why)),
                },
            };
            let grid = PixelGrid { x0: grid.x0 + centre.x, y0: grid.y0 + centre.y, ..grid };
            pictures.push(SheetPicture { source: picture.source, view: *id, grid, rows, stale: !current, why });
        }
    }
    (pictures, waiting)
}

/// Drawings with real, still-open Sheet tiles retain their live scenes and request tokens.
/// Legacy inline drawing sessions retain only their current cache, as before.
fn live_scene_drawings(s: &Session) -> BTreeSet<u64> {
    s.view_context
        .descriptors()
        .iter()
        .take(solidcraft_views::MAX_VIEWS)
        .filter_map(|view| {
            if view.kind != solidcraft_views::ViewKind::Sheet {
                return None;
            }
            let subject = view.subject.as_deref()?;
            if let Some((drawing, sheet)) = subject.split_once('/') {
                let (drawing, sheet) = (ids::decode(drawing)?, ids::decode(sheet)?);
                return s.doc.drawing(drawing)?.sheets.iter().any(|record| record.id == sheet).then_some(drawing);
            }
            let sheet = ids::decode(subject)?;
            let mut owners = s.doc.drawings.iter().filter(|drawing| drawing.sheets.iter().any(|record| record.id == sheet));
            let drawing = owners.next()?;
            owners.next().is_none().then_some(drawing.id)
        })
        .collect()
}

/// Release a closed tile's world states and in-flight work, keeping the existing bounded
/// last-line/picture fallback used when a drawing is reopened.
fn keep_closed_cache(kept: &mut KeptLines, drawing: u64, cache: Cache) {
    let Cache { views, dimensions, sketches, fills, .. } = cache;
    let sketches = sketches.into_iter().map(|(id, entry)| (id, KeptSketch { source: entry.source, context: entry.context, drawn: entry.drawn }));
    let fills = fills.into_iter().map(|(id, entry)| (id, KeptFill { source: entry.source, context: entry.context, drawn: entry.drawn }));
    kept.keep(drawing, Kept { sketches: sketches.collect(), fills: fills.collect(), ..Kept::closing(views, dimensions) });
}

/// Select the current drawing's cache without cancelling work on another visible Sheet.
/// At most MAX_VIEWS drawings can be parked. Closed/deleted tiles release their live caches;
/// authored data and the focused command receiver are untouched.
pub(crate) fn forget_closed(s: &mut Session) {
    let live = live_scene_drawings(s);
    let mut current = std::mem::take(&mut s.drawing_scenes);
    let mut parked = std::mem::take(&mut current.parked);
    let mut kept = std::mem::take(&mut current.kept);
    let retired: Vec<_> = parked.keys().copied().filter(|id| !live.contains(id) || s.doc.drawing(*id).is_none()).collect();
    for drawing in retired {
        if let Some(cache) = parked.remove(&drawing)
            && s.doc.drawing(drawing).is_some()
        {
            keep_closed_cache(&mut kept, drawing, *cache);
        }
    }
    let switches = current.drawing.is_some_and(|drawing| s.open_drawing != Some(drawing) || s.doc.drawing(drawing).is_none())
        || (current.drawing.is_none() && s.open_drawing.is_some_and(|drawing| parked.contains_key(&drawing)));
    if switches {
        if let Some(drawing) = current.drawing
            && s.doc.drawing(drawing).is_some()
        {
            if live.contains(&drawing) {
                parked.insert(drawing, Box::new(current));
            } else {
                keep_closed_cache(&mut kept, drawing, current);
            }
        }
        current = s.open_drawing.and_then(|drawing| parked.remove(&drawing)).map(|cache| *cache).unwrap_or_default();
    }
    kept.retain(|drawing| s.doc.drawings.iter().any(|record| record.id == drawing));
    current.parked = parked;
    current.kept = kept;
    // A note in a view may show the file's name, which a save under another one changes without a change
    // to the document: what reads the document is read again.
    if let Some(d) = s.open_drawing.and_then(|drawing| s.doc.drawing(drawing)) {
        let file = title_block_text::file_name(s, d);
        if current.file != file {
            current.file = file;
            for entry in current.dimensions.values_mut().filter(|entry| entry.record.reads_document()) {
                entry.revision = u64::MAX;
            }
        }
    }
    s.drawing_scenes = current;
}

#[cfg(test)]
#[path = "drawing_scene_tests.rs"]
pub(crate) mod tests;

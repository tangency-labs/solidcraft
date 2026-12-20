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
//! ([`title_block_text`]). Within a band, groups paint in the order they join: views by id, their
//! dimensions, notes and balloons by view and id. A shaded view's group holds its pictures under its lines;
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
//! [`hit`] says which of a scene's objects is under a point of the sheet, the one rule for picking
//! there: the sheet page's hover and `drawing.scene.hit`.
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

use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use cad_values::{Loop2, Region2, Seg2, Vec2};
use solidcraft_doc::bom::{Tree, Unlisted};
use solidcraft_doc::drawing::balloon::{Balloon, RowRead, balloon_rows};
use solidcraft_doc::drawing::cutting_line::CuttingLine;
use solidcraft_doc::drawing::dimension::{self, Dimension, DimensionKind};
use solidcraft_doc::drawing::flat_ref::{FlatFeatures, FlatKind, FlatRef, FlatShape};
use solidcraft_doc::drawing::note::{Anchor, Note};
use solidcraft_doc::drawing::symbol::{PlacedSymbol, Symbol};
use solidcraft_doc::drawing::view::{Cut, FlatOf, ResolvedView, View, ViewKind, ViewPlace};
use solidcraft_doc::drawing::{Drawing, FillRegionStatus, ResolvedSketchFill, Sheet, SheetSketch, SketchFill, Updates};
use solidcraft_doc::drawing_view::TangentEdges;
use solidcraft_doc::{DocError, Document, ModelState, ThreadInfo, expr::ParamDef, ids};
use solidcraft_feature_drawing::{detail_window, polyline_thin};
use solidcraft_geom::cell::{Part, Projection};
use solidcraft_geom::drawing_detail::{Boundary, Shape};
use solidcraft_geom::drawing_sheet::{PaperSize, SheetSize};
use solidcraft_geom::drawing_view::{Scale, ViewFrame, is_paper_coordinate};
use solidcraft_geom::paper::annotate::EndStyle;
use solidcraft_geom::paper::line::{LineGroup, LineKind};
use solidcraft_geom::paper::text::{Font, TextRun, font_in};
use solidcraft_geom::paper::{Dashes, DrawnFor, Group, Item, MAX_COORDINATE_MM, MAX_RECORDS, ObjectKind, Picture, Scene, check_path};
use solidcraft_geom::pixel_grid::{GridWindow, PixelGrid, PixelGridError};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb2, ArcMap};
use solidcraft_kernel::api::Plane;
use solidcraft_kernel::hlr::Source;
use solidcraft_render::job::MAX_PICTURE_PIXEL_TESTS;
use solidcraft_render::transmission::Transmission;
use solidcraft_render::{FaceAppearance, ProductScene, VisualStyle};
use solidcraft_sketch::PaperFonts;
use solidcraft_viewport::surface::OpaqueSurface;

use crate::drawing_dimension_paper::ViewShape;
use crate::drawing_picture::{PictureRows, over_budget, picture_items, view_parts, view_pictures};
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
mod build;
#[path = "drawing_scene_gdt.rs"]
pub mod gdt;
#[path = "drawing_scene_marks.rs"]
mod marks;
mod pick;
mod store;
pub use build::*;
pub use pick::*;
pub use store::*;

/// Eligible automatic marks and centre lines on one view, before exclusions.
pub(crate) fn automatic_mark_candidates(
    s: &Session,
    view: u64,
) -> Result<(Vec<solidcraft_doc::drawing::auto_marks::MarkCandidate>, Vec<solidcraft_doc::drawing::auto_marks::LineCandidate>)> {
    marks::candidates(s, view)
}

/// The command the sheet scene answers for, in its errors.
pub const CMD: &str = "drawing.scene";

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
    /// Its label, when it draws one ([`Drawing::label_text`]).
    pub label: Option<LabelState>,
    /// A section view's hatching, per body it hatches ([`crate::drawing_view::hatches`]).
    pub hatches: Vec<HatchState>,
    /// The records its lines count toward the sheet's [`MAX_RECORDS`], when it has lines: whether
    /// they are on the sheet or were refused at that limit.
    pub records: Option<usize>,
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
    /// Each manual centre mark and centre line drawn, with its ends.
    pub centres: Vec<CentreState>,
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
    /// What each view whose lines are in the scene drew them from: its world state and its bodies.
    drawn: Vec<(Arc<ModelState>, Arc<Owners>)>,
}

impl SheetScene {
    /// Each body the views in the scene draw, with the world state it was drawn from: what the sheet
    /// shows of the model, a deferred drawing's as it last was.
    pub fn bodies_drawn(&self) -> impl Iterator<Item = (&Arc<ModelState>, &Shown)> {
        self.drawn.iter().flat_map(|(state, owners)| owners.bodies.iter().map(move |shown| (state, shown)))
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
    /// A title block's, a dimension's, a note's, a balloon's or a table's text waits for the search for a font to fall back to: the
    /// page extracts again on its next tick, and the text is set once the search has answered.
    pub waiting_for_fonts: bool,
    /// Centre annotations omitted and why, as last shown.
    pub annotation_failures: Vec<AnnotationFailure>,
    /// Each manual centre mark and centre line drawn, with its ends, as last shown.
    pub centres: Vec<CentreState>,
    /// The pixels of each picture in `scene` drawn so far ([`SheetPicture`]): each view's by view and
    /// bottom first, then each image's, its placements by id and then its logos. Made again for each
    /// answer, so a picture done shows without the scene changing.
    pub pictures: Arc<[SheetPicture]>,
    /// A picture is out of date: [`step`] is drawing it, so the page keeps ticking.
    pub drawing_pictures: bool,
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
    /// The place as the view draws it, in paper millimetres from the sheet's lower-left corner.
    pub path: Vec<Seg2>,
    /// How far the view is turned on its sheet, as `path` is drawn.
    pub turn: crate::drawing_dimension_paper::Turn,
}

/// The id of the sheet `named` names in `drawing` (its id or its one name), refused as `cmd`: the
/// sheet a command asks to draw.
pub fn sheet_id(drawing: &Drawing, named: &str, cmd: &str) -> Result<u64> {
    let at = drawing.sheet_index(named).map_err(|e| bad(cmd, e.to_string()))?;
    drawing.sheets.get(at).map(|sheet| sheet.id).ok_or_else(|| bad(cmd, format!("no sheet `{named}`")))
}

/// A view's box, lines, centre-mark strokes and its neighbours' boxes read by [`view_shape_now`].
pub(crate) struct ShapeNow {
    boundary: Option<Aabb2>,
    lines: Option<Arc<Group>>,
    neighbours: Vec<Aabb2>,
    centre_strokes: Vec<(Vec2, Vec2)>,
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
    let room = crate::drawing_view::Room::on(crate::drawing_view::sheet(d, sheet, "drawing.scene").ok()?, "drawing.scene").ok()?;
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

struct BreakFrame {
    centre: Vec2,
    frame: ViewFrame,
    bounds: Aabb2,
    map: Option<solidcraft_geom::drawing_break::BreakMap>,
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

#[derive(Clone, Debug)]
struct DrawnSketch {
    group: Option<Group>,
    status: SketchStatus,
    /// The view it is drawn through: its strokes are in that view's plane until the sheet is put
    /// together ([`Assembly::add_sketches`]). None for a sheet's own, already on paper.
    view: Option<u64>,
}

#[derive(Clone, Debug)]
struct DrawnFill {
    sketch: u64,
    group: Option<Group>,
    status: FillStatus,
}

type FillRegions = std::result::Result<Vec<ResolvedSketchFill>, String>;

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
    /// What drew each item of `group`, for [`line_at`].
    owners: Option<Arc<Owners>>,
    /// What it says beside its lines ([`ViewState::why`]).
    why: Option<String>,
    /// A section view's hatching ([`ViewState::hatches`]).
    hatches: Vec<HatchState>,
    /// Paper chord tolerance (`mm`) used to draw this view's curves, when drawn from model lines.
    /// Used only if the view or its sheet exceeds [`MAX_RECORDS`] to simplify dense polyline runs
    /// to the same paper chord bound used for analytic conics.
    chord_mm: Option<f64>,
    /// The fonts its group's text uses: a flat pattern view's bend notes'.
    fonts: Vec<Font>,
}

/// What drew each item of a view's group: for a stroke, the body (its index among `bodies`) and what
/// of it; nothing for a picture.
#[derive(Debug)]
struct Owners {
    bodies: Vec<Shown>,
    items: Vec<Option<(usize, Source)>>,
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

/// What a view's dimensions path reads: a dimension, a note that moves with the view (and the view),
/// or a balloon.
#[derive(Clone, Debug)]
enum Annotation {
    Dimension(Arc<Dimension>),
    Note(Arc<Note>, u64),
    Balloon(Arc<Balloon>),
}

/// What a drawing's dimensions read and are set in: its units (the design's, when it follows them),
/// how it writes a length or decimal, its language, its font, its text direction and how each sheet
/// ends their lines. A dimension drawn in other ones is read again.
#[derive(Clone, Debug, PartialEq)]
struct Lettering {
    units: String,
    length_format: solidcraft_doc::drawing::length_format::LengthFormat,
    number: solidcraft_doc::display_units::NumberFormat,
    language: String,
    font: String,
    text_direction: crate::drawing_dimension_paper::TextDirection,
    /// The drawing's dimension text height: a change draws its dimensions again.
    text_height: f64,
    ends: Vec<Option<EndStyle>>,
}

/// One of a view's overlays as [`draw`] draws it (#13048): the session its position draws from and
/// the parts that position moves ([`crate::drawing_view::overlays`]), or why it can't be drawn.
type Overlay<'a> = std::result::Result<(&'a Session, ShownSet), Unmeasured>;

/// `balloons`, each on its view (`frame`, as [`draw_dimensions`] gives it), read once, their edges
/// as dimensions are ([`read_with`]): their rows by the one rule `drawing.balloon.inspect` reads them
/// by ([`balloon_rows`]), and each one's leader to its edge's middle now, through the view's
/// frame. One with no row has an empty circle and says why; one whose view isn't drawn has no lines;
/// A note or a revision tag on a sheet (its group's kind says which), set with the sheet's title
/// block: it reads no model, so it is set again only when the sheet's text is ([`Assembled::reads`]).
#[derive(Clone, Debug, PartialEq)]
struct SheetText {
    object: u64,
    group: Group,
    fonts: Vec<Font>,
    why: Option<String>,
}

/// A view's label set on paper round its own middle ([`crate::drawing_note_paper::label_group`]), for
/// [`assemble`] to place by its view. It reads no model, so it is set with the sheet's text.
#[derive(Clone, Debug, PartialEq)]
struct SetLabel {
    view: u64,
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
    line_group: LineGroup,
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
    line_group: LineGroup,
    letter: Group,
    fonts: Vec<Font>,
    half: Vec2,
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
    dimensions: Vec<DimensionState>,
    notes: Vec<NoteState>,
    annotation_failures: Vec<AnnotationFailure>,
    /// Each manual centre mark and centre line that joined, with its ends.
    centres: Vec<CentreState>,
    gap_obstacles: solidcraft_feature_drawing::drawing_centre_mark::GapObstacles,
    balloons: Vec<BalloonState>,
    tags: Vec<TagState>,
    sketches: Vec<SketchState>,
    fills: Vec<FillState>,
}

/// Why a group stayed out of a scene.
enum LeftOut {
    TooManyRecords,
    Invalid(String),
}

/// One view's place in the paint order: its centre and what it drew (see [`paint_by_position`]),
/// and how many groups and objects it added to the sheet.
struct ViewRun {
    key: [f64; 7],
    groups: usize,
    objects: usize,
}

/// A symbol placed on a sheet or one of its views, with what it is drawn from: its definition and
/// the line group its strokes are in (its view's, else its sheet's, else the drawing's).
#[derive(Clone, Debug, PartialEq)]
struct SymbolMark {
    placed: Arc<PlacedSymbol>,
    symbol: Arc<Symbol>,
    line_group: LineGroup,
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
    /// drew the others from, lent from each view's job to the next while views wait, so a sheet's
    /// views prepare each body once (#25781). Once no view waits the meshes go
    /// ([`PreparedBodies::rest`]); the rest serves a view drawn again from the same model state, at
    /// another scale or in another style, until the model changes.
    prepared: Option<Box<PreparedBodies>>,
    /// Recently drawn sections' prepared cut bodies and scale-independent HLR drawings.
    section_prepared: SectionCaches,
    last: Option<Assembled>,
    /// The world state a deferred drawing may draw from: its last [`update`].
    updated: Option<Arc<ModelState>>,
    /// Numbers each view drawn and each read of dimensions, so a scene is assembled again only when
    /// one of its views or dimensions was.
    serial: u64,
    /// The views' lines of each drawing closed, for when it opens again. They outlive the rest.
    kept: KeptLines,
    /// The latest view asked of [`begin`]: the one result [`finish`] may take.
    requested: Option<u64>,
    /// A drawing's view boxes as its page last drew them, by view id, in a preview's copy of the session
    /// ([`preview_cache`]), which keeps no views of its own: what [`last_box`] reads there.
    boxes: Option<(u64, BTreeMap<u64, Aabb2>)>,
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
    /// The saved centre annotations on this view that `marks` were built from.
    centre_key: ViewCentreKey,
    serial: u64,
    /// Its pictures' pixels, by source, carried over from its last drawing until drawn again.
    pixels: BTreeMap<u64, Pixels>,
    /// Its reason was replaced when it took a model state that shows the same
    /// ([`keep_what_shows_the_same`]): what drawing it said besides (a section's uncut parts, a
    /// hatch left out) is no longer in it, so a command's read draws it again for its words.
    retold: bool,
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

/// Every body the design places as its pictures draw them ([`crate::product_scene::extract_where`]),
/// and how they look, read once for the world state and design they are for.
struct Bodies {
    state: Arc<ModelState>,
    doc: Arc<Document>,
    scene: std::result::Result<Arc<ProductScene>, String>,
    looks: Arc<Looks>,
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

/// Saved centre annotations on one view that feed linear dimension extension-line reach (manual
/// centre marks, centre lines, pitch circles, and automatic mark rules).
#[derive(Clone, Debug, Default, PartialEq)]
struct ViewCentreKey {
    marks: Vec<Arc<solidcraft_doc::drawing::centre_mark::CentreMark>>,
    lines: Vec<Arc<solidcraft_doc::drawing::centre_line::CentreLine>>,
    circles: Vec<Arc<solidcraft_doc::drawing::centre_circle::CentreCircle>>,
    automatic: Option<solidcraft_doc::drawing::view::AutoMarks>,
}

impl ViewCentreKey {
    fn of(d: &Drawing, view: u64) -> Self {
        Self {
            marks: d.centre_marks.iter().filter(|m| m.view == view).cloned().collect(),
            lines: d.centre_lines.iter().filter(|l| l.view == view).cloned().collect(),
            circles: d.centre_circles.iter().filter(|c| c.view == view).cloned().collect(),
            automatic: d.view(view).and_then(|v| v.centre_marks.clone()),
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
/// world state, its view's drawing (by serial, which holds its frame), the drawing's lettering, for
/// a linear dimension its view's centre annotations, and, for one that reads the document, the
/// document's revision ([`Annotation::reads_document`]). Kept as a view's entry is ([`Entry`]).
#[derive(Clone)]
struct DimensionEntry {
    state: Arc<ModelState>,
    record: Annotation,
    view_serial: u64,
    lettering: Lettering,
    centre: ViewCentreKey,
    revision: u64,
    drawn: DrawnDimension,
    serial: u64,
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
    /// The GD&T frames and datum features in the views, and the standard they are drawn in.
    frames: Vec<Arc<solidcraft_doc::drawing::gdt::FeatureFrame>>,
    datums: Vec<Arc<solidcraft_doc::drawing::gdt::DatumFeature>>,
    gdt_standard: solidcraft_geom::gdt::Standard,
    /// Views whose centre references cannot be read from the host design.
    centre_foreign_views: Vec<u64>,
    /// Views whose flat pattern has no model edges for centre references.
    centre_flat_views: Vec<u64>,
    automatic: Vec<(u64, solidcraft_doc::drawing::view::AutoMarks)>,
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

/// The heap a sheet keeps between drawings at most, all its stores together: the design's and each
/// section's prepared bodies, meshes, the index over them, the scenes `hlr` drew and original
/// strokes kept for another break edit ([`Cache::keep_within`]). Each store has its own caps too;
/// this one bounds their sum.
const SHEET_KEPT_BYTES: usize = 512 << 20;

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
    forget_closed(s);
    let d = s.drawing(CMD)?.clone();
    let state = s.world_state()?;
    let lettering = Lettering::of(s, &d);
    let on = views_on(s, &d, sheet)?;
    let handed_back = set_waiting_dimensions(s, &d, &on, &state, &lettering);
    let revision = s.revision;
    let has_marks = !d.centre_marks.is_empty()
        || !d.centre_lines.is_empty()
        || !d.centre_circles.is_empty()
        || !d.feature_frames.is_empty()
        || !d.datum_features.is_empty()
        || d.views.iter().any(|v| v.centre_marks.is_some());
    let reference_statuses: Vec<_> =
        if has_marks { s.model.results.iter().map(|r| (r.id, r.skipped, r.error.clone())).collect() } else { Vec::new() };
    let designs: Vec<Option<Arc<DesignHidden>>> = on.iter().map(|(_, view, _)| view.design.clone()).collect();
    let last = s.drawing_scenes.last.as_ref().filter(|last| !last.pending && last.reads(sheet, &d, &s.doc, &state, &lettering));
    if let Some(last) = last
        && last.serial == s.drawing_scenes.serial
        && last.reference_statuses == reference_statuses
        && last.designs == designs
    {
        return Ok(last.answer.clone());
    }
    // The title block's cells, the sheet's notes, its views' labels and its tables are read and set again only for another
    // sheet, drawing, design, model or lettering (a name or a mass can change them), not for each view drawn.
    let (cells, text, notes, labels, tables, pending) = match last {
        Some(last) => (last.cells.clone(), last.text.clone(), last.notes.clone(), last.labels.clone(), last.tables.clone(), false),
        None => {
            let cells = cell_texts(s, &d, sheet);
            let record = sheet_of(&d, sheet)?;
            let (text, block_pending) = block_text(record, &lettering, &cells, false)?;
            let (notes, notes_pending) = sheet_texts(s, &d, sheet, &lettering, false);
            let (labels, labels_pending) = view_labels(&d, d.views.iter().map(|v| &**v).filter(|v| labels_on(&d, v, sheet)), &lettering, false);
            let tables = sheet_tables(s, &d, record, &lettering, false);
            let pending = block_pending || notes_pending || labels_pending || tables.pending;
            (cells, Arc::new(text), Arc::new(notes), Arc::new(labels), Arc::new(tables), pending)
        }
    };
    let doc = s.doc.clone();
    let record = sheet_of(&d, sheet)?;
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
    let waiting_for_fonts = pending || handed_back || !cache.waiting_dimensions(&d, &on, &state, &lettering, revision).is_empty();
    let inputs = cache.inputs(&d, record, &on);
    let (scene, views, objects, dimensions, notes_drawn, balloons, table_states, tags, sketches, fills, annotation_failures, centres, generation) =
        match cache.last.take() {
            // Text set while a font was looked for can differ with the same cells and faces.
            Some(last)
                if !last.pending
                    && !pending
                    && last.inputs == inputs
                    && last.cells == cells
                    && last.text.faces() == text.faces()
                    && last.notes == notes
                    && last.labels == labels
                    && last.tables == tables
                    && last.reference_statuses == reference_statuses
                    && ((inputs.marks.is_empty()
                        && inputs.lines.is_empty()
                        && inputs.frames.is_empty()
                        && inputs.datums.is_empty()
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
                    answer.centres,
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
                assembly.add_dimensions(inputs.dimensions.iter().filter_map(|(id, _)| cache.dimensions.get(id).map(|e| &e.drawn)));
                // Resolve centre marks against the accepted view frames before sheet content joins.
                let datum_lines = dimension_lines(inputs.dimensions.iter().filter_map(|(id, _)| cache.dimensions.get(id).map(|e| &e.drawn)));
                let (mark_groups, fresh_marks) = provider_marks(s, &d, &on, &state, &assembly.placed, &assembly.states, &datum_lines);
                assembly.add_centre_annotations(mark_groups);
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
                let centres = std::mem::take(&mut assembly.centres);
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
                    centres,
                    generation,
                )
            }
        };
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
        centres,
        sketches,
        stale_sketches,
        fills,
        stale_fills,
        pictures,
        drawing_pictures,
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
        cells,
        text,
        notes,
        labels,
        tables,
        pending,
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
    let resolved = marks::groups(s, d, &frames, automatic.then_some(&shown), dimensions);
    let owner = |object| {
        d.centre_mark(object)
            .map(|m| m.view)
            .or_else(|| d.centre_line(object).map(|l| l.view))
            .or_else(|| d.centre_circle(object).map(|c| c.view))
            .or_else(|| d.feature_frame(object).map(|f| f.view))
            .or_else(|| d.datum_feature(object).map(|x| x.view))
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
        let why = if crate::drawing_view::centre_on_another_design(d, group.view) {
            Some("centre annotations on a view of another design are not supported yet")
        } else if d.view(group.view).and_then(crate::drawing_view::no_model_edges).is_some() {
            Some("centre annotations on a flat pattern view are not supported yet")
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
    if let Some(prepared) = &mut s.drawing_scenes.prepared {
        prepared.rest();
    }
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
    View(ViewJob),
    Picture(PictureJob),
    Image(images::ImageJob),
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
    /// when `copy` isn't it: a view in another position, with overlays. Boxed, so a job keeps one
    /// session's size in [`Work`], beside a picture's.
    base: Option<Box<Session>>,
    /// The drawing open when the job was asked for: its records of the view's dimensions and notes.
    drawing: Arc<Drawing>,
    ticket: Ticket,
    /// The cache's shown set, reused when it is for the copy's world state.
    shown: Option<ShownFor>,
    /// The bodies earlier views of that world state prepared for their exact lines, when the view
    /// draws the design as it places its parts; else none, and its own aren't kept. Boxed: a job
    /// moves between threads.
    prepared: Option<Box<PreparedBodies>>,
    /// For a placed section view, its own cut bodies' prepared cache, kept apart from `prepared`.
    /// Boxed: a job moves between threads.
    section_prepared: Option<Box<SectionPrepared>>,
    /// The boxes of the other views on its sheet as the cache last drew them, from its centre: what its
    /// ordinate sets keep off ([`neighbours`]).
    neighbours: Vec<Aabb2>,
}

/// What a job was asked from: its request, the view as it resolved, and the session's world state,
/// revision and the drawing's lettering then.
struct Ticket {
    request: u64,
    drawing: u64,
    view: u64,
    resolved: DrawnView,
    state: Arc<ModelState>,
    revision: u64,
    lettering: Lettering,
}

/// A view job's work: the view's lines and what they show, its dimensions and notes through its new
/// frame, and the shown set they were drawn from.
struct ViewDone {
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
    prepared: Option<Box<PreparedBodies>>,
    /// For a placed section view, its updated per-view prepared cache.
    section_prepared: Option<Box<SectionPrepared>>,
}

impl ViewJob {
    /// Works the view's lines, dimensions and notes out: the one long piece of work, on any thread.
    fn run(self) -> ViewDone {
        let ViewJob { copy, refused, later, placed, base, drawing, ticket, shown, mut prepared, mut section_prepared, neighbours } = self;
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
        let mut scratch_prepared = PreparedBodies::default();
        let active_prepared = prepared.as_deref_mut().unwrap_or(&mut scratch_prepared);
        let mut drawn = draw(from, &failing, &shown, &overlays, active_prepared, section_prepared.as_deref_mut(), ticket.view, &ticket.resolved);
        if panicked {
            drawn.status = Status::Failed(COPY_PANICKED.into());
        }
        let shows = SourceKey::of(&shown, overlays.iter().map(|overlay| overlay.as_ref().map(|(_, set)| set).map_err(|why| *why)));
        // The view's dimensions and notes through its new frame, taken in the same swap as its lines.
        let frame = drawn.frame.map(|frame| (frame, ticket.resolved.line_group.value));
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
            all
        } else {
            marks::unframed(&drawing, ticket.view, &drawn.status)
        };
        let shown = placed.then_some((state, shown));
        let prepared = placed.then_some(prepared).flatten();
        let section_prepared = placed.then_some(section_prepared).flatten();
        ViewDone { ticket, drawn, shows, dimensions, lines, marks, shown, prepared, section_prepared }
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
            Some(Job(Work::View(job_for(s, &d, id, view.clone(), state, near))))
        }
        Next::Images => images::job(s).map(|job| Job(Work::Image(job))),
        Next::PictureSetup(waiting) => picture_job(s, waiting, &state).map(|job| Job(Work::Picture(job))),
        Next::Dimensions(_) | Next::Fills | Next::Sketches | Next::Bands => None,
    }
}

/// Asks for view `id` of drawing `d`, resolved as `view`, of the world `state`: the latest request
/// from now on.
fn job_for(s: &mut Session, d: &Arc<Drawing>, id: u64, view: DrawnView, state: Arc<ModelState>, neighbours: Vec<Aabb2>) -> ViewJob {
    let request = REQUEST.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    s.drawing_scenes.requested = Some(request);
    let lettering = Lettering::of(s, d);
    let choice = ViewSessions::new(s).choice(&view);
    let placed = choice.is_placed();
    let (copy, refused, later, shown, base) = if placed {
        (designed(s), None, None, s.drawing_scenes.shown.take(), None)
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
            let mut prepared = s.drawing_scenes.prepared.take().unwrap_or_default();
            prepared.carry(&state);
            (Some(prepared), None)
        }
    } else {
        (None, None)
    };
    let ticket = Ticket { request, drawing: d.id, view: id, resolved: view, state, revision: s.revision, lettering };
    ViewJob { copy, refused, later, placed, base, drawing: d.clone(), ticket, shown, prepared, section_prepared, neighbours }
}

/// Takes a job's work into the cache when it is for its latest request and nothing it was asked from
/// has changed since. Otherwise it is dropped and nothing changes, but for the bodies a view's job
/// prepared, kept for the next view (`Cache::take_back`). Says whether it was taken.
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
/// and the view as it resolves.
fn finish_view(s: &mut Session, done: ViewDone) -> bool {
    let ViewDone { ticket, drawn, shows, dimensions, lines, marks, shown, prepared, section_prepared } = done;
    if s.drawing_scenes.requested != Some(ticket.request) {
        s.drawing_scenes.take_back(ticket.view, prepared, section_prepared);
        return false;
    }
    s.drawing_scenes.requested = None;
    // Any change to the document since, even one undone, moves the revision: so the drawing, its
    // dimensions' records and its lettering (units, font, language) are as they were.
    let holds = s.revision == ticket.revision
        && s.world_state().is_ok_and(|state| Arc::ptr_eq(&state, &ticket.state))
        && s.drawing(CMD).ok().and_then(|d| drawn_view(s, d, ticket.view).ok()).is_some_and(|view| view == ticket.resolved);
    if !holds {
        s.drawing_scenes.take_back(ticket.view, prepared, section_prepared);
        return false;
    }
    let Ok(d) = s.drawing(CMD).cloned() else {
        s.drawing_scenes.take_back(ticket.view, prepared, section_prepared);
        return false;
    };
    let centre_key = ViewCentreKey::of(&d, ticket.view);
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
    cache.keep_dimensions(dimensions, lines, &ticket.state, serial, &ticket.lettering, ticket.revision, &d);
    // Include the new view's optional original strokes, also when it was the last view to draw
    // (a sheet with none waiting asks [`next`] nothing more).
    cache.keep_within(SHEET_KEPT_BYTES);
    #[cfg(test)]
    {
        cache.projections += 1;
    }
    true
}

/// Forgets the current drawing's request: its lines, when they come, are dropped. Another live
/// drawing's request remains independent.
pub fn cancel(s: &mut Session) {
    forget_closed(s);
    s.drawing_scenes.requested = None;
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
    let frame = entry.and_then(|e| Some((e.drawn.frame?, e.view.line_group.value)));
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
    let cache = &mut s.drawing_scenes;
    if cache.drawing != Some(d.id) {
        cache.take_kept(d.id);
        cache.drawing = Some(d.id);
    }
    keep_what_shows_the_same(s, on, state);
}

/// Sets the text of each dimension and note on `on` that waited for its font, once the search has
/// answered: one read of those alone, kept only when its text is set, so a text still waiting
/// changes nothing. Says whether it handed any back to its view's job: that text still waits, though
/// its view, now out of date, no longer counts it.
fn set_waiting_dimensions(s: &mut Session, d: &Drawing, on: &[(u64, DrawnView, Vec2)], state: &Arc<ModelState>, lettering: &Lettering) -> bool {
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
    let frame = |view: u64| cache.views.get(&view).and_then(|e| Some((e.drawn.frame?, e.view.line_group.value)));
    let near = all_neighbours(d, &cache.boxes(on));
    let centre_strokes: BTreeMap<u64, Vec<(Vec2, Vec2)>> = cache.views.iter().map(|(&id, e)| (id, centre_strokes_for_view(s, d, id, e))).collect();
    let shape = |view: u64| {
        let neighbours = near.get(&view).map_or(&[][..], Vec::as_slice);
        let strokes = centre_strokes.get(&view).map_or(&[][..], Vec::as_slice);
        cache.views.get(&view).map_or_else(ViewShape::default, |e| e.drawn.shape(neighbours, strokes))
    };
    let lines = draw_dimensions(s, Some(&mut ViewSessions::new(s)), d, &waiting, frame, shape, false);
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
                Ok(set) => crate::drawing_view::overlays(&mut sessions, &view, &set.of_view(&view)),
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
    if let Some(b) = s.drawing_scenes.bodies.as_ref().filter(|b| Arc::ptr_eq(&b.state, state) && Arc::ptr_eq(&b.doc, &s.doc)) {
        return (b.scene.clone(), b.looks.clone());
    }
    let copy = designed(s);
    let scene = crate::product_scene::extract_where(&copy, |_| true).map_err(|e| e.to_string());
    if let (Err(why), Some(was)) = (&scene, &s.drawing_scenes.bodies) {
        return (Err(why.clone()), was.looks.clone());
    }
    let looks = copy.world_state().map_or(Looks(None), |placed| Looks::of(&placed, scene.as_ref().ok()));
    let looks = match &s.drawing_scenes.bodies {
        Some(was) if *was.looks == looks => was.looks.clone(),
        _ => Arc::new(looks),
    };
    let scene = scene.map(Arc::new);
    s.drawing_scenes.bodies = Some(Bodies { state: state.clone(), doc: s.doc.clone(), scene: scene.clone(), looks: looks.clone() });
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
    /// Its view as it resolved when drawn.
    resolved: DrawnView,
    /// Its grid on the page, or the grid it has none on and why.
    grid: std::result::Result<PixelGrid, (PixelGrid, String)>,
    scene: std::result::Result<Arc<ProductScene>, String>,
    /// The pixel tests its view's other pictures cost, as they are now.
    others: u64,
    /// The pixel tests its view's pictures may cost together.
    max_pixel_tests: u64,
}

/// What a picture's setup was asked from: its request, its view, what the picture is drawn from,
/// and the session's world state and revision then.
struct PictureTicket {
    request: u64,
    drawing: u64,
    revision: u64,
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
        let PictureJob { copy, ticket, resolved, grid, scene, others, max_pixel_tests } = self;
        let started = grid.and_then(|grid| {
            let fail = |why: String| (grid, why);
            let scene = scene.map_err(fail)?;
            let shown = crate::drawing_view::shown(&copy);
            let pictures = view_pictures(&shown, ticket.view, &resolved, Vec2::ZERO).map_err(|e| fail(reason(e)))?;
            let source = ticket.picture.source;
            let (_, wanted) = pictures.into_iter().find(|(s, _)| *s == source).ok_or_else(|| fail("its view no longer draws it".into()))?;
            let mut rows = PictureRows::new(&scene, &wanted, &grid, GridWindow { x0: 0, y0: 0, x1: grid.width, y1: grid.height }).map_err(fail)?;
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
    let resolved = entry.view.clone();
    let others = entry.pixels.iter().filter(|(source, p)| **source != picture.source && p.current(&from)).map(|(_, p)| p.tests).sum();
    let max_pixel_tests = s.drawing_scenes.max_pixel_tests.unwrap_or(MAX_PICTURE_PIXEL_TESTS);
    let grid = page_grid(&picture, from.dpi).map_err(|why| (no_pixels(&picture), why));
    let scene = bodies(s, state).0;
    let request = REQUEST.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    s.drawing_scenes.requested = Some(request);
    let ticket = PictureTicket { request, drawing: s.open_drawing?, revision: s.revision, state: state.clone(), view, picture, from };
    Some(PictureJob { copy: designed(s), ticket, resolved, grid, scene, others, max_pixel_tests })
}

/// [`finish`] for a picture's setup: nothing it was asked from has changed, the design, the model,
/// and what the picture is drawn from. Then [`step`] draws its bands, or it keeps why it can't be
/// drawn.
fn finish_picture(s: &mut Session, done: PictureDone) -> bool {
    let PictureDone { ticket, started } = done;
    if s.drawing_scenes.requested != Some(ticket.request) {
        return false;
    }
    s.drawing_scenes.requested = None;
    let holds = s.revision == ticket.revision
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

/// Select the current drawing's cache without cancelling work on another visible Sheet.
/// At most MAX_VIEWS drawings can be parked. Closed/deleted tiles release their live caches;
#[cfg(test)]
#[path = "drawing_scene_tests.rs"]
pub(crate) mod tests;

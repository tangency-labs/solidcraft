//! Edit a T-spline Surface (#446) on the canvas. Its cage (the cage points, the cage's lines and
//! its squares) is drawn, picked and moved by the shared cage editor ([`crate::cage_edit`]), here
//! through the viewport's own selection. Hovering a part lights it up; a click picks it, Shift or
//! Ctrl+click adds or takes out, a box picks the points in it, and the triad on the picks moves
//! their points. What is the T-spline's own is here. A right-click opens the
//! cage's menu (Split in Four, Split Lengthwise, Split Crosswise, Merge Squares, Attach Side,
//! Finish, Cancel). There is no card: Enter finishes, Escape cancels, as the view's corner buttons
//! do. Each change is one command, undoable on its own: `surface.tspline.move_points` when a drag
//! ends, `surface.tspline.split` and `merge` from the menu. Split Lengthwise and Split Crosswise
//! are the split with `cut`: each picked square in two, along or across the row the picks make,
//! which way that is being the kernel's to say.
//! Finish keeps them; Cancel puts the feature back as it was when the editor opened (one more
//! undoable edit). The editor closes with its feature.
//!
//! A side of the cage can be attached to edges of another body, or at Touch (G0) to sketch curves,
//! planar or 3D. Lines picked on one side of the cage name that side, and the menu offers Attach
//! Side at a continuity (or, on an attached side, Continuity and Detach Side). Attaching picks the
//! edges on the model, as chains, through the view's own picking, as a dialog's edge input does,
//! and at Touch the sketch curves one by one: Enter attaches (`surface.tspline.attach`), Escape
//! goes back to the cage. Only the bodies and sketches the net calls attachable are picked: those
//! made before the T-spline in the timeline, all the sheet is built from. Hovering a body or a
//! sketch curve made after it says so, with the tip to move the T-spline after it (the editor never
//! moves it). A side along curves offers Tangent and Curvature greyed, saying why. An attached
//! side's points are locked: drawn in the locked colour and never picked to move. Where an attached
//! edge has a face on each side, a small arrow points into the face the sheet continues; a click
//! turns it to the other face, and its menu puts it back to Automatic (`surface.tspline.continue`).
//!
//! Each edge of an attached side's chain of two edges or more has a small diamond at its middle.
//! Right-clicking it opens Edge Continuity, for that edge alone (`surface.tspline.edge_order`): the
//! side is then tangent along some edges and only touching along others, eased from one to the
//! next. An edge with its own continuity, not the side's, has its diamond filled and its continuity
//! written beside it; hovering a diamond says the edge's continuity and how to change it. Choosing
//! the side's own continuity takes the edge's away.
//!
//! On a cage of several charts a side of the sheet is a run of chart sides between two corners of
//! the sheet (a polygon's side is two kites' sides). The net names each chart side's run, so lines
//! on any part of it name the whole side, by the run's lowest chart and its side there, as the
//! commands save it; the commands are sent that chart (`chart`, left out for chart 0, as before
//! charts).
//!
//! A picked free point has a hatched weight ring round it, its radius growing with the cube root of
//! the point's weight. Dragging a ring out raises the picked points' weights by one factor, pulling
//! the surface towards them; in lowers them. The drag is clamped to the factors that keep the cage
//! well formed (`surface.tspline.weight_range`, read when it starts) and runs one
//! `surface.tspline.weight` when let go; Escape drops it. The weight shows in a tooltip while a ring
//! is hovered or dragged; a locked point has no ring, and a press on one says why.
//!
//! A star point (where 3, or 5 and more, charts of the cage meet) is drawn as a cage point with a
//! ring round it, in the point's own colour, and hovering it names its lines. With a square of its
//! rings or the point itself picked, the menu offers Split Round Star Point and Merge Round Star
//! Point: the split or merge of one square of its rings, which the command takes as the rings
//! round the star point.
//!
//! A fill's rim has its markers (`tspline_rim`), as in the Opening tool: a plain click on the rim
//! marks it there, a mark or a turn of the grid drags along the rim, and a marker's right-click
//! makes it a corner, straight, or takes it away (`surface.tspline.mark`, which lays the fill out
//! again: shaping is lost).
//!
//! The sides of a fill, or of a T-spline that replaced a face, are attached to the edges it was made
//! on: they never offer Attach Side or Detach Side. Continuity changes a side's edges, Edge
//! Continuity one of them, and All Sides Continuity, in the menu wherever it opens, all at once
//! (`surface.tspline.edge_order`; the points shaped keep their places where they stay free). A
//! replacement also offers As the face was.

use std::collections::{BTreeSet, HashMap};

use cad_geom::det::DetMath as _;
use cad_values::Vec3;
use egui::{Pos2, Shape, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::doc::tspline_surface::is_shaped;
use solidcraft_engine::kernel::{Builds as _, Construction, Continuity};
use solidcraft_kernel::form_maths;
use solidcraft_kernel::tspline::{MAX_WEIGHT, MIN_WEIGHT};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::continuity;

use crate::{
    SolveApp,
    cage_edit::{self, Cage, CageEditor, Grab, Kinds, POINT_REACH, Part, Picks},
    dialogs::{Dialog, Kind},
    selection::{SelInput, SelectionExt as _},
    tspline_rim::{self, Marker, RimDrag},
    viewport::{Hit, Proj},
};

/// How long a flip widget's arrow is drawn, on screen.
const FLIP_LENGTH: f32 = 22.0;
/// Half the width of a weight ring's hatched band, on screen.
const RING_BAND: f32 = 2.0;
/// How near a weight ring's circle a press takes it, on screen.
const RING_REACH: f32 = 5.0;
/// The hatch strokes round a weight ring.
const RING_STROKES: usize = 28;
/// Handles at or past this are cage lines (their index less it).
const LINES: usize = 1 << 24;
/// Handles at or past this are squares (their index less it).
const SQUARES: usize = 1 << 25;
/// Handles at or past this are flip widgets (their index less it).
const FLIPS: usize = 1 << 26;
/// Handles at or past this are the attached chains' edge markers (their index less it).
const EDGES: usize = 1 << 27;
/// Half the width of an edge marker's diamond, on screen.
const EDGE_MARK: f32 = 4.5;

/// The commands that tie a side to edges, untie it, and pin the face an edge continues.
const ATTACH: &str = "surface.tspline.attach";
const DETACH: &str = "surface.tspline.detach";
const BAND: &str = "surface.tspline.band";
const MARK: &str = "surface.tspline.mark";
const CONTINUE: &str = "surface.tspline.continue";
/// The command that gives one edge of an attached chain its own continuity.
const EDGE_ORDER: &str = "surface.tspline.edge_order";
/// The commands that change picked points' weights and read the factors they may take.
const WEIGHT: &str = "surface.tspline.weight";
const WEIGHT_RANGE: &str = "surface.tspline.weight_range";

/// What a view handle stands for: a part of the cage, a flip widget or an attached chain's edge
/// marker, by its index in the net.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    Part(Part),
    Flip(usize),
    Edge(usize),
}

impl Pick {
    fn of(handle: usize) -> Pick {
        if handle >= EDGES {
            Pick::Edge(handle - EDGES)
        } else if handle >= FLIPS {
            Pick::Flip(handle - FLIPS)
        } else if handle >= SQUARES {
            Pick::Part(Part::Square(handle - SQUARES))
        } else if handle >= LINES {
            Pick::Part(Part::Line(handle - LINES))
        } else {
            Pick::Part(Part::Point(handle))
        }
    }
    fn handle(self) -> usize {
        match self {
            Pick::Part(Part::Point(k)) => k,
            Pick::Part(Part::Line(k)) => LINES + k,
            Pick::Part(Part::Square(k)) => SQUARES + k,
            Pick::Flip(k) => FLIPS + k,
            Pick::Edge(k) => EDGES + k,
        }
    }
}

/// A side of the cage's parameter rectangle: `S0` and `S1` are its first and last columns (s
/// constant), `T0` and `T1` its first and last rows (t constant).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    S0,
    S1,
    T0,
    T1,
}

impl Side {
    /// The word the commands take.
    fn word(self) -> &'static str {
        match self {
            Side::S0 => "s0",
            Side::S1 => "s1",
            Side::T0 => "t0",
            Side::T1 => "t1",
        }
    }

    /// The degree across the side, of a cage of degrees `degree` (along s and t): S0 and S1 are
    /// columns (s constant), so the cage leaves them along s; T0 and T1 along t.
    fn degree_across(self, degree: [usize; 2]) -> usize {
        match self {
            Side::S0 | Side::S1 => degree[0],
            Side::T0 | Side::T1 => degree[1],
        }
    }

    /// The side a command's word names, either case.
    fn parse(word: &str) -> Option<Side> {
        match word.trim().to_ascii_lowercase().as_str() {
            "s0" => Some(Side::S0),
            "s1" => Some(Side::S1),
            "t0" => Some(Side::T0),
            "t1" => Some(Side::T1),
            _ => None,
        }
    }
}

/// A side of the sheet as the commands name it: its run's lowest chart and that chart's side
/// (chart 0 and the side itself on a cage of one chart).
pub type SheetSide = (usize, Side);

/// The parameters a command names `side` by: its side's word, and its chart when it is not chart
/// 0, so a cage of one chart sends what it sent before charts.
fn side_params(params: &mut Value, (chart, side): SheetSide) {
    params["side"] = json!(side.word());
    if chart != 0 {
        params["chart"] = json!(chart);
    }
}

/// The edge-pick stage of Attach Side: the side being attached and its continuity level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stage {
    side: SheetSide,
    order: usize,
}

/// A flip widget as the net reply gives it: at the middle of an attached edge with two faces,
/// pointing into the face continued.
#[derive(Clone, Debug)]
struct Flip {
    /// The side whose chain holds the edge, as the commands name it.
    side: SheetSide,
    at: Vec3,
    into: Vec3,
    /// A point on the face not continued: what a click pins.
    other: Vec3,
    pinned: bool,
}

/// An edge of an attached side's chain of edges as the net reply gives it: at its middle, with the
/// continuity the side meets it at and whether that is its own, not the side's.
#[derive(Clone, Debug)]
struct ChainEdge {
    /// The side whose chain holds the edge, as the commands name it.
    side: SheetSide,
    at: Vec3,
    order: usize,
    own: bool,
}

/// A grid square as the editor uses it: its middle in its chart's parameters and its chart (what a
/// split takes), its outline as cage point indices, and the star point in whose rings it lies.
#[derive(Clone, Debug)]
struct Square {
    at: [f64; 2],
    chart: usize,
    outline: Vec<usize>,
    star: Option<usize>,
}

/// The cage as the view draws it, in world coordinates, for one revision of the design.
#[derive(Clone, Debug, Default)]
pub struct Net {
    revision: Option<u64>,
    points: Vec<Vec3>,
    /// The frame points: hidden, never picked or drawn.
    hidden: Vec<bool>,
    lines: Vec<[usize; 2]>,
    squares: Vec<Square>,
    /// The star points: each one's point index and valence (the lines that leave it).
    stars: Vec<(usize, usize)>,
    /// The degrees along s and t: a side the cage is linear across attaches at G0 only.
    degree: [usize; 2],
    /// The points an attached side locks: drawn locked, never picked to move.
    locked: Vec<bool>,
    /// The side of the sheet each line lies on, when it lies on one ([`sides_of_lines`]).
    sides: Vec<Option<SheetSide>>,
    /// The attached sides and their continuity levels.
    attached: Vec<(SheetSide, usize)>,
    /// The attached sides that run along sketch curves: Touch only.
    on_curves: Vec<SheetSide>,
    flips: Vec<Flip>,
    /// The edges of the attached chains of edges, each with its continuity.
    chain_edges: Vec<ChainEdge>,
    /// How a fill or a replacement meets its edges; `None` for any other sheet.
    fill: Option<FillContinuity>,
    /// The bodies a side may attach to, as the net names them (made before the T-spline in the
    /// timeline); `None` while the net cannot be read, when the command alone decides.
    attachable: Option<BTreeSet<String>>,
    /// The sketches whose curves a side may attach to, by id, likewise.
    attachable_sketches: Option<BTreeSet<u64>>,
    /// Each point's weight, as the net gives them.
    weights: Vec<f64>,
    /// Each attached side's continuity band, at Tangent or Curvature.
    bands: Vec<NetBand>,
    /// A fill's layout markers: its corners (squares) and split points (ticks), as built.
    fill_corners: Vec<Vec3>,
    fill_ticks: Vec<Vec3>,
    /// A fill's marks on its rim, each a point and whether it makes a corner (else straight).
    fill_marks: Vec<(Vec3, bool)>,
    /// A fill's rim edges as display polylines: what its markers drag along and a click marks.
    fill_rim: Vec<Vec<Vec3>>,
}

/// How a fill or a replacement meets the edges it was made on, as saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FillContinuity {
    /// Whether it replaced a face, so it may meet its edges as the face did.
    face: bool,
    /// The continuity of every edge without its own; `None` for as the face was.
    order: Option<usize>,
}

/// An attached side's continuity band as the net lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct NetBand {
    side: SheetSide,
    /// A thin band's fraction of the first cell; `None` for Spread.
    fraction: Option<f64>,
    /// A thin band's least and most width as built (mm).
    width: Option<[f64; 2]>,
    /// A thin band's tightest radius as built (mm); `None` where it is flat.
    radius: Option<f64>,
    /// A thin band's inner edge on the sheet, along the side.
    inner: Vec<Vec3>,
}

impl Net {
    fn locked(&self, k: usize) -> bool {
        self.locked.get(k).copied().unwrap_or(false)
    }

    /// How a fill or a replacement meets the edges along `side` (every edge for `None`): their one
    /// continuity, `None` where they differ, and whether they all follow the replaced face.
    fn met(&self, side: Option<SheetSide>) -> (Option<usize>, bool) {
        let along = || self.chain_edges.iter().filter(move |c| side.is_none_or(|s| s == c.side));
        let as_face = self.fill.is_some_and(|f| f.face && f.order.is_none()) && along().all(|c| !c.own);
        let first = along().next().map(|c| c.order);
        (first.filter(|order| !as_face && along().all(|c| c.order == *order)), as_face)
    }
}

/// What the pointer found made after the T-spline while picking a side's chain: a body, or a
/// sketch by its id ([`Edit::later`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Later {
    Body(String),
    Sketch(u64),
}

/// A drag of a weight ring in progress ([`Edit::weighting`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeightDrag {
    /// The point whose ring was grabbed: its ring follows the pointer.
    grabbed: usize,
    /// The factor the drag gives the picked points' weights now, within `range`.
    factor: f64,
    /// The factors the picked weights may take, read when the drag started.
    range: [f64; 2],
    /// Whether `factor` is held at an end of `range`.
    clamped: bool,
}

#[derive(Clone, Debug)]
pub struct Edit {
    pub feature: u64,
    /// The picked cage points, lines and squares, by index.
    pub(crate) picks: Picks,
    /// The saved definition when the editor opened: Cancel puts it back.
    pub original: Value,
    /// The attached sides when the editor opened, as saved (an empty list for none): Cancel puts
    /// them back too.
    pub original_attached: Value,
    /// A fill's or replacement's start when the editor opened, as saved (its continuity and its
    /// shaping; null for any other sheet): Cancel puts it back with the definition.
    pub original_start: Value,
    /// Picking the edges a side attaches to, while it lasts.
    pub stage: Option<Stage>,
    /// While picking edges or curves: the body or sketch made after the T-spline that the last
    /// pick found under the pointer, with where the pointer was, for the hover tip.
    pub later: Option<(Pos2, Later)>,
    /// The flip widget the open menu is for.
    pub menu_flip: Option<usize>,
    /// The chain edge marker the open menu is for.
    pub menu_edge: Option<usize>,
    /// The move of the drag in progress, drawn on the picked points until it is let go.
    pub dragging: Option<Vec3>,
    /// The weight ring drag in progress, drawn on the rings until it is let go.
    pub weighting: Option<WeightDrag>,
    /// Where a press on a locked point was, while its tip shows (the pointer still there).
    pub locked_tip: Option<Pos2>,
    /// A fill's rim marker drag in progress, drawn where it is until it is let go.
    pub(crate) rim_drag: Option<RimDrag>,
    /// The fill's rim marker under the pointer: what a right-click opens the menu of.
    pub(crate) mark_hover: Option<Marker>,
    /// The fill's rim marker the open menu is for.
    pub(crate) menu_mark: Option<Marker>,
    /// The point of the fill's rim under the pointer, off its markers.
    pub(crate) rim_hover: Option<Vec3>,
    /// The point of the fill's rim the open menu was opened on.
    pub(crate) menu_rim: Option<Vec3>,
    /// Which opening of the editor this is: the triad's id carries it, so a gesture a closed
    /// editor left behind never resumes in a later one.
    pub opening: u64,
    pub net: Net,
}

/// The editor's openings so far.
static OPENINGS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn edit(d: &Dialog) -> Option<&Edit> {
    match &d.kind {
        Kind::TsplineEdit(e) => Some(e),
        _ => None,
    }
}

fn edit_mut(app: &mut SolveApp) -> Option<&mut Edit> {
    match app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::TsplineEdit(e)) => Some(e),
        _ => None,
    }
}

/// Whether feature `id` is still a T-spline Surface of the design.
pub(crate) fn exists(app: &SolveApp, id: u64) -> bool {
    app.session.doc.feature(id).is_some_and(|f| matches!(f.kind, FeatureKind::SurfaceTspline { .. }))
}

/// Feature `id` as saved, as JSON: its definition and its attached sides are read from it.
fn saved(app: &SolveApp, id: u64) -> Option<Value> {
    let f = app.session.doc.feature(id)?;
    matches!(f.kind, FeatureKind::SurfaceTspline { .. }).then(|| serde_json::to_value(&f.kind).ok()).flatten()
}

/// The attached sides a saved feature holds, as saved: an empty list for none.
fn attached_of(saved: &Value) -> Value {
    saved.get("attached").filter(|a| a.is_array()).cloned().unwrap_or_else(|| json!([]))
}

/// Open the editor on T-spline Surface `feature`.
pub fn open(app: &mut SolveApp, feature: u64) {
    let Some(kind) = saved(app, feature) else { return };
    let original = kind.get("definition").cloned().unwrap_or(Value::Null);
    let original_attached = attached_of(&kind);
    let original_start = kind.get("start").cloned().unwrap_or(Value::Null);
    let opening = OPENINGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut e = Edit {
        feature,
        picks: Picks::default(),
        original,
        original_attached,
        original_start,
        stage: None,
        later: None,
        menu_flip: None,
        menu_edge: None,
        dragging: None,
        weighting: None,
        locked_tip: None,
        rim_drag: None,
        mark_hover: None,
        menu_mark: None,
        rim_hover: None,
        menu_rim: None,
        opening,
        net: Net::default(),
    };
    refresh(app, &mut e);
    app.dialog = Some(Dialog::new(Kind::TsplineEdit(Box::new(e)), Vec::new()));
}

/// `[x, y, z]` as a point.
fn xyz(v: &Value) -> Option<Vec3> {
    match v.as_array()?.as_slice() {
        [x, y, z] => Some(Vec3::new(x.as_f64()?, y.as_f64()?, z.as_f64()?)),
        _ => None,
    }
}

/// A continuity level as the net reply gives it: its word (`g0` ... `g2`) or its number.
fn level_of(v: &Value) -> Option<usize> {
    v.as_str().and_then(continuity::parse).or_else(|| v.as_u64().and_then(|n| usize::try_from(n).ok()))
}

/// A side of the sheet as the net reply names it: `chart` (0 when left out) and `side`.
fn sheet_side_of(v: &Value) -> Option<SheetSide> {
    let chart = match v.get("chart") {
        None | Some(Value::Null) => 0,
        Some(c) => usize::try_from(c.as_u64()?).ok()?,
    };
    Some((chart, Side::parse(v.get("side")?.as_str()?)?))
}

/// Read the cage again when the design changed; a cage of another size drops the picks it held.
fn refresh(app: &SolveApp, e: &mut Edit) {
    let revision = app.session.revision;
    if e.net.revision == Some(revision) {
        return;
    }
    let Ok(n) = solidcraft_engine::cmd::tspline_net(&app.session, e.feature) else {
        e.net = Net { revision: Some(revision), ..Net::default() };
        e.picks = Picks::default();
        return;
    };
    // What attaching adds to the reply is read as the command gives it: the locked points, the
    // attached sides and the flip widgets.
    let reply = serde_json::to_value(&n).unwrap_or(Value::Null);
    let list = |key: &str| reply.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    let locked: Vec<bool> = list("locked").iter().map(|b| b.as_bool().unwrap_or(false)).collect();
    let attached: Vec<(SheetSide, usize)> =
        list("attached").iter().filter_map(|a| Some((sheet_side_of(a)?, a.get("order").and_then(level_of).unwrap_or(0)))).collect();
    let on_curves: Vec<SheetSide> =
        list("attached").iter().filter(|a| a.get("to").and_then(Value::as_str) == Some("curves")).filter_map(sheet_side_of).collect();
    let flips: Vec<Flip> = list("flips")
        .iter()
        .filter_map(|f| {
            Some(Flip {
                side: sheet_side_of(f)?,
                at: xyz(f.get("at")?)?,
                into: xyz(f.get("into")?)?,
                other: xyz(f.get("faces")?.get(1)?)?,
                pinned: f.get("pinned").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect();
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let chain_edges: Vec<ChainEdge> = n
        .chain_edges
        .iter()
        .filter_map(|q| {
            let side = (q.chart, Side::parse(&q.side)?);
            Some(ChainEdge { side, at: v(q.at), order: continuity::parse(&q.order)?, own: q.own })
        })
        .collect();
    let mut hidden = vec![false; n.points.len()];
    for k in n.frame {
        if let Some(h) = hidden.get_mut(k) {
            *h = true;
        }
    }
    let squares: Vec<Square> = n.squares.into_iter().map(|q| Square { at: q.at, chart: q.chart, outline: q.outline, star: q.star }).collect();
    let stars: Vec<(usize, usize)> = n.stars.into_iter().map(|q| (q.point, q.valence)).collect();
    // The kernel's sheet sides, each with the side of the sheet it lies on and its cage points in
    // order along it.
    let sheet_sides: Vec<(Option<SheetSide>, Vec<usize>)> = n.sides.into_iter().map(|q| (run_of(q.run.as_ref()), q.points)).collect();
    let sides = sides_of_lines(&n.lines, &sheet_sides);
    let net = Net {
        revision: Some(revision),
        points: n.points.into_iter().map(v).collect(),
        hidden,
        lines: n.lines,
        squares,
        stars,
        degree: n.degree,
        locked,
        sides,
        attached,
        on_curves,
        flips,
        chain_edges,
        fill: n.fill_continuity.as_ref().map(|c| FillContinuity { face: c.of == "face", order: continuity::parse(&c.order) }),
        attachable: Some(n.attachable.into_iter().collect()),
        attachable_sketches: Some(n.attachable_sketches.into_iter().collect()),
        weights: n.weights,
        bands: n
            .bands
            .iter()
            .filter_map(|b| {
                Some(NetBand {
                    side: (b.chart, Side::parse(&b.side)?),
                    fraction: b.fraction,
                    width: b.width_mm,
                    radius: b.radius_mm,
                    inner: b.inner.iter().map(|p| v(*p)).collect(),
                })
            })
            .collect(),
        fill_corners: n.fill_layout.as_ref().map(|l| l.corners.iter().map(|p| v(*p)).collect()).unwrap_or_default(),
        fill_ticks: n.fill_layout.as_ref().map(|l| l.split_points.iter().map(|p| v(*p)).collect()).unwrap_or_default(),
        fill_marks: n.fill_marks.iter().map(|m| (v(m.at), m.class == "corner")).collect(),
        fill_rim: n.fill_rim.iter().map(|line| line.iter().map(|p| v(*p)).collect()).collect(),
    };
    if net.points.len() != e.net.points.len() || net.lines.len() != e.net.lines.len() || net.squares.len() != e.net.squares.len() {
        e.picks = Picks::default();
        e.weighting = None;
    }
    if e.menu_flip.is_some_and(|k| k >= net.flips.len()) {
        e.menu_flip = None;
    }
    if e.menu_edge.is_some_and(|k| k >= net.chain_edges.len()) {
        e.menu_edge = None;
    }
    e.net = net;
}

/// The side of the sheet a net side's `run` names, as the commands name it.
fn run_of(run: Option<&solidcraft_engine::schema::surface_tspline::TsplineSheetSide>) -> Option<SheetSide> {
    let run = run?;
    Some((run.chart, Side::parse(&run.side)?))
}

/// The side of the sheet each cage line lies on, `None` for a line on no side of the sheet, from
/// the chart sides the net lists (`sides`: each one's side of the sheet, its run, and its cage
/// points in order along it, as the kernel gives them): a line between two points next to each
/// other along a chart side lies on that side's run. Chart sides of one run name one side of the
/// sheet; a chart side with no run (a loop round a ring, not attached yet) names none. On a cage
/// of one chart each side is its own run, `(0, side)`.
fn sides_of_lines(lines: &[[usize; 2]], sides: &[(Option<SheetSide>, Vec<usize>)]) -> Vec<Option<SheetSide>> {
    let key = |a: usize, b: usize| if a < b { (a, b) } else { (b, a) };
    let mut on: HashMap<(usize, usize), SheetSide> = HashMap::new();
    for (run, points) in sides {
        let Some(run) = run else { continue };
        for w in points.windows(2) {
            if let [a, b] = w {
                on.insert(key(*a, *b), *run);
            }
        }
    }
    lines.iter().map(|[a, b]| on.get(&key(*a, *b)).copied()).collect()
}

/// The one-chart reading of the sides from the numbering, kept to show that [`sides_of_lines`] names
/// the same sides on a cage of one chart. The side each cage line lies on, `None` for a line inside
/// the cage. It is read from the net alone. A line on the cage's outline borders one square, a line inside it two; the outline is
/// one loop. The control points are numbered row by row from the first row (t's), each row from
/// its first column (s's), so the outline's lowest point is the corner of `s0` and `t0`, its
/// highest the corner of `s1` and `t1`, and each of the first and last rows' points follows the
/// one before it in the numbering. Walking the outline from the first corner along `t0` (to the
/// next number) gives the corners where those runs end, and the four sides between them. An
/// outline that is not one loop with four sides gives no sides.
#[cfg(test)]
fn line_sides(lines: &[[usize; 2]], squares: &[Square]) -> Vec<Option<Side>> {
    let none = vec![None; lines.len()];
    let key = |a: usize, b: usize| if a < b { (a, b) } else { (b, a) };
    // How many squares border each line.
    let mut borders: HashMap<(usize, usize), usize> = HashMap::new();
    for q in squares {
        let n = q.outline.len();
        for (i, a) in q.outline.iter().enumerate() {
            if let Some(b) = q.outline.get((i + 1) % n.max(1)) {
                *borders.entry(key(*a, *b)).or_default() += 1;
            }
        }
    }
    // The outline: each of its points with its two neighbours along it, and the line to each.
    let mut along: std::collections::BTreeMap<usize, Vec<(usize, usize)>> = std::collections::BTreeMap::new();
    for (k, [a, b]) in lines.iter().enumerate() {
        if borders.get(&key(*a, *b)) == Some(&1) {
            along.entry(*a).or_default().push((*b, k));
            along.entry(*b).or_default().push((*a, k));
        }
    }
    if along.len() < 4 || along.values().any(|v| v.len() != 2) {
        return none;
    }
    let Some((&start, first)) = along.iter().next() else { return none };
    let Some(&(mut to, mut line)) = first.iter().find(|(v, _)| *v == start + 1) else { return none };
    // The loop from the first corner: each point, with the line to the next.
    let mut walk: Vec<(usize, usize)> = Vec::with_capacity(along.len());
    let mut at = start;
    loop {
        walk.push((at, line));
        let prev = at;
        at = to;
        if at == start || walk.len() > along.len() {
            break;
        }
        let Some(&(next, l)) = along.get(&at).and_then(|v| v.iter().find(|(n, _)| *n != prev)) else { return none };
        to = next;
        line = l;
    }
    let m = walk.len();
    if at != start || m != along.len() {
        return none;
    }
    let point = |i: usize| walk.get(i).map_or(usize::MAX, |w| w.0);
    // The first corner's row runs on one number at a time to the corner of `s1` and `t0`.
    let Some(c10) = (1..m).find(|&i| point(i) != point(i - 1).wrapping_add(1)).map(|i| i - 1) else { return none };
    // The highest point is the corner of `s1` and `t1`; the last row runs back one at a time.
    let Some(c11) = (0..m).max_by_key(|&i| point(i)) else { return none };
    let c01 = (c11 + 1..m).find(|&i| point(i).wrapping_add(1) != point(i - 1)).map_or(m - 1, |i| i - 1);
    if !(0 < c10 && c10 < c11 && c11 < c01 && c01 < m) {
        return none;
    }
    let mut out = none;
    for (i, (_, l)) in walk.iter().enumerate() {
        let side = if i < c10 {
            Side::T0
        } else if i < c11 {
            Side::S1
        } else if i < c01 {
            Side::T1
        } else {
            Side::S0
        };
        if let Some(slot) = out.get_mut(*l) {
            *slot = Some(side);
        }
    }
    out
}

/// The star point the picks are at: the one in whose rings a picked square lies, else a picked
/// point that is a star point.
fn picked_star(e: &Edit) -> Option<usize> {
    e.picks
        .squares
        .iter()
        .filter_map(|k| e.net.squares.get(*k))
        .find_map(|q| q.star)
        .or_else(|| e.picks.points.iter().copied().find(|k| e.net.stars.iter().any(|(p, _)| p == k)))
}

/// A square as a split or merge names it: chart 0's as a plain `[s, t]`, as before charts; another
/// chart's as `{chart, at}`.
fn square_value(q: &Square) -> Value {
    if q.chart == 0 { json!(q.at) } else { json!({"chart": q.chart, "at": q.at}) }
}

/// A square of star point `star`'s rings, as a split or merge names it: a picked one, else the
/// first the net lists.
fn star_square(e: &Edit, star: usize) -> Option<Value> {
    let at_star = |q: &&Square| q.star == Some(star);
    let picked = e.picks.squares.iter().filter_map(|k| e.net.squares.get(*k)).find(at_star);
    picked.or_else(|| e.net.squares.iter().find(at_star)).map(square_value)
}

/// The side of the sheet every picked line lies on, when they all lie on one.
fn picked_side(e: &Edit) -> Option<SheetSide> {
    let mut sides = e.picks.lines.iter().map(|k| e.net.sides.get(*k).copied().flatten());
    let first = sides.next()??;
    sides.all(|s| s == Some(first)).then_some(first)
}

/// The editor is open on a feature that is still there, on its cage (not picking edges).
pub(crate) fn active(app: &SolveApp) -> bool {
    app.applying.is_none() && app.dialog.as_ref().and_then(edit).is_some_and(|e| e.stage.is_none() && exists(app, e.feature))
}

/// What the view hits at `pos` while the editor picks edges or curves: without the sheet itself (a
/// side never attaches to the sheet's own edges) and without the bodies and sketches the net does
/// not call attachable (made after the T-spline in the timeline). When the first body or sketch
/// curve under the pointer is such a one, it is kept for the hover tip ([`Edit::later`]). Other
/// hits, and every hit at other times, as they are.
pub(crate) fn past_own_sheet(app: &mut SolveApp, pos: Pos2, hits: Vec<Hit>) -> Vec<Hit> {
    let Some(e) = app.dialog.as_ref().and_then(edit).filter(|e| e.stage.is_some()) else { return hits };
    let own = app.session.feature_bodies(&[e.feature], None);
    let attachable = e.net.attachable.clone();
    let sketches = e.net.attachable_sketches.clone();
    let body_of = |h: &Hit| match h {
        Hit::Edge { body, .. } | Hit::Face { body, .. } | Hit::Vertex { body, .. } => Some(body.clone()),
        _ => None,
    };
    let sketch_of = |h: &Hit| match h {
        Hit::SketchCurve { sketch, .. } => Some(*sketch),
        _ => None,
    };
    let refused = |b: &String| attachable.as_ref().is_some_and(|a| !a.contains(b));
    let refused_sketch = |k: u64| sketches.as_ref().is_some_and(|a| !a.contains(&k));
    let later = hits
        .iter()
        .find_map(|h| match (body_of(h), sketch_of(h)) {
            (Some(b), _) if !own.contains(&b) => Some(Later::Body(b)),
            (_, Some(k)) => Some(Later::Sketch(k)),
            _ => None,
        })
        .filter(|l| match l {
            Later::Body(b) => refused(b),
            Later::Sketch(k) => refused_sketch(*k),
        });
    let kept: Vec<Hit> = hits
        .into_iter()
        .filter(|h| body_of(h).is_none_or(|b| !own.contains(&b) && !refused(&b)) && sketch_of(h).is_none_or(|k| !refused_sketch(k)))
        .collect();
    if let Some(e) = edit_mut(app) {
        e.later = later.map(|l| (pos, l));
    }
    kept
}

/// The hover tip over a body or a sketch curve made after the T-spline while picking edges or
/// curves ([`Edit::later`]): why it is not picked, and the tip to move the T-spline after it.
fn later_tip(app: &SolveApp, ui: &egui::Ui, painter: &egui::Painter, e: &Edit) {
    let Some((at, later)) = e.later.as_ref().filter(|_| e.stage.is_some()) else { return };
    // Hover picking keeps `later` for the pointer's latest position, so the tip shows while the
    // pointer is still exactly where that body was found (and not after it left the view).
    let here = ui.input(|i| i.pointer.hover_pos()) == Some(*at);
    if !here || ui.input(|i| i.pointer.any_down()) {
        return;
    }
    let feature = app.session.doc.feature(e.feature).map(|f| f.name.clone()).unwrap_or_default();
    let tip = match later {
        Later::Body(body) => match solidcraft_engine::cmd::tspline_made_after(&app.session, e.feature, body) {
            Some(maker) => tr!(app, "ui.tspline.later_body", body = body, feature = &feature, maker = &maker).to_string(),
            None => tr!(app, "ui.tspline.not_before_body", body = body, feature = &feature).to_string(),
        },
        Later::Sketch(id) => {
            let sketch = app.session.doc.feature(*id).map(|f| f.name.clone()).unwrap_or_default();
            match solidcraft_engine::cmd::tspline_feature_after(&app.session, e.feature, *id) {
                Some(_) => tr!(app, "ui.tspline.later_sketch", sketch = &sketch, feature = &feature).to_string(),
                None => tr!(app, "ui.tspline.not_before_sketch", sketch = &sketch, feature = &feature).to_string(),
            }
        }
    };
    let id = egui::Id::unique(("tspline_later_tip", e.opening));
    let shown = egui::Tooltip::always_open(ui.ctx().clone(), painter.layer_id(), id, egui::PopupAnchor::Pointer);
    if let Some(shown) = crate::ui_kit::Container::show_tooltip(id, shown, |ui| ui.label(tip)) {
        crate::scenario::publish_rect("tspline:later_tip", shown.response.rect);
    }
}

/// The T-spline Surface editor's cage.
struct Tspline;

impl CageEditor for Tspline {
    const HANDLES: &'static str = "tspline";

    fn cage<R>(app: &SolveApp, with: impl FnOnce(&Cage) -> R) -> Option<R> {
        let e = app.dialog.as_ref().and_then(edit)?;
        let net = &e.net;
        let squares: Vec<&[usize]> = net.squares.iter().map(|q| q.outline.as_slice()).collect();
        Some(with(&Cage {
            points: &net.points,
            shown: &|k| !net.hidden.get(k).copied().unwrap_or(true),
            locked: &|k| net.locked(k),
            pick_locked: false,
            behind: &|_, _| false,
            pickable: Kinds::ALL,
            closed: false,
            lines: &net.lines,
            squares: &squares,
            preview: e.dragging.unwrap_or(Vec3::ZERO),
        }))
    }

    fn picks(app: &SolveApp) -> Picks {
        app.dialog.as_ref().and_then(edit).map(|e| e.picks.clone()).unwrap_or_default()
    }

    fn set_picks(app: &mut SolveApp, picks: Picks) {
        if let Some(e) = edit_mut(app) {
            e.picks = picks;
        }
    }

    fn hovered(app: &SolveApp) -> Option<Part> {
        match hovered(app) {
            Some(Pick::Part(part)) => Some(part),
            _ => None,
        }
    }

    /// Arrows only. None while the editor picks edges, and while a weight ring is dragged.
    fn triad(app: &SolveApp, middle: Vec3) -> Option<crate::gizmo::Triad> {
        let e = app.dialog.as_ref().and_then(edit)?;
        let free = app.applying.is_none() && e.stage.is_none() && e.weighting.is_none();
        free.then(|| crate::gizmo::Triad::world(middle, true, false))
    }

    /// Its opening's own ([`Edit::opening`]).
    fn triad_id(app: &SolveApp, _ui: &egui::Ui) -> egui::Id {
        egui::Id::unique("sc_tspline_triad").with(app.dialog.as_ref().and_then(edit).map_or(0, |e| e.opening))
    }

    fn moved(app: &mut SolveApp, grab: Grab) {
        let Some(e) = edit_mut(app) else { return };
        if let crate::gizmo::Change::Translate(by) = grab.drag.change {
            e.dragging = Some(by);
        }
        if !grab.drag.done {
            return;
        }
        let by = e.dragging.take().unwrap_or(Vec3::ZERO);
        if by == Vec3::ZERO {
            return;
        }
        let points: Vec<[f64; 3]> = grab.points.iter().filter_map(|k| e.net.points.get(*k)).map(|p| [p.x, p.y, p.z]).collect();
        let params = json!({"feature": e.feature, "points": points, "by": [by.x, by.y, by.z]});
        beside(app, |app| {
            run(app, "surface.tspline.move_points", params);
        });
    }

    fn menu() -> Option<crate::context_menu::Target> {
        Some(crate::context_menu::Target::TsplineCage)
    }
}

/// Do what a drag that ends asks for, as from no dialog; the editor stays open whatever it does.
fn beside(app: &mut SolveApp, change: impl FnOnce(&mut SolveApp)) {
    let editor = app.dialog.take();
    change(app);
    app.dialog = editor;
}

fn screen(proj: &Proj, p: Vec3) -> Option<Pos2> {
    proj.to_screen(p).filter(|s| s.is_finite())
}

/// A flip widget on screen: its foot at the edge and its tip, a fixed length along the way into
/// the face continued as the view shows it (its foot alone when that way points at the eye).
fn flip_arrow(proj: &Proj, f: &Flip) -> Option<(Pos2, Pos2)> {
    let foot = screen(proj, f.at)?;
    // The arrow's tip FLIP_LENGTH pixels from its foot towards the face continued, on the screen.
    let tip = screen(proj, f.at + f.into).map_or(foot, |at| {
        let tip = cad_geom::vec_geom::point_toward(
            cad_values::Vec2::new(f64::from(foot.x), f64::from(foot.y)),
            cad_values::Vec2::new(f64::from(at.x), f64::from(at.y)),
            f64::from(FLIP_LENGTH),
        );
        egui::pos2(tip.x as f32, tip.y as f32)
    });
    Some((foot, tip))
}

/// The view handle of what is under `pos`: a flip widget first, then an edge marker, then a part of
/// the cage.
pub(crate) fn hit(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<usize> {
    let e = app.dialog.as_ref().and_then(edit)?;
    if !proj.rect.contains(pos) || crate::shell::covered(app, pos) {
        return None;
    }
    let net = &e.net;
    let flips = net.flips.iter().enumerate().filter_map(|(k, f)| flip_arrow(proj, f).map(|(_, tip)| (Pick::Flip(k).handle(), tip)));
    if let Some((h, _)) = crate::selection::nearest_glyph(flips, pos, POINT_REACH) {
        return Some(h);
    }
    let edges = marked_edges(net).filter_map(|(k, c)| screen(proj, c.at).map(|s| (Pick::Edge(k).handle(), s)));
    if let Some((h, _)) = crate::selection::nearest_glyph(edges, pos, POINT_REACH) {
        return Some(h);
    }
    cage_edit::hit::<Tspline>(app, proj, pos).map(|part| Pick::Part(part).handle())
}

/// The view handles of the cage points a box takes.
pub(crate) fn boxed(app: &SolveApp, proj: &Proj, region: &crate::selection::BoxSel) -> Vec<usize> {
    cage_edit::boxed::<Tspline>(app, proj, region).into_iter().map(|part| Pick::Part(part).handle()).collect()
}

/// Pick the cage handles `handles`: replace the picks, add them, or toggle each one. A flip
/// widget is not picked: a click on it turns it to the other face ([`flip`]). An edge marker is not
/// picked either, and a click on it keeps the picks: its menu is its own.
pub(crate) fn apply_picks(app: &mut SolveApp, handles: impl Iterator<Item = usize>, add: bool, toggle: bool) {
    let picked: Vec<Pick> = handles.map(Pick::of).collect();
    if let Some(k) = picked.iter().find_map(|p| if let Pick::Flip(k) = p { Some(*k) } else { None }) {
        flip(app, k, false);
        return;
    }
    if picked.iter().any(|p| matches!(p, Pick::Edge(_))) {
        return;
    }
    let parts = picked.into_iter().filter_map(|p| if let Pick::Part(part) = p { Some(part) } else { None });
    cage_edit::pick::<Tspline>(app, parts, add, toggle);
}

/// The triad on the picks.
pub(crate) fn triad(app: &SolveApp) -> Option<crate::gizmo::Triad> {
    cage_edit::triad::<Tspline>(app)
}

/// The hovered cage handle, if the view's hover is one.
fn hovered(app: &SolveApp) -> Option<Pick> {
    match &app.viewport.hover {
        Some(Hit::TsplineMarker { handle }) => Some(Pick::of(*handle)),
        _ => None,
    }
}

/// Draw the cage, the editor's own marks round it and the triad, and run what a drag that ends asks
/// for. The editor is `app.dialog`.
pub(crate) fn canvas(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj) {
    let Some(mut d) = app.dialog.take() else { return };
    if let Kind::TsplineEdit(e) = &mut d.kind {
        refresh(app, e);
    }
    app.dialog = Some(d);
    cage_edit::draw::<Tspline>(app, painter, proj);
    star_rings(app, painter, proj);
    let shown_triad = triad(app);
    let Some(mut d) = app.dialog.take() else { return };
    let marked = marks(app, ui, painter, proj, &mut d, shown_triad.as_ref());
    app.dialog = Some(d);
    cage_edit::drag::<Tspline>(app, ui, painter, proj);
    if let Some(params) = marked {
        run_mark(app, params);
    }
}

/// A ring round each star point, in the point's own colour.
fn star_rings(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let Some(e) = app.dialog.as_ref().and_then(edit) else { return };
    let dots = cage_edit::dots::<Tspline>(app, proj, e.net.stars.iter().map(|(k, _)| *k));
    for (n, (dot, (k, _))) in dots.into_iter().zip(&e.net.stars).enumerate() {
        let Some(dot) = dot.filter(|_| !e.net.hidden.get(*k).copied().unwrap_or(true)) else { continue };
        painter.circle_stroke(dot.at, dot.radius + 3.0, Stroke::new(1.5, dot.fill));
        crate::scenario::publish_handle(&format!("tspline:star:{n}"), dot.at);
    }
}

/// Draw and drag the T-spline's own marks: the star points' tip, the flip widgets, the chain edges'
/// markers, the bands, a fill's rim markers and the weight rings. Gives the mark command's
/// parameters when a rim marker is let go.
fn marks(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    shown_triad: Option<&crate::gizmo::Triad>,
) -> Option<Value> {
    let hover = hovered(app);
    let Kind::TsplineEdit(e) = &mut d.kind else { return None };
    let t = Tokens::get();
    // A hovered star point names its lines, at the pointer, while nothing is held down.
    if let Some(Pick::Part(Part::Point(k))) = hover
        && let Some(&(_, valence)) = e.net.stars.iter().find(|(p, _)| *p == k)
        && !ui.input(|i| i.pointer.any_down())
    {
        let tip = tr!(app, "ui.tspline.star_point", count = &valence.to_string()).to_string();
        let id = egui::Id::unique(("tspline_star_tip", k));
        let shown = egui::Tooltip::always_open(ui.ctx().clone(), painter.layer_id(), id, egui::PopupAnchor::Pointer);
        if let Some(shown) = crate::ui_kit::Container::show_tooltip(id, shown, |ui| ui.label(tip)) {
            crate::scenario::publish_rect("tspline:star_tip", shown.response.rect);
        }
    }
    // The flip widgets: an arrow from the edge into the face continued, its tip the spot a click
    // takes, filled when the face is pinned.
    for (k, f) in e.net.flips.iter().enumerate() {
        let Some((foot, tip)) = flip_arrow(proj, f) else { continue };
        let lit = hover == Some(Pick::Flip(k));
        let stroke = if lit { Stroke::new(2.5, t.hover_edge) } else { Stroke::new(1.5, t.body_edge) };
        if tip != foot {
            painter.arrow(foot, tip - foot, stroke);
        }
        let fill = if f.pinned { t.sel_vertex } else { t.viewport_top };
        painter.circle(tip, if lit { 5.0 } else { 4.0 }, fill, stroke);
        crate::scenario::publish_handle(&format!("tspline:flip:{k}"), tip);
    }
    chain_edge_marks(app, ui, painter, proj, e, hover);
    band_strips(app, ui, painter, proj, e);
    let (marked, escaped) = rim_marks(app, ui, painter, proj, e, shown_triad);
    if escaped {
        app.esc_handled = true;
    }
    later_tip(app, ui, painter, e);
    weight_rings(app, ui, painter, proj, d, shown_triad);
    marked
}

/// A fill's rim markers (`tspline_rim`): its marks, and its layout's corners and turns as built.
fn fill_markers(proj: &Proj, e: &Edit) -> Vec<Marker> {
    tspline_rim::markers(proj, &e.net.fill_marks, &e.net.fill_corners, &[], &e.net.fill_ticks)
}

/// Whether screen point `p` is free of the triad and the weight rings, which come first.
fn under_marks(e: &Edit, proj: &Proj, shown_triad: Option<&crate::gizmo::Triad>, p: Pos2) -> bool {
    !shown_triad.is_some_and(|t| crate::gizmo::contains_pointer(proj, t, p)) && ring_under(e, proj, p).is_none()
}

/// A fill's rim markers in the cage editor, over the rim: its marks filled, its layout's corners
/// and turns hollow. A mark or a turn drags along the rim; let go, it is moved there (a turn
/// becomes a mark) with `surface.tspline.mark`'s `to`, one Undo step, and a refusal leaves it where
/// it was. A hovered marker says what it does; the rim point under the pointer is kept for the
/// cage's menu ([`mark_here`]). Gives the mark command's parameters for a release, and whether
/// Escape dropped a drag.
fn rim_marks(
    app: &SolveApp,
    ui: &egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    e: &mut Edit,
    shown_triad: Option<&crate::gizmo::Triad>,
) -> (Option<Value>, bool) {
    if app.applying.is_some() || e.stage.is_some() {
        e.rim_drag = None;
        e.mark_hover = None;
        e.rim_hover = None;
        return (None, false);
    }
    let markers = fill_markers(proj, e);
    let (pointer, press) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_down().then(|| i.pointer.press_origin()).flatten()));
    let hovered = match e.rim_drag {
        None => press.or(pointer).filter(|p| under_marks(e, proj, shown_triad, *p)).and_then(|p| tspline_rim::under(proj, &markers, p)),
        Some(_) => None,
    };
    let id = egui::Id::unique("sc_tspline_rim_drag").with(e.opening);
    let (drag, moved, escaped) = tspline_rim::drag(ui, proj, id, &markers, &e.net.fill_rim, e.rim_drag, hovered);
    let idle = drag.is_none() && !ui.input(|i| i.pointer.any_down());
    e.rim_hover = pointer
        .filter(|p| drag.is_none() && hovered.is_none() && under_marks(e, proj, shown_triad, *p))
        .and_then(|p| tspline_rim::nearest_on_rim(proj, &e.net.fill_rim, p))
        .and_then(|(at, off)| (off <= tspline_rim::RIM_REACH).then_some(at));
    tspline_rim::draw(painter, proj, &markers, hovered, drag.as_ref(), "tspline:fill_");
    if let Some(m) = hovered.and_then(|n| markers.get(n)).filter(|_| idle && e.locked_tip.is_none()) {
        tspline_rim::show_tip(ui, painter, egui::Id::unique("sc_tspline_fill_mark_tip"), "tspline:fill_mark_tip", tspline_rim::tip_words(app, *m));
    }
    e.rim_drag = drag;
    e.mark_hover = hovered.and_then(|n| markers.get(n).copied());
    let params = moved.map(|g| {
        let to = [g.to.x, g.to.y, g.to.z];
        match g.from.origin {
            tspline_rim::Origin::Mark { corner } => {
                let at = g.from.at;
                json!({"feature": e.feature, "at": [at.x, at.y, at.z], "to": to, "as": if corner { "corner" } else { "straight" }})
            }
            // A turn the layout chose, let go elsewhere: a corner mark there.
            _ => json!({"feature": e.feature, "at": to, "as": "corner"}),
        }
    });
    (params, escaped)
}

/// Run a change of a fill's marks (`surface.tspline.mark`). It lays the fill out again from its rim,
/// so where points of it had been moved the status line says they are back at their start, and that
/// Undo brings them back. A refusal goes there too.
fn run_mark(app: &mut SolveApp, params: Value) {
    let shaped = |app: &SolveApp| {
        let feature = app.dialog.as_ref().and_then(edit).and_then(|e| app.session.doc.feature(e.feature));
        feature.is_some_and(|f| matches!(&f.kind, FeatureKind::SurfaceTspline { start: Some(start), .. } if is_shaped(start)))
    };
    let was = shaped(app);
    if run(app, MARK, params) && was && !shaped(app) {
        app.set_status(tr!(app, "ui.tspline.rim_marks_reset"), false);
    }
}

/// Mark Corner Here, in the cage's menu on a fill's rim: a corner mark where the right-click was
/// (where the rim runs on smoothly, the grid turns there). A plain click on the rim only picks, as
/// anywhere on the cage: a mark lays the fill out again.
pub(crate) fn mark_here(app: &mut SolveApp) {
    let Some(e) = edit_mut(app) else { return };
    let Some(at) = e.menu_rim.take() else { return };
    let params = json!({"feature": e.feature, "at": [at.x, at.y, at.z], "as": "corner"});
    run_mark(app, params);
}

/// A right-click on a fill's rim marker in the cage editor: the marker's menu (Corner, Straight,
/// Remove). False elsewhere.
fn open_mark_menu(app: &mut SolveApp, at: Pos2) -> bool {
    let Some(e) = edit_mut(app) else { return false };
    let Some(m) = e.mark_hover else { return false };
    e.menu_mark = Some(m);
    e.menu_flip = None;
    e.menu_edge = None;
    crate::context_menu::open_for(app, at, crate::context_menu::Target::TsplineRimMark);
    true
}

/// The marker menu's row in the cage editor: `surface.tspline.mark` at the marker, `as` the row's
/// word (a layout's turn or corner becomes a mark; a rim corner's Corner is what it is already).
pub(crate) fn set_mark(app: &mut SolveApp, m: Marker, word: &str) {
    let Some(e) = edit_mut(app) else { return };
    e.menu_mark = None;
    let feature = e.feature;
    if word == "corner" && matches!(m.origin, tspline_rim::Origin::Corner { .. }) {
        return;
    }
    run_mark(app, json!({"feature": feature, "at": [m.at.x, m.at.y, m.at.z], "as": word}));
}

/// The attached chains' edge markers: a small diamond at each edge's middle, filled where the edge
/// has its own continuity (not its side's), with that continuity written beside it; hovered, it
/// says the edge's continuity and that a right-click changes it.
fn chain_edge_marks(app: &SolveApp, ui: &egui::Ui, painter: &egui::Painter, proj: &Proj, e: &Edit, hover: Option<Pick>) {
    let t = Tokens::get();
    for (k, c) in marked_edges(&e.net) {
        let Some(at) = screen(proj, c.at) else { continue };
        let lit = hover == Some(Pick::Edge(k)) || e.menu_edge == Some(k);
        let r = if lit { EDGE_MARK + 1.5 } else { EDGE_MARK };
        let diamond = vec![at + egui::vec2(0.0, -r), at + egui::vec2(r, 0.0), at + egui::vec2(0.0, r), at + egui::vec2(-r, 0.0)];
        let stroke = if lit { Stroke::new(2.0, t.hover_edge) } else { Stroke::new(1.5, t.surface_accent) };
        let fill = if c.own { t.surface_accent } else { t.viewport_top };
        painter.add(Shape::convex_polygon(diamond, fill, stroke));
        crate::scenario::publish_handle(&format!("tspline:edge:{k}"), at);
        if c.own {
            // The continuity's control label, as the menu names it.
            painter.text(
                at + egui::vec2(r + 4.0, 0.0),
                egui::Align2::LEFT_CENTER,
                app.tr_label(continuity::label(c.order)),
                egui::FontId::proportional(t.font_label),
                t.text,
            );
        }
    }
    // One tip at a time: a locked point's, where a press on one is saying why, wins.
    if let Some(Pick::Edge(k)) = hover
        && let Some(c) = e.net.chain_edges.get(k)
        && e.locked_tip.is_none()
        && !ui.input(|i| i.pointer.any_down())
    {
        let tip = tr!(app, "ui.tspline.edge_tip", order = app.tr_label(continuity::label(c.order))).to_string();
        pointer_tip(ui, painter, egui::Id::unique(("tspline_edge_tip", k)), "tspline:edge_tip", tip);
    }
}

/// The chain edges that have a marker, each with its index in the net: those of chains of two
/// edges or more. On a chain of one edge, Edge Continuity would only repeat the side's Continuity
/// (and its marker would cover the side's middle point).
fn marked_edges(net: &Net) -> impl Iterator<Item = (usize, &ChainEdge)> {
    net.chain_edges.iter().enumerate().filter(move |(_, c)| net.chain_edges.iter().filter(|d| d.side == c.side).count() > 1)
}

/// A weight ring's radius on screen for weight `w`: the theme's radius at weight 1 times the cube
/// root, so weight 8 doubles it and 1/8 halves it (weight 1 where `w` is no positive number).
fn ring_radius(w: f64) -> f32 {
    let w = if w.is_finite() && w > 0.0 { w } else { 1.0 };
    (f64::from(Tokens::get().weight_ring_radius) * w.det_cbrt()) as f32
}

/// The weight of cage point `k`, as the net gives it (1 where it gives none).
fn weight_of(net: &Net, k: usize) -> f64 {
    net.weights.get(k).copied().filter(|w| w.is_finite() && *w > 0.0).unwrap_or(1.0)
}

/// The picked cage points a weight ring changes: the picked points, but hidden and locked ones.
fn weighable(e: &Edit) -> Vec<usize> {
    e.picks.points.iter().copied().filter(|k| !e.net.hidden.get(*k).copied().unwrap_or(true) && !e.net.locked(*k)).collect()
}

/// The picked point whose weight ring's band is under `pos` (its circle within [`RING_REACH`]), by
/// the editor's own pixel distance.
fn ring_under(e: &Edit, proj: &Proj, pos: Pos2) -> Option<usize> {
    weighable(e).into_iter().find(|&k| {
        let Some(centre) = e.net.points.get(k).and_then(|p| screen(proj, *p)) else { return false };
        let off = form_maths::pixel_distance([centre.x, centre.y], [pos.x, pos.y]);
        (off - ring_radius(weight_of(&e.net, k))).abs() <= RING_REACH
    })
}

/// Whether a weight ring or a fill's rim marker takes the pointer at `p` before the view's
/// navigation and picking: while one is dragged, and over a ring's band or a marker where the triad
/// has no handle (the triad's arrows keep the press where they cross a ring).
pub(crate) fn owns_pointer(app: &SolveApp, proj: &Proj, p: Pos2) -> bool {
    let Some(e) = app.dialog.as_ref().and_then(edit) else { return false };
    if app.applying.is_some() || e.stage.is_some() {
        return false;
    }
    if e.weighting.is_some() || e.rim_drag.is_some() {
        return true;
    }
    let on_triad = triad(app).is_some_and(|t| crate::gizmo::contains_pointer(proj, &t, p));
    !on_triad && (ring_under(e, proj, p).is_some() || tspline_rim::under(proj, &fill_markers(proj, e), p).is_some())
}

/// A hatched ring round `centre` of radius `r`: short slanted strokes across a band [`RING_BAND`]
/// either side of the circle.
fn hatched_ring(painter: &egui::Painter, centre: Pos2, r: f32, colour: egui::Color32) {
    let stroke = Stroke::new(1.2, colour);
    let step = std::f32::consts::TAU / RING_STROKES as f32;
    for i in 0..RING_STROKES {
        let at = step * i as f32;
        let inner = centre + egui::Vec2::angled(at) * (r - RING_BAND);
        let outer = centre + egui::Vec2::angled(at + step * 0.6) * (r + RING_BAND);
        painter.line_segment([inner, outer], stroke);
    }
}

/// A weight as the tooltip shows it: two decimals.
fn weight_words(w: f64) -> String {
    format!("{w:.2}")
}

/// Show `tip` at the pointer, published as `handle` (its rect, and a handle at its middle) for
/// scenarios.
fn pointer_tip(ui: &egui::Ui, painter: &egui::Painter, id: egui::Id, handle: &str, tip: String) {
    let shown = egui::Tooltip::always_open(ui.ctx().clone(), painter.layer_id(), id, egui::PopupAnchor::Pointer);
    if let Some(shown) = crate::ui_kit::Container::show_tooltip(id, shown, |ui| ui.label(tip)) {
        crate::scenario::publish_rect(handle, shown.response.rect);
        crate::scenario::publish_handle(handle, shown.response.rect.center());
    }
}

/// The weight rings round the picked free points, and their drag. A press on a ring's band reads
/// the factors the picked weights may take (`surface.tspline.weight_range`); the drag scales them
/// all by one factor, the grabbed ring following the pointer, held at the ends of that range; let
/// go, one `surface.tspline.weight` runs (one undo step), and Escape drops it. The weight shows in a
/// tooltip while a ring is hovered or dragged; hovering a locked point says why it has no ring.
fn weight_rings(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    shown_triad: Option<&crate::gizmo::Triad>,
) {
    let Kind::TsplineEdit(e) = &d.kind else { return };
    if app.applying.is_some() || e.stage.is_some() {
        return;
    }
    let t = Tokens::get();
    let feature = e.feature;
    let id = egui::Id::unique("sc_tspline_weight_ring").with(e.opening);
    let drag = e.weighting;
    let picked = weighable(e);
    // egui starts a drag once the pointer has moved: the ring under the press, as the triad does.
    let (pointer, press) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_down().then(|| i.pointer.press_origin()).flatten()));
    let on_triad = |p: Pos2| shown_triad.is_some_and(|tr| crate::gizmo::contains_pointer(proj, tr, p));
    let hovered = match (drag, press.or(pointer)) {
        (None, Some(p)) if !on_triad(p) => ring_under(e, proj, p),
        _ => None,
    };
    let centre = |k: usize| e.net.points.get(k).and_then(|p| screen(proj, *p));
    for &k in &picked {
        let Some(c) = centre(k) else { continue };
        let w = weight_of(&e.net, k) * drag.map_or(1.0, |g| g.factor);
        let r = ring_radius(w);
        let hot = hovered == Some(k) || drag.is_some_and(|g| g.grabbed == k);
        hatched_ring(painter, c, r, if hot { t.hover_edge } else { t.sel_vertex });
        // The neutral size, where the weight is not 1.
        if (w - 1.0).abs() > 1e-9 {
            painter.circle_stroke(c, t.weight_ring_radius, Stroke::new(1.0, t.body_edge.gamma_multiply(0.5)));
        }
        crate::scenario::publish_handle(&format!("tspline:ring:{k}"), c + egui::vec2(r, 0.0));
    }
    let Some(p) = pointer else { return };
    let grabbed = drag.map(|g| g.grabbed).or(hovered);
    let Some(k) = grabbed else {
        // A locked point has no ring: a press on one says why its weight is fixed, while the
        // pointer stays where it pressed (plain hovering says nothing).
        let (pressed, down) = ui.input(|i| (i.pointer.primary_pressed().then(|| i.pointer.press_origin()).flatten(), i.pointer.any_down()));
        let on_locked = |at: Pos2| {
            let locked = (0..e.net.points.len()).filter(|k| e.net.locked(*k) && !e.net.hidden.get(*k).copied().unwrap_or(true));
            crate::selection::nearest_glyph(locked.filter_map(|k| centre(k).map(|c| (k, c))), at, POINT_REACH).is_some()
        };
        let tip_at = match pressed {
            Some(at) if on_locked(at) => Some(at),
            Some(_) => None,
            None => e.locked_tip.filter(|at| *at == p || down),
        };
        if tip_at == Some(p) && !down {
            let tip = tr!(app, "ui.tspline.weight_locked").to_string();
            pointer_tip(ui, painter, id.with("locked"), "tspline:weight_locked_tip", tip);
        }
        if let Kind::TsplineEdit(e) = &mut d.kind {
            e.locked_tip = tip_at;
        }
        return;
    };
    let w = weight_of(&e.net, k);
    let at = centre(k);
    let points: Vec<[f64; 3]> = picked.iter().filter_map(|k| e.net.points.get(*k)).map(|q| [q.x, q.y, q.z]).collect();
    let weights: Vec<f64> = picked.iter().map(|k| weight_of(&e.net, *k)).collect();
    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNeSw);
    let r = crate::motion::handle(ui, egui::Rect::from_center_size(p, egui::vec2(24.0, 24.0)), id, egui::Sense::drag());
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    let mut next = drag;
    let mut run: Option<Value> = None;
    // A double-click on a ring resets every picked point's weight to exactly 1, as one edit.
    let double = drag.is_none() && hovered == Some(k) && ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary));
    if double {
        if weights.iter().any(|v| (v - 1.0).abs() > 1e-12) {
            run = Some(json!({"feature": feature, "points": points, "to": vec![1.0; points.len()]}));
        }
    } else if drag.is_none() && r.drag_started() {
        // The factors the picked weights may take, read once as the drag starts.
        match solidcraft_engine::cmd::tspline_weight_range(&app.session, feature, &picked) {
            Ok(range) => next = Some(WeightDrag { grabbed: k, factor: 1.0, range: [range.min, range.max], clamped: false }),
            Err(error) => app.set_status(crate::friendly_error(WEIGHT_RANGE, &error.to_string()), true),
        }
    } else if let Some(mut g) = drag {
        if escape {
            next = None;
            app.esc_handled = true;
        } else if r.dragged() || r.drag_stopped() {
            // The grabbed ring follows the pointer: its weight goes with the cube of the radius.
            // Within the app's snap distance of the radius that means weight 1 (measured on the
            // screen, so it feels the same at every zoom), the grabbed point's weight snaps to
            // exactly 1: one factor for every picked point, so the factor is the one that gives the
            // grabbed point 1. The suppress-snap keys drag freely, as everywhere.
            if let Some(c) = at {
                let off = form_maths::pixel_distance([c.x, c.y], [p.x, p.y]);
                let raw = (f64::from(off) / f64::from(ring_radius(w))).det_powi(3);
                let [lo, hi] = g.range;
                let to_one = 1.0 / w;
                let snaps = !crate::drag_snap::suppressed()
                    && (off - ring_radius(1.0)).abs() <= crate::extrude_face_snap::SNAP_PX
                    && (lo..=hi).contains(&to_one);
                if snaps {
                    g.factor = to_one;
                    g.clamped = false;
                } else {
                    g.factor = raw.max(lo).min(hi);
                    g.clamped = raw < lo || raw > hi;
                }
            }
            next = Some(g);
            if r.drag_stopped() {
                next = None;
                if (g.factor - 1.0).abs() > 1e-12 {
                    run = Some(json!({"feature": feature, "points": points, "by": g.factor}));
                }
            }
        } else {
            // The drag ended without a release this editor saw.
            next = None;
        }
    }
    // The weight at the pointer, while a ring is hovered or dragged.
    if !escape {
        let factor = next.map_or(1.0, |g| g.factor);
        let mut tip = match next {
            Some(_) => tr!(app, "ui.tspline.weight_value", weight = &weight_words(w * factor)).to_string(),
            None => format!("{}\n{}", tr!(app, "ui.tspline.weight_hint"), tr!(app, "ui.tspline.weight_value", weight = &weight_words(w))),
        };
        if next.is_some_and(|g| g.clamped) {
            let at_limit = weights.iter().any(|v| v * factor >= MAX_WEIGHT * (1.0 - 1e-9) || v * factor <= MIN_WEIGHT * (1.0 + 1e-9));
            let why = if at_limit { tr!(app, "ui.tspline.weight_limit").to_string() } else { tr!(app, "ui.tspline.weight_clamped").to_string() };
            tip = format!("{tip}\n{why}");
        }
        pointer_tip(ui, painter, id.with("tip"), "tspline:weight_tip", tip);
    }
    if let Kind::TsplineEdit(e) = &mut d.kind {
        e.weighting = next;
        e.locked_tip = None;
    }
    if let Some(params) = run
        && let Err(error) = app.run(WEIGHT, params)
    {
        app.set_status(crate::friendly_error(WEIGHT, &error), true);
    }
}

/// A right-click over the cage: the hovered point, line or square is picked, unless it already is,
/// and the cage's menu opens; on a flip widget, the widget's menu; on a fill's rim marker, the
/// marker's. False when the editor is not open on its cage.
pub(crate) fn open_menu(app: &mut SolveApp, at: Pos2) -> bool {
    if !active(app) {
        return false;
    }
    if open_mark_menu(app, at) {
        return true;
    }
    let hover = hovered(app);
    if let Some(e) = edit_mut(app) {
        e.menu_rim = e.rim_hover;
        e.menu_flip = match hover {
            Some(Pick::Flip(k)) => Some(k),
            _ => None,
        };
        e.menu_edge = match hover {
            Some(Pick::Edge(k)) => Some(k),
            _ => None,
        };
    }
    cage_edit::open_menu::<Tspline>(app, at);
    true
}

/// A right-click on the triad, a weight ring or a fill's rim marker: it takes the press before the view does, and stands
/// on what is picked (a picked line's middle is the triad's), so the cage's menu opens on the picks.
pub(crate) fn marks_menu(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj) {
    let Some(at) = ui.input(|i| if i.pointer.secondary_clicked() { i.pointer.interact_pos() } else { None }) else { return };
    if !active(app) || crate::mouse_gesture::took_press(app) || crate::select_other::holding(app) {
        return;
    }
    // A fill's rim marker takes the press the same way: its own menu.
    if ui.rect_contains_pointer(egui::Rect::from_center_size(at, egui::Vec2::splat(1.0))) && open_mark_menu(app, at) {
        return;
    }
    let on_mark = app.dialog.as_ref().and_then(edit).is_some_and(|e| !under_marks(e, proj, triad(app).as_ref(), at));
    // Not through a menu or a window that lies over the mark.
    if !on_mark || !ui.rect_contains_pointer(egui::Rect::from_center_size(at, egui::Vec2::splat(1.0))) {
        return;
    }
    if let Some(e) = edit_mut(app) {
        (e.menu_flip, e.menu_edge, e.menu_rim) = (None, None, None);
    }
    crate::context_menu::open_for(app, at, crate::context_menu::Target::TsplineCage);
}

/// The continuity levels `side` of this cage attaches at, from the lowest up: those the active
/// kernel builds for an attached side (`Construction::TsplineAttach`), G0 only when the cage is
/// linear across the side. `current`, a saved level, stays offered, never lowered.
fn offered_levels(net: &Net, (_, side): SheetSide, current: Option<usize>) -> Vec<usize> {
    let linear = side.degree_across(net.degree) == 1;
    let mut levels: Vec<usize> =
        Construction::TsplineAttach.offered().into_iter().map(Continuity::order).filter(|level| !linear || *level == 0).collect();
    if let Some(current) = current
        && !levels.contains(&current)
    {
        levels.push(current);
        levels.sort_unstable();
    }
    levels
}

/// The icon of a continuity level's menu row: the sketch constraint that holds the same.
fn level_icon(level: usize) -> &'static str {
    match level {
        0 => "c_coincident",
        1 => "c_tangent",
        _ => "c_smooth",
    }
}

/// One menu row per continuity level in `levels`, with the shared continuity labels. `prefix` and
/// the level make its id; with `current`, that level's row is checked. With `touch_only`, the
/// levels above Touch are greyed, saying why.
fn level_rows(app: &SolveApp, prefix: &str, levels: &[usize], current: Option<usize>, touch_only: Option<&str>) -> Vec<crate::ui_kit::Item> {
    levels
        .iter()
        .map(|&level| {
            // The continuity labels are catalog keys of their own (`continuity::label`).
            let label = app.tr_label(continuity::label(level));
            let mut row = crate::context_menu::act(&format!("{prefix}{level}"), label, level_icon(level)).with(json!({"order": level}));
            if let Some(current) = current {
                row = row.checked(level == current);
                row.radio = true;
            }
            if level > 0 {
                row = row.off_because(touch_only.map(str::to_string));
            }
            row
        })
        .collect()
}

/// The rows of a fill's or replacement's continuity menus, one per level in `levels`, radio-checked
/// at `current` (none where the edges differ); with `as_face`, As the face was first, checked where
/// it is set.
fn fill_rows(app: &SolveApp, prefix: &str, levels: &[usize], current: Option<usize>, as_face: Option<bool>) -> Vec<crate::ui_kit::Item> {
    let radio = |row: crate::ui_kit::Item, on: bool| {
        let mut row = row.checked(on);
        row.radio = true;
        row
    };
    let mut rows = Vec::with_capacity(levels.len() + 1);
    if let Some(on) = as_face {
        let row = crate::context_menu::act(&format!("{prefix}AsFace"), tr!(app, "ui.tspline.replace_as_face"), "continuity");
        rows.push(radio(row.with(json!({"order": "as_face"})), on));
    }
    let named = level_rows(app, &format!("{prefix}G"), levels, None, None);
    rows.extend(named.into_iter().zip(levels).map(|(row, level)| radio(row, current == Some(*level))));
    rows
}

/// The order a row of [`fill_rows`] carries, as `surface.tspline.edge_order` takes it.
fn fill_order_word(p: &Value) -> Option<&'static str> {
    match p.get("order")? {
        Value::String(word) => (word == "as_face").then_some("as_face"),
        level => Some(continuity::word(usize::try_from(level.as_u64()?).ok()?)),
    }
}

/// All Sides Continuity ▸ a row: every edge of the open fill or replacement at once.
pub(crate) fn set_all_sides(app: &mut SolveApp, p: &Value) {
    let Some(e) = app.dialog.as_ref().and_then(edit) else { return };
    let Some(order) = fill_order_word(p) else { return };
    let params = json!({"feature": e.feature, "order": order});
    run_order(app, params);
}

/// Run a change of continuity (`surface.tspline.edge_order`); where shaped points of a fill could
/// not keep their places, the status line says how many. A refusal goes there too.
fn run_order(app: &mut SolveApp, params: Value) {
    match app.run(EDGE_ORDER, params) {
        Ok(reply) => {
            if let Some(count) = reply.get("refitted").and_then(Value::as_u64).filter(|n| *n > 0) {
                app.set_status(tr!(app, "ui.tspline.points_refitted", count = &count.to_string()).to_string(), false);
            }
        }
        Err(error) => app.set_status(crate::friendly_error(EDGE_ORDER, &error), true),
    }
}

/// The thin bands Continuity Band offers, by their fraction of the first cell, widest first.
const BAND_ROWS: [(f64, &str); 3] = [(0.5, "ui.tspline.band_thin_half"), (0.25, "ui.tspline.band_thin_quarter"), (0.1, "ui.tspline.band_thin_tenth")];

/// Continuity Band ▸ its rows: Spread and each thin width, the side's own checked.
fn band_rows(app: &SolveApp, band: &NetBand) -> Vec<crate::ui_kit::Item> {
    let radio = |row: crate::ui_kit::Item, on: bool| {
        let mut row = row.checked(on);
        row.radio = true;
        row
    };
    let mut rows = vec![radio(
        crate::context_menu::act("ui.tsplineBandSpread", tr!(app, "ui.tspline.band_spread"), "continuity").with(json!({"band": "spread"})),
        band.fraction.is_none(),
    )];
    for (f, id) in BAND_ROWS {
        let on = band.fraction.is_some_and(|g| (g - f).abs() < 1e-12);
        rows.push(radio(
            crate::context_menu::act(&format!("ui.tsplineBandThin{}", (f * 100.0).round() as u32), app.tr_by_id(id), "continuity")
                .with(json!({"band": f})),
            on,
        ));
    }
    rows
}

/// Continuity Band ▸ a row: the picked side's band, as the row carries it (a fraction or `"spread"`).
pub(crate) fn set_band(app: &mut SolveApp, p: &Value) {
    let Some(e) = app.dialog.as_ref().and_then(edit) else { return };
    let Some(side) = picked_side(e) else { return };
    let Some(band) = p.get("band") else { return };
    let mut params = json!({"feature": e.feature, "band": band});
    side_params(&mut params, side);
    run(app, BAND, params);
}

/// Each thin band on the canvas: its inner edge as a tinted strip along the side (the band lies
/// between it and the side), and, hovered, its width and its tightest bend in the design's unit.
fn band_strips(app: &SolveApp, ui: &egui::Ui, painter: &egui::Painter, proj: &Proj, e: &Edit) {
    let t = Tokens::get();
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let mut tip: Option<String> = None;
    for (n, b) in e.net.bands.iter().enumerate() {
        let line: Vec<Pos2> = b.inner.iter().filter_map(|p| screen(proj, *p)).collect();
        if line.len() < 2 || line.len() != b.inner.len() {
            continue;
        }
        painter.add(Shape::line(line.clone(), Stroke::new(BAND_STRIP, t.surface_accent.gamma_multiply(0.35))));
        painter.add(Shape::line(line.clone(), Stroke::new(1.5, t.surface_accent)));
        if let Some(mid) = line.get(line.len() / 2) {
            crate::scenario::publish_handle(&format!("tspline:band:{n}"), *mid);
        }
        let near = pointer.is_some_and(|p| line.windows(2).any(|w| matches!(w, [a, z] if near_segment(p, *a, *z) <= BAND_STRIP)));
        if near && let Some([_, most]) = b.width {
            let doc = &app.session.doc;
            let width = crate::length_input::shown(doc, most);
            tip = Some(match b.radius {
                Some(r) => tr!(app, "ui.tspline.band_report", width = &width, radius = &crate::length_input::shown(doc, r)).to_string(),
                None => tr!(app, "ui.tspline.band_report_flat", width = &width).to_string(),
            });
        }
    }
    if let Some(tip) = tip.filter(|_| !ui.input(|i| i.pointer.any_down())) {
        pointer_tip(ui, painter, egui::Id::unique("sc_tspline_band_tip"), "tspline:band_tip", tip);
    }
}

/// How wide a thin band's strip is drawn along its inner edge, and how near the pointer must be to
/// read its tooltip (screen points).
const BAND_STRIP: f32 = 6.0;

/// The screen distance from `p` to the segment `a`–`z` (the kernel's
/// [`pixel_segment_distance`](solidcraft_kernel::form_maths::pixel_segment_distance)).
fn near_segment(p: Pos2, a: Pos2, z: Pos2) -> f32 {
    solidcraft_kernel::form_maths::pixel_segment_distance(p.into(), a.into(), z.into())
}

/// The cage's menu; on a flip widget, the widget's.
pub(crate) fn menu_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
    let Some(e) = app.dialog.as_ref().and_then(edit) else { return Vec::new() };
    use crate::context_menu::{act, cmd};
    use crate::ui_kit::Item;
    let tail = || {
        vec![
            Item::sep(),
            act("ui.tsplineFinish", tr!(app, "ui.tspline.finish"), "finish").key("Enter"),
            act("ui.tsplineCancel", tr!(app, "ui.tspline.cancel"), "close").key("Esc"),
            Item::sep(),
            cmd(app, "edit.undo", "Undo").on(!app.session.undo.is_empty()),
            cmd(app, "edit.redo", "Redo").on(!app.session.redo.is_empty()),
        ]
    };
    if let Some(k) = e.menu_flip {
        let pinned = e.net.flips.get(k).is_some_and(|f| f.pinned);
        let mut v = vec![act("ui.tsplineAutomatic", tr!(app, "ui.tspline.flip_automatic"), "continuity").on(pinned)];
        v.extend(tail());
        return v;
    }
    // On an edge marker: that edge's continuity alone, its own checked (the side's where it has
    // none). The side's own level takes the edge's away.
    if let Some(c) = e.menu_edge.and_then(|k| e.net.chain_edges.get(k)) {
        let levels = offered_levels(&e.net, c.side, Some(c.order));
        // An edge of a replacement that follows the old face may have its own taken away again.
        let rows = if e.net.fill.is_some_and(|f| f.face && f.order.is_none()) {
            fill_rows(app, "ui.tsplineEdge", &levels, c.own.then_some(c.order), Some(!c.own))
        } else {
            level_rows(app, "ui.tsplineEdgeG", &levels, Some(c.order), None)
        };
        let mut v = vec![Item::submenu("ui.tsplineEdgeContinuity", tr!(app, "ui.tspline.edge_continuity"), "continuity", rows)];
        v.extend(tail());
        return v;
    }
    let mut v = vec![
        act("ui.tsplineSplit", tr!(app, "ui.tspline.split_four"), "surface_tspline_split").on(!e.picks.squares.is_empty()),
        act("ui.tsplineSplitLengthwise", tr!(app, "ui.tspline.split_lengthwise"), "surface_tspline_split_lengthwise").on(!e.picks.squares.is_empty()),
        act("ui.tsplineSplitCrosswise", tr!(app, "ui.tspline.split_crosswise"), "surface_tspline_split_crosswise").on(!e.picks.squares.is_empty()),
        act("ui.tsplineMerge", tr!(app, "ui.tspline.merge"), "surface_tspline_merge").on(e.picks.squares.len() >= 2),
    ];
    // At a star point: its rings split or merged as one. Whether a merge is the
    // inverse of an earlier ring split is the command's to say: a refusal names the star point.
    if picked_star(e).is_some() {
        v.push(act("ui.tsplineSplitStar", tr!(app, "ui.tspline.split_round_star"), "surface_tspline_split"));
        v.push(act("ui.tsplineMergeStar", tr!(app, "ui.tspline.merge_round_star"), "surface_tspline_merge"));
    }
    if let Some(fill) = e.net.fill {
        // On its rim, off the markers there: a corner mark at that point.
        if e.menu_rim.is_some() {
            v.push(act("ui.tsplineRimMarkHere", tr!(app, "ui.tspline.rim_mark_here"), ""));
        }
        // Its sides are attached to the edges it was made on, and stay so: only how they meet them
        // changes, along the picked side or all round.
        let picked = picked_side(e);
        if let Some(side) = picked.filter(|side| e.net.chain_edges.iter().any(|c| c.side == *side)) {
            let (level, as_face) = e.net.met(Some(side));
            let rows = fill_rows(
                app,
                "ui.tsplineContinuity",
                &offered_levels(&e.net, side, level),
                level,
                (fill.face && fill.order.is_none()).then_some(as_face),
            );
            v.push(Item::submenu("ui.tsplineContinuity", tr!(app, "ui.tspline.continuity"), "continuity", rows));
        }
        let (level, as_face) = e.net.met(None);
        // A linear cage offers Touch alone, where As the face was may ask for more.
        let linear = e.net.degree.contains(&1);
        let rows = fill_rows(app, "ui.tsplineAll", &offered_levels(&e.net, (0, Side::S0), level), level, (fill.face && !linear).then_some(as_face));
        v.push(Item::submenu("ui.tsplineAll", tr!(app, "ui.tspline.all_sides_continuity"), "continuity", rows));
    } else if let Some(side) = picked_side(e) {
        match e.net.attached.iter().find(|(s, _)| *s == side).map(|(_, level)| *level) {
            None => v.push(Item::submenu(
                "ui.tsplineAttach",
                tr!(app, "ui.tspline.attach_side"),
                "surface_stitch",
                level_rows(app, "ui.tsplineAttachG", &offered_levels(&e.net, side, None), None, None),
            )),
            Some(level) => {
                // A side along sketch curves has no faces beside it: Touch only, saying why.
                let touch_only = e.net.on_curves.contains(&side).then(|| tr!(app, "ui.tspline.curves_touch_only").to_string());
                v.push(Item::submenu(
                    "ui.tsplineContinuity",
                    tr!(app, "ui.tspline.continuity"),
                    "continuity",
                    level_rows(app, "ui.tsplineContinuityG", &offered_levels(&e.net, side, Some(level)), Some(level), touch_only.as_deref()),
                ));
                // At Tangent and Curvature: how far the change of tangent reaches, its own checked.
                if let Some(band) = e.net.bands.iter().find(|b| b.side == side) {
                    v.push(Item::submenu("ui.tsplineBand", tr!(app, "ui.tspline.band"), "continuity", band_rows(app, band)));
                }
                v.push(act("ui.tsplineDetach", tr!(app, "ui.tspline.detach_side"), "surface_unstitch"));
            }
        }
    }
    v.extend(tail());
    v
}

/// The continuity level a menu row carries for `side`: one it is offered at, else the highest
/// offered below it (G0 when none is).
fn level_param(e: &Edit, side: SheetSide, p: &Value) -> usize {
    let asked = p.get("order").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
    let current = e.net.attached.iter().find(|(s, _)| *s == side).map(|(_, level)| *level);
    offered_levels(&e.net, side, current).into_iter().filter(|level| *level <= asked).max().unwrap_or(0)
}

/// The status line's hint while picking a side's chain at continuity level `order`: edges or
/// curves at Touch, edges above it.
fn pick_hint(app: &SolveApp, order: usize) -> String {
    if order == 0 { tr!(app, "ui.tspline.pick_edges_or_curves").to_string() } else { tr!(app, "ui.tspline.pick_edges").to_string() }
}

/// Attach Side ▸ a level: the editor picks the edges the picked side attaches to, and at Touch the
/// sketch curves too. The view picks the model's edges as chains, as an edge input of a dialog
/// does, and sketch curves one by one, and lights them; Enter attaches and Escape goes back to the
/// cage ([`frame`]).
pub(crate) fn begin_attach(app: &mut SolveApp, p: &Value) {
    let Some(e) = app.dialog.as_ref().and_then(edit) else { return };
    let Some(side) = picked_side(e) else { return };
    let order = level_param(e, side, p);
    let hint = pick_hint(app, order);
    let Some(d) = app.dialog.as_mut() else { return };
    let Kind::TsplineEdit(e) = &mut d.kind else { return };
    e.stage = Some(Stage { side, order });
    e.menu_flip = None;
    e.menu_edge = None;
    e.weighting = None;
    // Edges, many, with Tangent Chain on: a pick brings the edges that continue it smoothly. A
    // curve has no faces beside it, so curves are taken at Touch only.
    let accept = if order == 0 { crate::selection::EDGES | crate::selection::CURVES } else { crate::selection::EDGES };
    let mut edges = SelInput::new("Edges", accept, true).chains();
    edges.chain = Some(true);
    d.inputs = vec![edges];
    d.active = 0;
    app.set_tool_hint(hint);
}

/// Back from picking edges to the cage: the picks go, and the hint with them.
fn leave_stage(app: &mut SolveApp, d: &mut Dialog) {
    if let Kind::TsplineEdit(e) = &mut d.kind {
        e.stage = None;
    }
    d.inputs.clear();
    d.active = 0;
    if app.status_is_tool_hint {
        app.status = None;
    }
}

/// Run `id`; a refusal goes to the status line. Whether it ran.
fn run(app: &mut SolveApp, id: &str, params: Value) -> bool {
    match app.run(id, params) {
        Ok(_) => true,
        Err(error) => {
            app.set_status(crate::friendly_error(id, &error), true);
            false
        }
    }
}

/// Enter while picking edges or curves: attach the side to the picked edges, as world points on
/// them (as Patch sends its edges), with their body, or to the picked sketch curves by sketch and
/// id. Nothing picked, nothing happens; a refusal (edges and curves at once among them) stays in
/// the stage with its reason on the status line.
fn attach_picked(app: &mut SolveApp, d: &mut Dialog, feature: u64, stage: Stage) {
    let items: Vec<Sel> = d.inputs.first().map(|i| i.items.clone()).unwrap_or_default();
    let edges: Vec<Value> = items.edge_points().into_iter().map(crate::selection::point_value).collect();
    let curves: Vec<Value> = items
        .iter()
        .filter_map(|x| match x {
            Sel::SketchCurve { id, sketch: Some(sketch), .. } => Some(json!({"sketch": sketch, "curve": id})),
            _ => None,
        })
        .collect();
    if edges.is_empty() && curves.is_empty() {
        return;
    }
    let mut params = json!({"feature": feature, "order": continuity::word(stage.order)});
    side_params(&mut params, stage.side);
    if !edges.is_empty() {
        params["edges"] = json!(edges);
    }
    if !curves.is_empty() {
        params["curves"] = json!(curves);
    }
    if let Some(body) = items.iter().find_map(|x| if let Sel::Edge { body, .. } = x { Some(body.clone()) } else { None }) {
        params["body"] = json!(body);
    }
    if run(app, ATTACH, params) {
        leave_stage(app, d);
    }
}

/// Continuity ▸ a level on an attached side: attach it again at that level. Without edges the
/// command keeps the side's saved chain and pins. On a fill or a replacement, the continuity of
/// every edge along the side.
pub(crate) fn reattach(app: &mut SolveApp, p: &Value) {
    let Some(e) = app.dialog.as_ref().and_then(edit) else { return };
    let Some(side) = picked_side(e) else { return };
    // A fill's or replacement's side keeps its edges: only their continuity changes.
    if e.net.fill.is_some() {
        let Some(order) = fill_order_word(p) else { return };
        let mut params = json!({"feature": e.feature, "order": order});
        side_params(&mut params, side);
        run_order(app, params);
        return;
    }
    let mut params = json!({"feature": e.feature, "order": continuity::word(level_param(e, side, p))});
    side_params(&mut params, side);
    run(app, ATTACH, params);
}

/// Detach Side: the picked side is free again; its points stay where they are.
pub(crate) fn detach(app: &mut SolveApp) {
    let Some(e) = app.dialog.as_ref().and_then(edit) else { return };
    let Some(side) = picked_side(e) else { return };
    let mut params = json!({"feature": e.feature});
    side_params(&mut params, side);
    run(app, DETACH, params);
}

/// Flip widget `k`: a click pins the other face for its edge; `automatic` takes the pin away.
fn flip(app: &mut SolveApp, k: usize, automatic: bool) {
    let Some(e) = app.dialog.as_ref().and_then(edit) else { return };
    let Some(f) = e.net.flips.get(k) else { return };
    let face = if automatic { Value::Null } else { json!([f.other.x, f.other.y, f.other.z]) };
    let mut params = json!({"feature": e.feature, "edge": [f.at.x, f.at.y, f.at.z], "face": face});
    side_params(&mut params, f.side);
    run(app, CONTINUE, params);
}

/// The flip widget's menu's Automatic: its edge continues the face the sheet chooses.
pub(crate) fn automatic(app: &mut SolveApp) {
    if let Some(k) = app.dialog.as_ref().and_then(edit).and_then(|e| e.menu_flip) {
        flip(app, k, true);
    }
}

/// Edge Continuity ▸ a level on a chain edge's marker: that edge alone meets its faces at the level
/// (one it is offered at, else the highest offered below it); the side's own level takes the
/// edge's own away.
pub(crate) fn set_edge_order(app: &mut SolveApp, p: &Value) {
    let Some(e) = app.dialog.as_ref().and_then(edit) else { return };
    let Some(c) = e.menu_edge.and_then(|k| e.net.chain_edges.get(k)) else { return };
    let order = if e.net.fill.is_some() {
        let Some(order) = fill_order_word(p) else { return };
        order
    } else {
        let asked = p.get("order").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        continuity::word(offered_levels(&e.net, c.side, Some(c.order)).into_iter().filter(|level| *level <= asked).max().unwrap_or(0))
    };
    let mut params = json!({"feature": e.feature, "edge": [c.at.x, c.at.y, c.at.z], "order": order});
    side_params(&mut params, c.side);
    run_order(app, params);
}

/// Split the picked squares in four (the menu's Split in Four).
pub(crate) fn split(app: &mut SolveApp) {
    on_squares(app, "surface.tspline.split", 1, None);
}

/// Split each picked square in two along the row the picks make (the menu's Split Lengthwise):
/// which way that is, the kernel says.
pub(crate) fn split_lengthwise(app: &mut SolveApp) {
    on_squares(app, "surface.tspline.split", 1, Some("lengthwise"));
}

/// Split each picked square in two across the row the picks make (the menu's Split Crosswise).
pub(crate) fn split_crosswise(app: &mut SolveApp) {
    on_squares(app, "surface.tspline.split", 1, Some("crosswise"));
}

/// Make the picked squares one (the menu's Merge Squares).
pub(crate) fn merge(app: &mut SolveApp) {
    on_squares(app, "surface.tspline.merge", 2, None);
}

/// Split the rings round the picked star point (the menu's Split Round Star Point).
pub(crate) fn split_star(app: &mut SolveApp) {
    round_star(app, "surface.tspline.split");
}

/// Merge the last ring split round the picked star point back (the menu's Merge Round Star Point).
pub(crate) fn merge_star(app: &mut SolveApp) {
    round_star(app, "surface.tspline.merge");
}

/// Run `id` on one square of the picked star point's rings, which the command takes as the rings
/// round it; a refusal goes to the status line.
fn round_star(app: &mut SolveApp, id: &str) {
    let Some(e) = app.dialog.as_ref().and_then(edit) else { return };
    let Some(square) = picked_star(e).and_then(|p| star_square(e, p)) else { return };
    let params = json!({"feature": e.feature, "squares": [square]});
    run(app, id, params);
}

/// Run `id` on the picked squares, when at least `fewest` are picked, with a split's `cut` when
/// given; a refusal goes to the status line.
fn on_squares(app: &mut SolveApp, id: &str, fewest: usize, cut: Option<&str>) {
    let Some(e) = app.dialog.as_ref().and_then(edit) else { return };
    let squares: Vec<Value> = e.picks.squares.iter().filter_map(|k| e.net.squares.get(*k)).map(square_value).collect();
    if squares.len() < fewest {
        return;
    }
    let mut params = json!({"feature": e.feature, "squares": squares});
    if let Some(cut) = cut {
        params["cut"] = json!(cut);
    }
    if let Err(error) = app.run(id, params) {
        app.set_status(crate::friendly_error(id, &error), true);
    }
}

/// Finish: the changes stay, the editor closes.
pub(crate) fn finish(app: &mut SolveApp) {
    if app.dialog.as_ref().and_then(edit).is_some() {
        app.dialog = None;
    }
}

/// Cancel: the feature goes back to what it was when the editor opened, and the editor closes. If
/// putting it back is refused (a file operation in progress, say), the editor stays open with its
/// opening state, so Cancel can be tried again.
pub(crate) fn cancel(app: &mut SolveApp) {
    let Some(d) = app.dialog.take() else { return };
    let restored = match &d.kind {
        Kind::TsplineEdit(e) => cancelled(app, e),
        _ => false,
    };
    if !restored {
        app.dialog = Some(d);
    }
}

/// Put the feature back as it was when the editor opened, if it changed since: its definition, its
/// attached sides and a fill's or replacement's start, whose offsets and orders go with the cage. False
/// when that was refused (the reason goes to the status line).
pub(crate) fn cancelled(app: &mut SolveApp, e: &Edit) -> bool {
    let Some(now) = saved(app, e.feature) else { return true };
    let definition = now.get("definition").is_some_and(|d| *d == e.original);
    let attached = attached_of(&now) == e.original_attached;
    let start = now.get("start").unwrap_or(&Value::Null) == &e.original_start;
    if definition && attached && start {
        return true;
    }
    // Each whole: a key the opening state did not write is cleared, not left as it is now.
    let whole = |was: &Value, key: &str| solidcraft_engine::cmd::tspline_whole(was.clone(), now.get(key));
    let mut set = json!({"definition": whole(&e.original, "definition")});
    if !start {
        set["start"] = whole(&e.original_start, "start");
    }
    if !attached {
        set["attached"] = e.original_attached.clone();
    }
    run(app, "timeline.edit", json!({"feature": e.feature, "set": set}))
}

/// Each frame, before any card: the editor shows none. Enter or the view's check finishes, Escape
/// or the view's cross cancels; it closes at once when its feature is gone. True when it handled
/// the dialog (it is back in `app.dialog` if still open): `None`; another dialog comes back.
pub(crate) fn frame(app: &mut SolveApp, ctx: &egui::Context, mut d: Dialog, escape: bool, corner: Option<crate::ui_kit::Action>) -> Option<Dialog> {
    if edit(&d).is_none() {
        return Some(d);
    }
    // OK however it came: a rebound OK key sets the dialog's confirm flag.
    let confirm = std::mem::take(&mut d.confirm);
    // Escape during a weight ring's drag drops the drag only.
    if escape && edit(&d).is_some_and(|e| e.weighting.is_some()) {
        if let Kind::TsplineEdit(e) = &mut d.kind {
            e.weighting = None;
        }
        app.esc_handled = true;
        app.dialog = Some(d);
        return None;
    }
    let Some(e) = edit(&d) else { return Some(d) };
    if !exists(app, e.feature) {
        return None;
    }
    let typing = ctx.memory(|m| m.focused().is_some());
    let enter = !typing && ctx.input(|i| i.key_pressed(egui::Key::Enter));
    if let Some(stage) = e.stage {
        let feature = e.feature;
        picking(app, &mut d, feature, stage, escape, confirm || enter, corner);
        app.dialog = Some(d);
        return None;
    }
    if escape || corner == Some(crate::ui_kit::Action::Cancel) {
        app.esc_handled |= escape;
        if !cancelled(app, e) {
            app.dialog = Some(d);
        }
        return None;
    }
    if confirm || enter || corner == Some(crate::ui_kit::Action::Ok) {
        return None;
    }
    app.viewport.corner_ok = true;
    app.dialog = Some(d);
    None
}

/// A frame of picking edges: the picks hold chains and never the sheet's own edges; Escape or the
/// view's cross goes back to the cage, Enter or the view's check attaches. The hint stays on the
/// status line while it lasts, back when a message before it runs out.
fn picking(app: &mut SolveApp, d: &mut Dialog, feature: u64, stage: Stage, escape: bool, ok: bool, corner: Option<crate::ui_kit::Action>) {
    let own = app.session.feature_bodies(&[feature], None);
    for input in &mut d.inputs {
        input.items.retain(|x| !matches!(x, Sel::Edge { body, .. } if own.contains(body)));
    }
    d.sync_input_chains(&app.session);
    if escape || corner == Some(crate::ui_kit::Action::Cancel) {
        app.esc_handled |= escape;
        leave_stage(app, d);
        return;
    }
    if ok || corner == Some(crate::ui_kit::Action::Ok) {
        attach_picked(app, d, feature, stage);
        return;
    }
    if app.status.is_none() {
        app.set_tool_hint(pick_hint(app, stage.order));
    }
    app.viewport.corner_ok = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kernel's sheet sides name each line of a cage of one chart as the one-chart reading of
    /// the numbering does, each side its own run on chart 0: a 4 × 3 cubic grid, the same with its
    /// corner squares at `s0, t0` and `s1, t1` split (T-junctions on all four sides), and a linear
    /// 2 × 2 grid. Chart sides of one run name one side of the sheet, and a side with no run none;
    /// a pentagon's lines on its outline name its five sides, two kites' sides each.
    #[test]
    fn the_kernels_sides_name_the_lines_as_the_numbering_does() {
        let mut s = solidcraft_engine::Session::default();
        let grid = json!({"size": [120, 90], "spans": [4, 3], "centred": false});
        for (p, split) in
            [(grid.clone(), None), (grid, Some(json!([[0.5, 0.5], [3.5, 2.5]]))), (json!({"size": [60, 60], "spans": [2, 2], "degree": 1}), None)]
        {
            s.execute("surface.tspline", &p).unwrap();
            let id = s.doc.features.last().map(|f| f.id).unwrap();
            if let Some(squares) = split {
                s.execute("surface.tspline.split", &json!({"feature": id, "squares": squares})).unwrap();
            }
            let n = solidcraft_engine::cmd::tspline_net(&s, id).unwrap();
            let squares: Vec<Square> =
                n.squares.iter().map(|q| Square { at: q.at, chart: q.chart, outline: q.outline.clone(), star: q.star }).collect();
            let sides: Vec<(Option<SheetSide>, Vec<usize>)> = n.sides.iter().map(|q| (run_of(q.run.as_ref()), q.points.clone())).collect();
            assert_eq!(sides.len(), 4, "{p}");
            assert!(n.sides.iter().all(|q| run_of(q.run.as_ref()) == Side::parse(&q.side).map(|side| (0, side))), "{p}");
            let old = line_sides(&n.lines, &squares);
            assert!(old.iter().any(Option::is_some), "{p}");
            let new: Vec<Option<Side>> = sides_of_lines(&n.lines, &sides).into_iter().map(|s| s.map(|(_, side)| side)).collect();
            assert_eq!(new, old, "{p}");
        }
        let lines = [[0, 1], [1, 2], [2, 3], [1, 3], [4, 5]];
        let run = Some((0, Side::T0));
        let sides = [(run, vec![0, 1, 2]), (run, vec![2, 3]), (None, vec![4, 5])];
        assert_eq!(sides_of_lines(&lines, &sides), vec![run, run, run, None, None]);

        s.execute("surface.tspline", &json!({"size": [20, 20], "spans": [2, 2], "sides": 5})).unwrap();
        let id = s.doc.features.last().map(|f| f.id).unwrap();
        let n = solidcraft_engine::cmd::tspline_net(&s, id).unwrap();
        let sides: Vec<(Option<SheetSide>, Vec<usize>)> = n.sides.iter().map(|q| (run_of(q.run.as_ref()), q.points.clone())).collect();
        assert_eq!(sides.len(), 10, "two kites' sides per side of the pentagon");
        let on = sides_of_lines(&n.lines, &sides);
        let mut named: Vec<SheetSide> = on.iter().flatten().copied().collect();
        named.sort_by_key(|(chart, side)| (*chart, side.word()));
        let lines_of = |k: SheetSide| named.iter().filter(|x| **x == k).count();
        let keys: BTreeSet<(usize, &str)> = named.iter().map(|(c, s)| (*c, s.word())).collect();
        assert_eq!(keys.len(), 5, "five sides of the sheet: {keys:?}");
        assert!(named.iter().all(|k| lines_of(*k) >= 2), "each side's lines come from both its kites: {named:?}");
        assert!(sides.iter().all(|(run, _)| run.is_some()), "every side of a pentagon attaches");
    }

    #[test]
    fn sides_read_their_words_either_case() {
        for side in [Side::S0, Side::S1, Side::T0, Side::T1] {
            assert_eq!(Side::parse(side.word()), Some(side));
            assert_eq!(Side::parse(&side.word().to_uppercase()), Some(side));
        }
        assert_eq!(Side::parse("u0"), None);
    }

    /// Four plain clicks round a picked rim mark it four times, whether the preview has shown the
    /// turns its layout chose by then or not: a click on a turn did nothing, so the marks made
    /// depended on how fast the preview was (four with a slow one, one with a fast one). A click on
    /// the mark a turn became adds none.
    #[test]
    fn a_click_on_a_turn_of_the_fill_marks_the_rim_there() {
        let marks = |h: &crate::scenario::Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::Tspline(k)) => k.marks.clone(),
            _ => Vec::new(),
        };
        // Which clicks wait for the preview: none, each one alone, all.
        for waits in [0b0000u32, 0b0001, 0b0010, 0b0100, 0b1000, 0b1111] {
            let mut h = crate::scenario::Harness::new();
            for (id, p) in [
                ("sketch.create", json!({"plane": "XY", "name": "Round"})),
                ("sketch.circle.center", json!({"center": [0, 0], "radius": 10})),
                ("sketch.finish", json!({})),
                ("surface.extrude", json!({"sketch": "Round", "distance": "10 mm", "name": "Pipe", "body_name": "Pipe"})),
            ] {
                h.app.run(id, p).unwrap();
            }
            h.call("ui.view", json!({"view": "home"}));
            h.app.start("surface.tspline");
            h.settle();
            h.step(&json!({"click": {"handle": "dialog:ui.tspline.start"}})).unwrap();
            h.step(&json!({"click": {"handle": "dialog:ui.tspline.start:ui.tspline.start_opening"}})).unwrap();
            h.step(&json!({"click": {"world": [10, 0, 10]}})).unwrap();
            let r = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
            let at = [(r, r), (-r, r), (-r, -r), (r, -r)];
            for (k, (x, y)) in at.into_iter().enumerate() {
                if waits & (1 << k) != 0 {
                    h.frames_after_preview(12);
                    assert!(h.app.preview.answer().is_some_and(|a| a.is_ok()), "the preview answered: {:?}", h.app.preview.answer());
                }
                if waits == 0b1111 && k > 0 {
                    // Marked at one point, the layout turns at the other three.
                    h.step(&json!({"expect": {"shown_handles": ["tspline_fill:turn:0"], "errors": 0}})).unwrap();
                }
                h.step(&json!({"click": {"world": [x, y, 10]}})).unwrap();
                h.frames(2);
                let m = marks(&h);
                assert_eq!(m.len(), k + 1, "waits {waits:04b}, click {k}: {m:?}, {:?}", h.app.status);
                let (p, corner) = m[k];
                assert!(corner && (p.x - x).abs() < 1e-3 && (p.y - y).abs() < 1e-3, "marked where clicked: {m:?}");
            }
            h.frames_after_preview(12);
            assert_eq!(marks(&h).len(), 4, "the preview keeps the four marks: {:?}", h.app.status);
            h.step(&json!({"click": {"world": [r, r, 10]}})).unwrap();
            h.frames_after_preview(4);
            assert_eq!(marks(&h).len(), 4, "a click on a mark adds none");
        }
    }

    /// Add mode is for the model's selection (#24826): with it on, a plain click on a rim edge picked
    /// for the fill's Opening still marks the rim there, and does not take the edge out as Ctrl+click does.
    #[test]
    fn in_add_mode_a_plain_click_on_the_rim_still_marks_it() {
        let mut h = crate::scenario::Harness::new();
        for (id, p) in [
            ("sketch.create", json!({"plane": "XY", "name": "Round"})),
            ("sketch.circle.center", json!({"center": [0, 0], "radius": 10})),
            ("sketch.finish", json!({})),
            ("surface.extrude", json!({"sketch": "Round", "distance": "10 mm", "name": "Pipe", "body_name": "Pipe"})),
        ] {
            h.app.run(id, p).unwrap();
        }
        h.app.preferences.selection_click_adds = true;
        h.call("ui.view", json!({"view": "home"}));
        h.app.start("surface.tspline");
        h.settle();
        h.step(&json!({"click": {"handle": "dialog:ui.tspline.start"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:ui.tspline.start:ui.tspline.start_opening"}})).unwrap();
        h.step(&json!({"click": {"world": [10, 0, 10]}})).unwrap();
        let r = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
        h.step(&json!({"click": {"world": [r, r, 10]}})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_ref().expect("the T-spline dialog");
        let Kind::Tspline(k) = &d.kind else { panic!("T-spline") };
        assert_eq!(k.marks.len(), 1, "the rim is marked: {:?}", h.app.status);
        assert!(d.inputs.iter().any(|i| !i.items.is_empty()), "and its edge stays picked");
    }

    /// A click on the rim marks it whichever of the click's frames the preview of the mark before
    /// comes with. Where that preview moved a turn from under the pointer just as the button went
    /// down, the turn's drag had the press and the click made no mark.
    #[test]
    fn a_click_on_the_rim_marks_it_when_the_preview_comes_during_the_click() {
        let marks = |h: &crate::scenario::Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::Tspline(k)) => k.marks.clone(),
            _ => Vec::new(),
        };
        let r = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
        let at = [(r, r), (-r, r), (-r, -r), (r, -r)];
        // The click's frames: the pointer moves there (0, 1), the button goes down (2) and up (3).
        for (click, frame) in (1..at.len()).flat_map(|c| (0..4).map(move |f| (c, f))) {
            let mut h = crate::scenario::Harness::new();
            for (id, p) in [
                ("sketch.create", json!({"plane": "XY", "name": "Round"})),
                ("sketch.circle.center", json!({"center": [0, 0], "radius": 10})),
                ("sketch.finish", json!({})),
                ("surface.extrude", json!({"sketch": "Round", "distance": "10 mm", "name": "Pipe", "body_name": "Pipe"})),
            ] {
                h.app.run(id, p).unwrap();
            }
            h.call("ui.view", json!({"view": "home"}));
            h.app.start("surface.tspline");
            h.settle();
            h.step(&json!({"click": {"handle": "dialog:ui.tspline.start"}})).unwrap();
            h.step(&json!({"click": {"handle": "dialog:ui.tspline.start:ui.tspline.start_opening"}})).unwrap();
            h.step(&json!({"click": {"world": [10, 0, 10]}})).unwrap();
            for (x, y) in at.into_iter().take(click) {
                h.frames_after_preview(12);
                h.step(&json!({"click": {"world": [x, y, 10]}})).unwrap();
            }
            assert_eq!(marks(&h).len(), click, "the clicks before: {:?}", h.app.status);
            let (x, y) = at[click];
            let [sx, sy] = h.at(&json!({"world": [x, y, 10]})).unwrap();
            for method in ["ui.move", "ui.click"] {
                let (req, _rx) = crate::control::ControlRequest::new(method, json!({"x": sx, "y": sy}));
                let _ = crate::control::handle(&mut h.app, &h.ctx, &req);
            }
            for f in 0..4 {
                if f == frame {
                    h.app.preview.wait_for_worker();
                }
                h.frame();
            }
            h.frames_after_preview(12);
            let m = marks(&h);
            assert_eq!(m.len(), click + 1, "click {click}, preview at frame {frame}: {m:?}, {:?}", h.app.status);
            let (p, corner) = m[click];
            assert!(corner && (p.x - x).abs() < 1e-3 && (p.y - y).abs() < 1e-3, "marked where clicked: {m:?}");
        }
    }

    /// A turn of the layout held and pulled along the rim shows at the pointer also where a preview
    /// took it out of the layout, as the button went down or while it is held, and marks the rim
    /// where it is let go.
    #[test]
    fn a_turn_pulled_along_the_rim_stays_shown_when_a_preview_moves_the_layout() {
        let marks = |h: &crate::scenario::Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::Tspline(k)) => k.marks.clone(),
            _ => Vec::new(),
        };
        let r = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
        let (sin, cos) = 290f64.to_radians().det_sin_cos();
        let (x, y) = (10.0 * cos, 10.0 * sin);
        for held in [false, true] {
            let mut h = crate::scenario::Harness::new();
            for (id, p) in [
                ("sketch.create", json!({"plane": "XY", "name": "Round"})),
                ("sketch.circle.center", json!({"center": [0, 0], "radius": 10})),
                ("sketch.finish", json!({})),
                ("surface.extrude", json!({"sketch": "Round", "distance": "10 mm", "name": "Pipe", "body_name": "Pipe"})),
            ] {
                h.app.run(id, p).unwrap();
            }
            h.call("ui.view", json!({"view": "home"}));
            h.app.start("surface.tspline");
            h.settle();
            h.step(&json!({"click": {"handle": "dialog:ui.tspline.start"}})).unwrap();
            h.step(&json!({"click": {"handle": "dialog:ui.tspline.start:ui.tspline.start_opening"}})).unwrap();
            h.step(&json!({"click": {"world": [10, 0, 10]}})).unwrap();
            for (x, y) in [(r, r), (-r, r)] {
                h.frames_after_preview(12);
                h.step(&json!({"click": {"world": [x, y, 10]}})).unwrap();
            }
            let mut on = |p: [f64; 3]| h.at(&json!({"world": p})).map(|[x, y]| egui::pos2(x as f32, y as f32)).unwrap();
            let (from, to) = (on([-r, -r, 10.0]), on([x, y, 10.0]));
            let button =
                |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            h.frame_with(vec![egui::Event::PointerMoved(from)]);
            h.frame();
            if !held {
                h.app.preview.wait_for_worker();
            }
            h.frame_with(vec![button(from, true)]);
            if held {
                h.app.preview.wait_for_worker();
            }
            for k in 1..=4u8 {
                h.frame_with(vec![egui::Event::PointerMoved(from.lerp(to, f32::from(k) / 4.0))]);
            }
            h.frame();
            let shown: Vec<_> = (0..12).filter_map(|n| h.at(&json!({"handle": format!("tspline_fill:turn:{n}")})).ok()).collect();
            assert!(
                shown.iter().any(|[x, y]| egui::pos2(*x as f32, *y as f32).distance(to) < 2.0),
                "preview while held {held}: the turn shows at {to:?}: {shown:?}"
            );
            h.frame_with(vec![button(to, false)]);
            h.frames_after_preview(12);
            let m = marks(&h);
            assert_eq!(m.len(), 3, "preview while held {held}: {m:?}, {:?}", h.app.status);
            let (p, corner) = m[2];
            assert!(corner && (p.x - x).abs() < 0.2 && (p.y - y).abs() < 0.2, "marked where it was let go: {m:?}");
        }
    }

    /// While a fill is being made, a right-click on a marker of its rim opens the marker's menu, as
    /// in the fill's cage editor: the marker's drag took the click, and nothing opened. On a round
    /// rim, Remove takes a mark away and Corner pins a turn the layout chose; on a square one,
    /// Straight and Corner change a corner of the rim to and fro. A right-click off the markers
    /// opens no marker menu.
    #[test]
    fn a_right_click_on_a_marker_of_the_opening_opens_its_menu() {
        let marks = |h: &crate::scenario::Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::Tspline(k)) => k.marks.iter().map(|m| m.1).collect::<Vec<bool>>(),
            _ => Vec::new(),
        };
        let row = |h: &mut crate::scenario::Harness, marker: &str, row: &str| {
            h.step(&json!({"move": {"handle": marker}})).unwrap();
            h.step(&json!({"click": {"handle": marker}, "button": "right"})).unwrap();
            h.frames(4);
            h.step(&json!({"click": {"handle": format!("menu:ui.tsplineRim{row}")}})).unwrap_or_else(|e| panic!("{marker}, {row}: {e}"));
            h.frames_after_preview(12);
        };
        let opening = |sketch: (&str, serde_json::Value), rim: [f64; 3]| {
            let mut h = crate::scenario::Harness::new();
            for (id, p) in [
                ("sketch.create", json!({"plane": "XY", "name": "Rim"})),
                sketch,
                ("sketch.finish", json!({})),
                ("surface.extrude", json!({"sketch": "Rim", "distance": "10 mm", "name": "Tube", "body_name": "Tube"})),
            ] {
                h.app.run(id, p).unwrap();
            }
            h.call("ui.view", json!({"view": "home"}));
            h.app.start("surface.tspline");
            h.settle();
            h.step(&json!({"click": {"handle": "dialog:ui.tspline.start"}})).unwrap();
            h.step(&json!({"click": {"handle": "dialog:ui.tspline.start:ui.tspline.start_opening"}})).unwrap();
            h.step(&json!({"click": {"handle": "dialog:ui.tspline.fill_smoothness"}})).unwrap();
            h.step(&json!({"click": {"handle": "dialog:ui.tspline.fill_smoothness:Position (G0)"}})).unwrap();
            h.step(&json!({"click": {"world": rim}})).unwrap();
            h.frames_after_preview(12);
            assert!(h.app.preview.answer().is_some_and(|a| a.is_ok()), "the fill previews: {:?}", h.app.preview.answer());
            h
        };

        let mut h = opening(("sketch.circle.center", json!({"center": [0, 0], "radius": 10})), [10.0, 0.0, 10.0]);
        let r = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
        h.step(&json!({"click": {"world": [r, r, 10]}})).unwrap();
        h.frames_after_preview(12);
        assert_eq!(marks(&h), [true]);
        row(&mut h, "tspline_fill:turn:0", "Corner");
        assert_eq!(marks(&h), [true, true], "Corner pins a turn");
        row(&mut h, "tspline_fill:mark:0", "Remove");
        assert_eq!(marks(&h), [true], "Remove takes one mark away");
        h.step(&json!({"click": {"world": [0, 0, 10]}, "button": "right"})).unwrap();
        h.frames(4);
        assert!(h.at(&json!({"handle": "menu:ui.tsplineRimRemove"})).is_err(), "no marker menu off the markers");

        let square = json!({"p0": [-10, -10], "p1": [10, 10]});
        let mut h = opening(("sketch.rectangle.two_point", square), [10.0, 0.0, 10.0]);
        row(&mut h, "tspline_fill:corner:0", "Straight");
        assert_eq!(marks(&h), [false], "Straight marks a corner of the rim straight");
        row(&mut h, "tspline_fill:mark:0", "Corner");
        assert_eq!(marks(&h), [true], "and Corner makes the mark a corner again");
    }

    /// A fill's rim markers, as a person uses them (marks once went only to a few fixed points, and
    /// could not be moved). In the Opening tool, a round tube's top rim is picked
    /// with one click; a plain click on it again marks the rim where clicked, the edge staying
    /// picked; the mark dragged along the rim moves there. Applied, in the fill's cage editor a plain
    /// click on the rim only picks, a point moved keeping its place; Mark Corner Here in the
    /// right-click menu marks the rim there and says the moved point is back at its start, and a
    /// mark dragged moves it, one Undo step each. Its side's menu
    /// then changes its continuity, never attaching it, and Cancel puts the fill back.
    #[test]
    fn fill_rim_marks_go_where_clicked_and_drag_along_the_rim() {
        let mut h = crate::scenario::Harness::new();
        for (id, p) in [
            ("sketch.create", json!({"plane": "XY", "name": "Round"})),
            ("sketch.circle.center", json!({"center": [0, 0], "radius": 10})),
            ("sketch.finish", json!({})),
            ("surface.extrude", json!({"sketch": "Round", "distance": "10 mm", "name": "Pipe", "body_name": "Pipe"})),
        ] {
            h.app.run(id, p).unwrap();
        }
        // The iso view fitted to the tube.
        h.call("ui.view", json!({"view": "home"}));
        h.settle();
        h.app.start("surface.tspline");
        h.settle();
        h.step(&json!({"click": {"handle": "dialog:ui.tspline.start"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:ui.tspline.start:ui.tspline.start_opening"}})).unwrap();
        h.settle();
        let near = |p: Vec3, x: f64, y: f64| (p.x - x).abs() < 0.5 && (p.y - y).abs() < 0.5 && (p.z - 10.0).abs() < 0.5;
        let marks = |h: &crate::scenario::Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::Tspline(k)) => k.marks.clone(),
            _ => Vec::new(),
        };
        let picked = |h: &crate::scenario::Harness| h.app.dialog.as_ref().and_then(|d| d.inputs.first()).map_or(0, |i| i.items.len());
        h.step(&json!({"click": {"world": [10, 0, 10]}})).unwrap();
        h.settle();
        assert_eq!(picked(&h), 1, "one click picks the rim");
        let r = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
        h.step(&json!({"click": {"world": [r, r, 10]}})).unwrap();
        h.settle();
        let m = marks(&h);
        assert_eq!(picked(&h), 1, "a plain click on the picked rim keeps it picked");
        assert!(m.len() == 1 && m[0].1 && near(m[0].0, r, r), "a corner mark where clicked: {m:?}");
        h.step(&json!({"drag": [{"handle": "tspline_fill:mark:0"}, {"world": [-r, r, 10]}], "steps": 8})).unwrap();
        h.settle();
        let m = marks(&h);
        assert!(m.len() == 1 && near(m[0].0, -r, r), "the mark dragged along the rim: {m:?}, {:?}", h.app.status);
        assert_eq!(picked(&h), 1, "a drag picks nothing");
        // The rim cleared takes its marks with it: picked again, it has none.
        crate::dialogs::clear_input(h.app.dialog.as_mut().unwrap(), 0);
        h.settle();
        assert!(picked(&h) == 0 && marks(&h).is_empty(), "no rim, no marks: {:?}", marks(&h));
        h.step(&json!({"click": {"world": [10, 0, 10]}})).unwrap();
        h.settle();
        assert!(picked(&h) == 1 && marks(&h).is_empty(), "the rim picked again starts unmarked: {:?}", marks(&h));
        // Its last mark just taken off, the preview yet to answer, and the rim cleared: that mark
        // is forgotten too, and can't come back on the next rim.
        let d = h.app.dialog.as_mut().unwrap();
        if let Kind::Tspline(k) = &mut d.kind {
            k.dropped = Some(vec![(Vec3::new(r, r, 10.0), true)]);
        }
        crate::dialogs::clear_input(d, 0);
        h.frame();
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Tspline(k)) if k.dropped.is_none()), "no mark kept to put back");
        h.settle();
        h.step(&json!({"click": {"world": [10, 0, 10]}})).unwrap();
        h.settle();
        assert!(picked(&h) == 1 && marks(&h).is_empty(), "the next rim starts unmarked: {:?}", marks(&h));
        h.step(&json!({"click": {"world": [-r, r, 10]}})).unwrap();
        h.settle();
        assert_eq!(marks(&h).len(), 1, "and can be marked again");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "the fill is made: {:?}", h.app.status);
        let id = h.app.session.doc.features.last().map(|f| f.id).unwrap();
        let saved = |h: &crate::scenario::Harness| solidcraft_engine::cmd::tspline_net(&h.app.session, id).unwrap().fill_marks;
        assert!(saved(&h).len() == 1, "the mark saved: {:?}", saved(&h));

        // The cage editor, a free point moved: a plain click on the rim changes nothing; Mark Corner
        // Here in its menu marks it there, one Undo step, and tells of the point put back. The
        // place, (8, -6) on the circle, is off the turns the layout chose, which have a menu of their own.
        let opened = super::saved(&h.app, id);
        open(&mut h.app, id);
        h.settle();
        let e = edit(h.app.dialog.as_ref().unwrap()).unwrap();
        let free = (0..e.net.points.len()).find(|k| !e.net.locked(*k) && !e.net.hidden[*k]).unwrap();
        let p = e.net.points[free];
        h.app.run("surface.tspline.move_points", json!({"feature": id, "points": [[p.x, p.y, p.z]], "by": [0, 0, 1]})).unwrap();
        h.settle();
        let shaped = super::saved(&h.app, id);
        let steps = h.app.session.undo.len();
        h.step(&json!({"click": {"world": [8, -6, 10]}})).unwrap();
        h.settle();
        assert_eq!((super::saved(&h.app, id), h.app.session.undo.len()), (shaped, steps), "a plain click only picks: {:?}", h.app.status);
        h.step(&json!({"click": {"world": [8, -6, 10]}, "button": "right"})).unwrap();
        h.settle();
        h.step(&json!({"click": {"handle": "menu:ui.tsplineRimMarkHere"}})).unwrap();
        h.settle();
        let reset = tr!(h.app, "ui.tspline.rim_marks_reset").to_string();
        assert!(h.app.status.as_ref().is_some_and(|s| format!("{s:?}").contains(&reset)), "says the point is back: {:?}", h.app.status);
        let m = saved(&h);
        assert_eq!(h.app.session.undo.len(), steps + 1, "one Undo step: {:?}", h.app.status);
        assert!(m.len() == 2 && m.iter().any(|q| near(Vec3::new(q.at[0], q.at[1], q.at[2]), 8.0, -6.0)), "a mark where clicked: {m:?}");
        // The first mark dragged along the rim, a free point moved again: the mark is moved, one Undo
        // step, and it tells of the point put back.
        let e = edit(h.app.dialog.as_ref().unwrap()).unwrap();
        let free = (0..e.net.points.len()).find(|k| !e.net.locked(*k) && !e.net.hidden[*k]).unwrap();
        let p = e.net.points[free];
        h.app.run("surface.tspline.move_points", json!({"feature": id, "points": [[p.x, p.y, p.z]], "by": [0, 0, 1]})).unwrap();
        h.settle();
        let steps = h.app.session.undo.len();
        h.app.status = None;
        let first = m.iter().position(|q| near(Vec3::new(q.at[0], q.at[1], q.at[2]), -r, r)).unwrap();
        h.step(&json!({"drag": [{"handle": format!("tspline:fill_mark:{first}")}, {"world": [-r, -r, 10]}], "steps": 8})).unwrap();
        h.settle();
        let m = saved(&h);
        assert_eq!(h.app.session.undo.len(), steps + 1, "one Undo step: {:?}", h.app.status);
        assert!(h.app.status.as_ref().is_some_and(|s| format!("{s:?}").contains(&reset)), "says the point is back: {:?}", h.app.status);
        let at = |q: &solidcraft_engine::schema::surface_tspline::TsplineFillMark| Vec3::new(q.at[0], q.at[1], q.at[2]);
        assert!(m.len() == 2 && m.iter().any(|q| near(at(q), -r, -r)) && !m.iter().any(|q| near(at(q), -r, r)), "moved: {m:?}");
        assert!(h.app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::TsplineEdit(_))), "the editor stays open");

        // The rim's side, a line of it picked: attached to the opening, so its menu offers its
        // continuity, Tangent checked, and never Attach Side or Detach Side. All Sides Continuity
        // changes it, and Cancel puts the fill back as it was opened: its marks and continuity.
        let e = edit_mut(&mut h.app).unwrap();
        let line = e.net.sides.iter().position(Option::is_some).unwrap();
        e.picks.lines = BTreeSet::from([line]);
        let checked = |h: &crate::scenario::Harness, menu: &str| {
            let items = menu_items(&h.app);
            assert!(!items.iter().any(|i| i.id == "ui.tsplineAttach" || i.id == "ui.tsplineDetach"), "a fill's side stays attached");
            let rows = items.into_iter().find(|i| i.id == menu).map(|i| i.children).unwrap_or_default();
            rows.into_iter().filter(|r| r.checked == Some(true)).map(|r| r.id).collect::<Vec<String>>()
        };
        assert_eq!(checked(&h, "ui.tsplineContinuity"), ["ui.tsplineContinuityG1"]);
        assert_eq!(checked(&h, "ui.tsplineAll"), ["ui.tsplineAllG1"]);
        set_all_sides(&mut h.app, &json!({"order": 2}));
        h.settle();
        assert_eq!(checked(&h, "ui.tsplineAll"), ["ui.tsplineAllG2"], "{:?}", h.app.status);
        cancel(&mut h.app);
        assert_eq!(super::saved(&h.app, id), opened, "Cancel puts the fill back: {:?}", h.app.status);
    }
}

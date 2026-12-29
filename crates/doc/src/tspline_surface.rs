//! T-spline Surface (`surface.tspline`, #446): a sheet shaped by a cage of control points, whose
//! squares can be split in four and merged one at a time. The sheet is the control points' own
//! surface, built exactly (`kernel::tspline::sheet`), with no fitting step.
//!
//! What is saved is the T-spline itself, in its own frame ([`Definition::placement`], as a Form
//! keeps its cage): the knot values of its grid lines, the runs of grid edges present on them, and
//! one control point and weight per grid vertex. The maths of the cage is the kernel's, reached
//! through the kernel interface (`kernel::tspline`, kernel-api's `TSplines`), so another kernel can
//! answer it or refuse it; this module holds the saved form, its limits, its frame, and which edit a
//! command asks for.
//!
//! A side of the cage may be attached to a chain of another body's edges ([`Attachment`], saved
//! beside the definition): the kernel makes the side meet the chain, at G0, G1 or G2, and fits the
//! locked rows of the cage again on every rebuild, so the sheet follows the chain. The saved cage
//! keeps the last fit, so a detached side keeps its shape. A side may instead run along sketch
//! curves, planar or 3D ([`AttachTo::Curves`]), found by sketch and curve id on every rebuild and
//! read exactly: at G0 only, since a curve has no faces beside it. An edge of an attached chain
//! may meet the faces beside it at its own order ([`EdgeOrder`]): the side is
//! then tangent along some edges and only touching along others, eased from one to the next.
//!
//! A cage point's weight can be changed ([`Definition::weighted`]), within [`MIN_WEIGHT`] to
//! [`MAX_WEIGHT`]; the hidden frame points take their share so the sheet's edge follows its edge
//! points, and the factors that keep the cage well formed are the kernel's to say
//! ([`Definition::weight_range`]).
//!
//! A cage may be several charts, rectangles of grid lines glued side to side
//! ([`Definition::charts`], [`Definition::joins`]). A cage of
//! one chart saves neither, so it saves exactly as before. Where 3, or 5 and more, charts meet
//! round an inner corner the cage has a star point ([`Definition::stars`]); a polygon start
//! ([`Definition::polygon`]) is one star point with a chart per side round it. A side of such a
//! sheet is a run of chart sides between two corners of the sheet (a polygon's side is two kites'
//! sides): an attachment ties the whole run, and is saved named by the run's lowest chart
//! ([`Definition::sheet_run`]), so each side of the sheet has one name.
//!
//! A cage may start as a fill of an opening ([`Start`]): the kernel lays
//! a cage out for one closed loop of a body's edges (its rim, [`Rim`]), starts it smooth inside
//! and meets the rim at each edge's order, and with Join ([`Sewn`]) sews the sheet into that body,
//! which it then stands in for under its name. What is saved is the absolute cage, as for any
//! T-spline, beside one offset per free point from the start the rim gives: every rebuild works
//! the start out again, so the inside follows the rim when it moves upstream and keeps the user's
//! shaping. A fill saves no attached sides: its sides follow the rim. A cage may instead start as a
//! replacement of a face (`StartKind::Replace`): laid out on the face's loops, fitted to
//! the face, met at its edges and sewn back in its place ([`Sewn::face`], kept by its name), saved
//! and rebuilt the same way, its start fitted to the face on every rebuild.

use serde::{Deserialize, Serialize};
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::tspline::{self as kt, TChart, TJoin, TRun, TSide, TSplineDef, TSplineError};
use solidcraft_kernel::{Body, Construction, Continuity};
use solidcraft_math::vec_geom::{self, Vec3Geom as _};

use crate::construct::NotExact;
use crate::forms::Placement;
use crate::{BodyName, DocError, Position, Result, SketchId};

/// A square of the cage ([`Definition::squares`]): its middle in parameters, the surface's point
/// there and its outline as control point indices.
pub use solidcraft_kernel::tspline::CageSquare as Square;

/// The most spans a new grid may have each way.
pub const MAX_SPANS: usize = 64;
/// The most grid lines a saved T-spline may have each way (refining adds them).
pub const MAX_LINES: usize = 1024;
/// The most control points a saved T-spline may have: the kernel's own limit ([`kt::MAX_POINTS`]).
pub const MAX_POINTS: usize = kt::MAX_POINTS;
/// The most squares one split or merge takes.
pub const MAX_PICKS: usize = 1024;
/// The largest size and coordinate a T-spline takes, in millimetres (a placement's own bound).
pub const MAX_SIZE: f64 = 100_000.0;
/// The degrees a T-spline Surface may have: linear, or cubic with one hidden frame line at each
/// side, whose points follow the cage's edge ([`kt::edge_shares`]).
pub const DEGREES: [usize; 2] = [1, 3];
/// The most points one attached side's chain, or its pins, may list (Patch's own bound).
pub const MAX_CHAIN_PICKS: usize = 10_000;
/// The most charts a cage may have, chart 0 included: the kernel's own limit ([`kt::MAX_CHARTS`]).
pub const MAX_CHARTS: usize = kt::MAX_CHARTS;
/// The most charts round one corner of the cage, a star point's valence: the kernel's own limit
/// ([`kt::MAX_VALENCE`]).
pub const MAX_VALENCE: usize = kt::MAX_VALENCE;
/// The side counts a polygon start takes ([`Definition::polygon`]): a triangle to an octagon, 4
/// being the plain rectangle ([`Definition::flat`]).
pub const SIDES: std::ops::RangeInclusive<usize> = 3..=8;
/// The least weight a cage point may have after an edit, the hidden frame points included: the
/// kernel's own limit ([`kt::MIN_WEIGHT`]).
pub const MIN_WEIGHT: f64 = kt::MIN_WEIGHT;
/// The greatest weight a cage point may have after an edit, as [`MIN_WEIGHT`].
pub const MAX_WEIGHT: f64 = kt::MAX_WEIGHT;

/// A change of picked cage points' weights ([`Definition::weighted`]): each times one factor, or
/// each set.
pub use solidcraft_kernel::tspline::TWeightChange as WeightChange;

/// A side of the cage's parameter rectangle: `s0` is s's first grid line, `s1` its last, `t0` and
/// `t1` the same for t.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Side {
    #[serde(rename = "s0")]
    S0,
    #[serde(rename = "s1")]
    S1,
    #[serde(rename = "t0")]
    T0,
    #[serde(rename = "t1")]
    T1,
}

impl Side {
    /// Every side, in the order the words list them.
    pub const ALL: [Side; 4] = [Side::S0, Side::S1, Side::T0, Side::T1];

    /// The side's word, as saved: `s0`, `s1`, `t0` or `t1`.
    pub fn as_str(self) -> &'static str {
        match self {
            Side::S0 => "s0",
            Side::S1 => "s1",
            Side::T0 => "t0",
            Side::T1 => "t1",
        }
    }

    /// The side a word names (any case), or none.
    pub fn parse(word: &str) -> Option<Side> {
        Side::ALL.into_iter().find(|s| s.as_str().eq_ignore_ascii_case(word.trim()))
    }

    /// The kernel's name for the side.
    pub fn kernel(self) -> TSide {
        match self {
            Side::S0 => TSide::S0,
            Side::S1 => TSide::S1,
            Side::T0 => TSide::T0,
            Side::T1 => TSide::T1,
        }
    }

    /// The degree across the side, of a T-spline of degrees `degree` (along s and t): s0 and s1
    /// are lines of constant s, so the cage leaves them along s; t0 and t1 along t.
    pub fn degree_across(self, degree: [usize; 2]) -> usize {
        match self {
            Side::S0 | Side::S1 => degree[0],
            Side::T0 | Side::T1 => degree[1],
        }
    }

    /// The side the kernel names.
    pub fn from_kernel(side: TSide) -> Side {
        match side {
            TSide::S0 => Side::S0,
            TSide::S1 => Side::S1,
            TSide::T0 => Side::T0,
            TSide::T1 => Side::T1,
        }
    }
}

impl crate::walk::Walk for Side {}

/// An edge of an attached chain with two faces beside it, whose continued face is pinned. The edge
/// is found by its persistent name, as a fillet finds its edges; the face by its name too, or,
/// where the face had none, by the point. The points, in the feature's frame, are where the
/// names are looked for first (they tell apart edges numbered between the same two faces).
/// Edges without a pin continue the face the cage points away from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct FacePin {
    pub edge: Position,
    /// The persistent name of the pinned edge.
    #[serde(default)]
    pub edge_name: String,
    pub face: Position,
    /// The persistent name of the face continued; empty where the face had none, and the point
    /// picks it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub face_name: String,
}

/// An edge of an attached chain of edges that meets the faces beside it at its own order, not the
/// side's: the side is eased from one order
/// to the next over about one cage square, ending on a cage line, so it stays smooth (C2) there.
/// The edge is found by its persistent name, as a pin's edge is, the point (in the feature's frame)
/// where the name is looked for first; so a re-pick or an upstream change that keeps the edge keeps
/// its order on it, and never on another edge. An edge the chain no longer holds loses its order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct EdgeOrder {
    pub edge: Position,
    /// The persistent name of the edge.
    #[serde(default)]
    pub edge_name: String,
    /// How the side meets the faces beside this edge: never the side's own order, which an edge
    /// not listed takes.
    pub order: Continuity,
}

/// A side of the cage tied to a chain ([`AttachTo`]), meeting it at `order`: G0 the chain itself,
/// G1 also the tangent planes of the faces beside it, G2 also their curvature (a chain of a body's
/// edges only: sketch curves have no faces beside them). Saved with the chain's keys in place of
/// `to`, so an attachment to edges saves exactly as before curves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct Attachment {
    pub side: Side,
    /// The chart whose side it is ([`Definition::charts`]): 0, the definition's own grid, unless
    /// the cage has several charts. Saved only when it is not 0. With several charts, the side of
    /// the sheet the chart side lies on is tied, and is saved named by its lowest chart
    /// ([`Definition::sheet_run`]).
    #[serde(default, skip_serializing_if = "is_first")]
    pub chart: usize,
    /// What the side runs along: its keys are saved in the attachment's own (`body`, `edges` and
    /// `edge_names`, or `curves`).
    #[serde(flatten)]
    pub to: AttachTo,
    pub order: Continuity,
    /// Pinned faces of a chain of edges; none for curves.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<FacePin>,
    /// Edges of a chain of edges that meet their faces at their own order, not `order`; none for
    /// curves, and none saved (no key) where every edge takes the side's order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edge_orders: Vec<EdgeOrder>,
    /// How far the side's change of tangent reaches into the sheet ([`Band`]); none saved (no key)
    /// is Spread, at every order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band: Option<Band>,
}

/// How far an attached side's change of tangent (and curvature) reaches into the sheet: saved as a
/// thin band's fraction of the first cell (a number, [`kt::BAND_LEAST`] to [`kt::BAND_MOST`]) or
/// `"spread"`. A thin band's lines are derived on every rebuild, never saved in the cage: outside
/// the band the sheet is the saved cage's shape. Where an edit of the grid leaves a thin band no room
/// beside a star point, the side is built Spread and keeps its choice for when it fits again.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Band {
    /// A thin band of this fraction of the first cell.
    Thin(f64),
    /// The cage's own reach: about two cells in from the side at G1, three at G2.
    Spread(SpreadWord),
}

/// The word a Spread band is saved as: `"spread"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpreadWord {
    Spread,
}

impl Band {
    /// The Spread band.
    pub const SPREAD: Band = Band::Spread(SpreadWord::Spread);

    /// The band as the kernel takes it.
    pub fn kernel(self) -> kt::TBand {
        match self {
            Band::Thin(f) => kt::TBand::Thin(f),
            Band::Spread(_) => kt::TBand::Spread,
        }
    }
}

impl crate::walk::Walk for Band {}

/// What an attached side runs along: a chain of a body's edges, or sketch curves. Saved without a
/// tag, by its keys; read by them ([`AttachTo`]'s `Deserialize`), so a saved attachment with both
/// kinds of keys, or neither, is refused saying so.
#[derive(Clone, Debug, PartialEq, Serialize, solidcraft_derive::Walk)]
#[serde(untagged)]
pub enum AttachTo {
    /// A chain of `body`'s edges. The edges are found on every rebuild by their persistent names
    /// (`edge_names`, one per pick), as a fillet finds its edges, so the side follows any change
    /// that keeps them; a name that finds no edge any more fails the sheet and asks for the side's
    /// edges to be picked again. `edges` are the picks themselves, in the feature's frame: where
    /// each name is looked for first (a name numbered among several edges between the same two
    /// faces is told apart by it), never used in place of a lost name.
    Edges {
        body: BodyName,
        edges: Vec<Position>,
        /// The persistent name of the edge at each pick in `edges` (none read where it is left
        /// out).
        edge_names: Vec<String>,
    },
    /// Sketch curves, planar or 3D, in any order and either way round: the kernel puts them end
    /// to end. Each is found on every rebuild by its sketch and id, so the side follows edits of
    /// the sketch; a curve that is gone fails the sheet, asking for the side's curves to be picked
    /// again. At G0 only.
    Curves { curves: Vec<AttachedCurve> },
}

impl<'de> Deserialize<'de> for AttachTo {
    /// The chain by its keys: `body` and `edges` (and `edge_names`, empty where left out), or
    /// `curves`. Both kinds at once, and neither, are refused in words that say which keys.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error as _;
        #[derive(Deserialize)]
        struct Keys {
            #[serde(default)]
            body: Option<BodyName>,
            #[serde(default)]
            edges: Option<Vec<Position>>,
            #[serde(default)]
            edge_names: Option<Vec<String>>,
            #[serde(default)]
            curves: Option<Vec<AttachedCurve>>,
        }
        let k = Keys::deserialize(d)?;
        let edge_keys = k.body.is_some() || k.edges.is_some() || k.edge_names.is_some();
        match (k.body, k.edges, k.curves) {
            (_, _, Some(_)) if edge_keys => {
                Err(D::Error::custom("an attachment ties a body's edges (`body`, `edges`) or sketch curves (`curves`), not both"))
            }
            (_, _, Some(curves)) => Ok(AttachTo::Curves { curves }),
            (Some(body), Some(edges), None) => Ok(AttachTo::Edges { body, edges, edge_names: k.edge_names.unwrap_or_default() }),
            (None, _, None) if edge_keys => Err(D::Error::custom("an attachment to edges needs `body`, the body whose edges it runs along")),
            (_, None, None) if edge_keys => Err(D::Error::custom("an attachment to edges needs `edges`, points on its chain of edges")),
            _ => Err(D::Error::custom("an attachment needs `body` and `edges` (a chain of a body's edges) or `curves` (sketch curves)")),
        }
    }
}

/// A sketch curve an attached side runs along: curve `curve` of sketch `sketch`, saved as
/// `{"sketch": id, "curve": id}` (a sweep's path names a curve of another sketch so).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct AttachedCurve {
    pub sketch: SketchId,
    pub curve: String,
}

/// How a T-spline Surface's cage started, when not as a flat grid or polygon ([`Start`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartKind {
    /// A fill of an opening: a cage laid out for one closed loop of a
    /// body's edges, started smooth inside it and met at its edges.
    Fill,
    /// A replacement of a face: a cage laid out on the face's loops, fitted to
    /// the face, met at its edges and sewn back into the body in its place ([`Sewn::face`]).
    Replace,
}

/// The opening a fill covers ([`Start::rim`]): the closed loops of `body`'s edges round one
/// opening, its rim and any holes in it (an island in a pocket), which the kernel tells apart by
/// how they nest on every rebuild. The edges are found on every rebuild by their persistent names (`edge_names`, one per
/// pick), as an attached chain's are; the picks, in the feature's frame, are where each name is
/// looked for first, never a stand-in for a lost name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct Rim {
    pub body: BodyName,
    pub edges: Vec<Position>,
    /// The persistent name of the edge at each pick in `edges`.
    #[serde(default)]
    pub edge_names: Vec<String>,
    /// How the fill meets the faces beside every edge without its own order.
    pub order: Continuity,
    /// Edges that meet their faces at their own order, by name, as an attached side's
    /// ([`EdgeOrder`]); none saved where every edge takes `order`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edge_orders: Vec<EdgeOrder>,
    /// Marks on the opening's edges ([`RimCorner`]), each made a vertex of
    /// the layout; none saved where there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub corners: Vec<RimCorner>,
}

/// A mark on an edge of a fill's opening ([`Rim::corners`]): the edge found on every rebuild by its
/// persistent name, the mark at its point nearest `at` (in the feature's frame), made a vertex of
/// the layout of its class.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct RimCorner {
    /// The persistent name of the edge it is on.
    #[serde(default)]
    pub edge_name: String,
    pub at: Position,
    /// What it makes of its place.
    #[serde(rename = "as")]
    pub class: MarkClass,
}

/// What a rim mark makes of its place ([`RimCorner::class`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkClass {
    /// A corner of the layout where the rim turns; where it runs on smoothly, a turn of the grid (a
    /// split point there).
    Corner,
    /// A corner made straight.
    Straight,
}

impl crate::walk::Walk for MarkClass {}

impl MarkClass {
    /// The class as the kernel takes it.
    pub fn kernel(self) -> kt::TMarkClass {
        match self {
            MarkClass::Corner => kt::TMarkClass::Corner,
            MarkClass::Straight => kt::TMarkClass::Straight,
        }
    }
}

impl Rim {
    /// Its names with features renumbered by `features` and bodies renamed by `bodies`, as a copy
    /// renames the names it holds.
    pub fn remap_names(&mut self, features: &std::collections::BTreeMap<u64, u64>, bodies: &std::collections::BTreeMap<String, String>) {
        let marks = self.corners.iter_mut().map(|c| &mut c.edge_name);
        for n in self.edge_names.iter_mut().chain(self.edge_orders.iter_mut().map(|e| &mut e.edge_name)).chain(marks) {
            if !n.is_empty() {
                *n = crate::remap_topology(n, features, bodies);
            }
        }
    }
}

/// How a T-spline Surface's cage started: for a fill, its rim; for a
/// replacement, how it meets the face's neighbours (the face itself is [`Sewn::face`]); the spans
/// it was laid out with, and one offset per free point of the start, in point order. The start is
/// the kernel's, worked out again on every rebuild (a replacement's start fitted to the face); each
/// free point is rebuilt as the start plus its offset, and the locked points are fitted to their
/// edges again. `points` in the definition stay the absolute cage, as for any T-spline. The offsets
/// are in the definition's own frame, as its points are.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    pub kind: StartKind,
    /// A fill's rim; none for a replacement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rim: Option<Rim>,
    /// A replacement's order at every edge without its own; none (not saved) for as the old face
    /// met its neighbours, and for a fill, whose rim holds its orders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Continuity>,
    /// A replacement's edges with their own order, by name ([`EdgeOrder`]); none saved where there
    /// is none, and for a fill.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edge_orders: Vec<EdgeOrder>,
    /// The spans per region side the layout was asked for ([`kt::FILL_SPANS`]).
    pub spans: usize,
    pub offsets: Vec<Vec3>,
}

impl Start {
    /// The body the start's surface is sewn into or made beside: a fill's rim's, a replacement's
    /// sewn body. None for a malformed start (a fill with no rim, a replacement not sewn).
    pub fn target<'a>(&'a self, sewn: Option<&'a Sewn>) -> Option<&'a BodyName> {
        match self.kind {
            StartKind::Fill => self.rim.as_ref().map(|r| &r.body),
            StartKind::Replace => sewn.map(|s| &s.body),
        }
    }

    /// Its names with features renumbered by `features` and bodies renamed by `bodies`, as a copy
    /// renames the names it holds.
    pub fn remap_names(&mut self, features: &std::collections::BTreeMap<u64, u64>, bodies: &std::collections::BTreeMap<String, String>) {
        if let Some(rim) = &mut self.rim {
            rim.remap_names(features, bodies);
        }
        for e in &mut self.edge_orders {
            if !e.edge_name.is_empty() {
                e.edge_name = crate::remap_topology(&e.edge_name, features, bodies);
            }
        }
    }
}

// The offsets are displacements in the definition's own frame, which a move of the feature carries
// with its placement: only the picks and names are walked.
impl crate::walk::Walk for Start {
    fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(crate::walk::RefItem<'a>)) {
        crate::walk::Walk::walk_refs(&self.rim, f);
        crate::walk::Walk::walk_refs(&self.edge_orders, f);
    }
    fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(crate::walk::RefItemMut<'a>)) {
        crate::walk::Walk::walk_refs_mut(&mut self.rim, f);
        crate::walk::Walk::walk_refs_mut(&mut self.edge_orders, f);
    }
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(crate::walk::GeoItem<'a>)) {
        crate::walk::Walk::walk_geometry(&self.rim, f);
        crate::walk::Walk::walk_geometry(&self.edge_orders, f);
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(crate::walk::GeoItemMut<'a>)) {
        crate::walk::Walk::walk_geometry_mut(&mut self.rim, f);
        crate::walk::Walk::walk_geometry_mut(&mut self.edge_orders, f);
    }
}

/// A sheet sewn into a body (Join): the body of a fill's rim, or of a replaced
/// face, which the sewn body takes the place of, under its name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct Sewn {
    pub body: BodyName,
    /// A replacement's face, removed before the sheet is sewn in its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<SewnFace>,
}

/// The face a replacement takes the place of ([`Sewn::face`]): found on every rebuild by its
/// persistent name, the point (in the feature's frame) where the name is looked for first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct SewnFace {
    /// The face's persistent name.
    #[serde(default)]
    pub name: String,
    pub at: crate::FacePick,
}

/// Whether a chart is chart 0, which an attachment does not save.
fn is_first(chart: &usize) -> bool {
    *chart == 0
}

impl Attachment {
    /// Its names with features renumbered by `features` and bodies renamed by `bodies`, as a copy
    /// renames the names it holds. A curve is named by its sketch's id, which the walk renumbers.
    pub fn remap_names(&mut self, features: &std::collections::BTreeMap<u64, u64>, bodies: &std::collections::BTreeMap<String, String>) {
        let edge_names = match &mut self.to {
            AttachTo::Edges { edge_names, .. } => Some(edge_names),
            AttachTo::Curves { .. } => None,
        };
        let pins = self.pins.iter_mut().flat_map(|p| [&mut p.edge_name, &mut p.face_name]);
        for n in edge_names.into_iter().flatten().chain(pins).chain(self.edge_orders.iter_mut().map(|e| &mut e.edge_name)) {
            if !n.is_empty() {
                *n = crate::remap_topology(n, features, bodies);
            }
        }
    }

    /// The body whose edges the side runs along; none for curves.
    pub fn body(&self) -> Option<&BodyName> {
        match &self.to {
            AttachTo::Edges { body, .. } => Some(body),
            AttachTo::Curves { .. } => None,
        }
    }

    /// The highest order along the side: its own, or an edge's above it. The cage is refined for
    /// it next to the side, as the kernel refines it.
    pub fn top_order(&self) -> Continuity {
        self.edge_orders.iter().map(|e| e.order).fold(self.order, Continuity::max)
    }

    /// The order of the chain's edge named `edge_name`: its own, else the side's.
    pub fn edge_order(&self, edge_name: &str) -> Continuity {
        self.edge_orders.iter().find(|e| e.edge_name == edge_name).map_or(self.order, |e| e.order)
    }
}

/// The edge of `b` at `at` (its index among `b`'s edges): the one a blend takes there, as the
/// chain's picks are named ([`crate::edge_names_for`]).
fn edge_at(b: &crate::ModelBody, at: Vec3) -> Option<usize> {
    solidcraft_kernel::blend_edges(&b.body, &[at]).ok().and_then(|e| e.first().copied())
}

/// Each pick of a chain of `b`'s edges as the edge its saved name finds (as [`found_on`] finds
/// it); `None` where the name finds none.
fn chain_edge_indices(b: &crate::ModelBody, edges: &[Position], edge_names: &[String]) -> Vec<Option<usize>> {
    edges.iter().zip(edge_names).map(|(p, n)| crate::naming::locate_edge(b, n, p.0).ok().map(|h| h.edge)).collect()
}

/// `a`'s per-edge orders tied to its chain of `b`'s edges by edge, not by the words of a name: each
/// found as its edge is now (by its saved name; by its point only where it has none yet) and given the chain's
/// own name for that edge, so a name derived again after an upstream change never parts an order
/// from its edge. An order whose edge is gone or on no edge of the chain (a re-pick left it out), or at the side's own
/// order, is dropped; of two on one edge, the later is kept.
fn tie_edge_orders(b: &crate::ModelBody, a: &mut Attachment) {
    let AttachTo::Edges { edges, edge_names, .. } = &a.to else {
        a.edge_orders.clear();
        return;
    };
    let chain = chain_edge_indices(b, edges, edge_names);
    let mut kept: Vec<EdgeOrder> = Vec::with_capacity(a.edge_orders.len());
    for own in a.edge_orders.iter().filter(|e| e.order != a.order) {
        let found = if own.edge_name.is_empty() {
            edge_at(b, own.edge.0)
        } else {
            crate::naming::locate_edge(b, &own.edge_name, own.edge.0).ok().map(|h| h.edge)
        };
        let Some(k) = found.and_then(|i| chain.iter().position(|c| *c == Some(i))) else { continue };
        let Some(name) = edge_names.get(k) else { continue };
        kept.retain(|e| e.edge_name != *name);
        kept.push(EdgeOrder { edge_name: name.clone(), ..own.clone() });
    }
    a.edge_orders = kept;
}

/// What a side whose edge names are missing or lost is told.
const PICK_AGAIN: &str = "pick the side's edges again (surface.tspline.attach with `edges`)";

/// What `side`, attached to `body`, is told when the model before the T-spline has no such body:
/// the body may be made after the T-spline now (its feature moved below it, or the T-spline moved
/// above it), which is all the document can tell; it never moves a feature itself. An unknown
/// name, as before, so the certified run is not tried for it.
fn not_before(side: &str, body: &BodyName) -> DocError {
    DocError::Unknown(format!(
        "body `{body}` for {side}: it isn't in the model before this T-spline (it may now be made later in the timeline). Tip: move the T-spline after the feature that makes `{body}` in the timeline, or detach {side}"
    ))
}

/// What `side`, attached to curves of `sketch`, is told when the model before the T-spline has no
/// such sketch, as [`not_before`] says it of a body.
fn not_before_sketch(side: &str, sketch: &str) -> DocError {
    DocError::Unknown(format!(
        "sketch `{sketch}` for {side}: it isn't in the model before this T-spline (it may now be made later in the timeline). Tip: move the T-spline after `{sketch}` in the timeline, or detach {side}"
    ))
}

/// What a side tied to sketch curves (chart `chart`'s side `side`) is told when asked for Tangent
/// or Curvature.
pub fn curves_touch_only(chart: usize, side: Side) -> String {
    format!(
        "{} is attached to sketch curves, which have no faces beside them: Tangent and Curvature need a body's edges. Tip: keep Touch, or attach the side to the edges of a surface along the curve.",
        kt::sentence(&side_name(chart, side))
    )
}

/// `x` as a message shows a number: to 3 decimals, without trailing zeros.
fn rounded(x: f64) -> String {
    let shown = format!("{x:.3}");
    let shown = shown.trim_end_matches('0').trim_end_matches('.');
    if shown == "-0" { "0".into() } else { shown.into() }
}

/// How a message names sketch `sketch`: by its feature's name, else its id.
fn sketch_label(doc: &crate::Document, sketch: SketchId) -> String {
    doc.feature(sketch.0).map_or_else(|| format!("sketch {}", sketch.0), |f| f.name.clone())
}

/// Why `side`'s curve `curve` (named `label`, of the sketch named `sketch`) has no exact form for
/// a side to follow, with the tip; a curve that is gone asks for the side's curves again.
fn not_exact(side: &str, label: &str, sketch: &str, curve: &str, why: NotExact) -> DocError {
    let label = kt::sentence(label);
    match why {
        NotExact::Missing => DocError::reselect(format!("{side}'s curve {curve} of {sketch}")),
        NotExact::Brush => invalid(format!("{label} is a brush stroke, which a side doesn't follow. Tip: draw a 3D spline along it.")),
        NotExact::Points => invalid(format!(
            "{label} is known only as points (projected onto a face, or an iso curve), so a side can't follow it exactly. Tip: attach to the face's edges, or draw a 3D spline along it."
        )),
        NotExact::Degree => invalid(format!("{label} has no exact form here (a degree above 9). Tip: lower its degree.")),
        NotExact::Intersection => {
            invalid(format!("{label} is a traced intersection curve, which has no exact spline form. Tip: attach to an edge of the face it lies on."))
        }
    }
}

/// The sketch curves `curves` of `side`, read exactly in `st` (the model just before the feature),
/// each sketch mapped into component `component`'s frame, where the sheet is built, as a sweep
/// reads its path; each labelled for the kernel's refusals. A sketch not in `st` is refused with
/// the timeline tip, a curve that is gone asks for the side's curves again, and one with no exact
/// form says why.
fn side_curves(doc: &crate::Document, st: &crate::ModelState, component: u64, side: &str, curves: &[AttachedCurve]) -> Result<Vec<kt::TCurve>> {
    let mut out = Vec::with_capacity(curves.len());
    for c in curves {
        // A deleted sketch leaves the sheet (`FeatureKind::deleted_with_sketches`): the side asks
        // for its curves again, as for a deleted curve.
        if doc.feature(c.sketch.0).is_none() {
            return Err(DocError::reselect(format!("{side}'s curve {} of deleted sketch {}", c.curve, c.sketch.0)));
        }
        let sketch = sketch_label(doc, c.sketch);
        let solved = st.sketch(c.sketch.0).ok_or_else(|| not_before_sketch(side, &sketch))?;
        let mapped = crate::eval::path_in_frame(doc, solved, component)?;
        let label = format!("curve `{}` of {sketch}", c.curve);
        let pieces = crate::construct::exact_sketch_curve(&mapped, &c.curve)?.map_err(|why| not_exact(side, &label, &sketch, &c.curve, why))?;
        out.push(kt::TCurve { label, pieces });
    }
    Ok(out)
}

/// `attached` with every name it lacks given: each pick's edge name, each pin's edge and face
/// names, and each per-edge order's edge name, from the target bodies as component `component`
/// sees them in `st` (the model just before the feature). Names it has are kept: an order-only
/// change keeps the chain it named. A per-edge order on an edge the chain no longer names, or equal
/// to the side's order, is dropped ([`EdgeOrder`]). A side along sketch curves is named by its
/// sketches and curve ids already: its curves are only read, so one that is gone, in a later sketch
/// or not exact is refused here.
pub fn named(doc: &crate::Document, st: &crate::ModelState, component: u64, attached: &[Attachment]) -> Result<Vec<Attachment>> {
    let shown = crate::state_in_frame(doc, st, component)?;
    let mut out = attached.to_vec();
    for a in &mut out {
        let side = side_name(a.chart, a.side);
        let (name, edges, edge_names) = match &mut a.to {
            AttachTo::Edges { body, edges, edge_names } => (body, edges, edge_names),
            AttachTo::Curves { curves } => {
                side_curves(doc, st, component, &side, curves)?;
                continue;
            }
        };
        let b = shown.body(name).ok_or_else(|| not_before(&side, name))?;
        // Named as a fillet names its edges: the edge the kernel finds at each pick.
        let body = Some(name.clone());
        if edge_names.len() != edges.len() || edge_names.iter().any(String::is_empty) {
            *edge_names = crate::eval::own_edge_names_for(&shown, &body, &crate::plain(edges.as_slice()));
        }
        if edge_names.len() != edges.len() || edge_names.iter().any(String::is_empty) {
            return Err(invalid(format!("{side}: a point of `edges` is on no edge of body `{name}`")));
        }
        for pin in &mut a.pins {
            if pin.edge_name.is_empty() {
                pin.edge_name = crate::eval::own_edge_names_for(&shown, &body, &[pin.edge.0]).into_iter().next().unwrap_or_default();
            }
            if pin.edge_name.is_empty() {
                return Err(invalid(format!("{side}: a pinned edge is on no edge of body `{name}`")));
            }
            if pin.face_name.is_empty() {
                pin.face_name = crate::naming::face_name_at_body(b, pin.face.0).unwrap_or_default();
            }
        }
        // Each per-edge order on the chain's own edge, by its name there. An order on an edge the
        // chain no longer holds (a re-pick), or equal to the side's (an order change), means
        // nothing: it is dropped, so it is never found on another edge.
        tie_edge_orders(b, a);
    }
    Ok(out)
}

/// `attached` as found in `shown` (the model as the feature's component sees it): each pick moved
/// onto the edge its name finds now, and each pin onto its named edge and face. A name that finds
/// nothing fails, asking for the side's edges to be picked again: the saved points never stand in
/// for it. Each per-edge order's edge is found by its name too. A side along sketch curves is kept
/// as it is: its curves are read where the sheet is built ([`build_attached`]).
fn found_on(shown: &crate::ModelState, attached: &[Attachment]) -> Result<Vec<Attachment>> {
    let mut out = Vec::with_capacity(attached.len());
    for a in attached {
        let side = side_name(a.chart, a.side);
        let AttachTo::Edges { body, edges: picks, edge_names } = &a.to else {
            out.push(a.clone());
            continue;
        };
        let b = shown.body(body).ok_or_else(|| not_before(&side, body))?;
        let on_edge = |name: &str, near: Position| -> Result<Position> {
            if name.is_empty() {
                return Err(invalid(format!("{side}'s edges have no names: {PICK_AGAIN}")));
            }
            crate::naming::locate_edge(b, name, near.0)
                .map(|hit| Position(hit.point))
                .map_err(|_| DocError::reselect(format!("{side}'s edge {name}")))
        };
        if edge_names.len() != picks.len() {
            return Err(invalid(format!("{side} has {} edge names for {} picks: {PICK_AGAIN}", edge_names.len(), picks.len())));
        }
        let edges = picks.iter().zip(edge_names).map(|(p, n)| on_edge(n, *p)).collect::<Result<Vec<Position>>>()?;
        let mut pins = Vec::with_capacity(a.pins.len());
        for pin in &a.pins {
            let edge = on_edge(&pin.edge_name, pin.edge)?;
            let face = if pin.face_name.is_empty() {
                pin.face
            } else {
                crate::naming::face_pick_on_body(shown, body, &pin.face_name, pin.face.0)
                    .map(|(_, at)| Position(at))
                    .ok_or_else(|| DocError::reselect(format!("{side}'s pinned face {}", pin.face_name)))?
            };
            pins.push(FacePin { edge, face, ..pin.clone() });
        }
        let edge_orders =
            a.edge_orders.iter().map(|e| Ok(EdgeOrder { edge: on_edge(&e.edge_name, e.edge)?, ..e.clone() })).collect::<Result<Vec<EdgeOrder>>>()?;
        out.push(Attachment { to: AttachTo::Edges { body: body.clone(), edges, edge_names: edge_names.clone() }, pins, edge_orders, ..a.clone() });
    }
    Ok(out)
}

/// [`found_on`] in `st` (the model just before the feature), as component `component` sees it:
/// the attachments with their picks where their names find their edges now.
pub fn found(doc: &crate::Document, st: &crate::ModelState, component: u64, attached: &[Attachment]) -> Result<Vec<Attachment>> {
    let shown = crate::state_in_frame(doc, st, component)?;
    found_on(&shown, attached)
}

/// The sides `attached` ties and their orders, as the kernel takes them: `(chart, side, order)`,
/// each side at its highest order ([`Attachment::top_order`]), which sets the rows its rule refines
/// and locks.
pub fn sides(attached: &[Attachment]) -> Vec<(usize, TSide, Continuity)> {
    attached.iter().map(|a| (a.chart, a.side.kernel(), a.top_order())).collect()
}

/// The sides of `attached` whose thin band does not fit the grid beside them, so the build made them
/// Spread: `seams` are the build's, one per attachment in the same order.
pub fn unfit_bands<'a>(attached: &'a [Attachment], seams: &[kt::TSeam]) -> Vec<&'a Attachment> {
    attached
        .iter()
        .zip(seams)
        .filter(|(a, m)| matches!(a.band, Some(Band::Thin(_))) && a.top_order() > Continuity::G0 && m.band.is_none())
        .map(|(a, _)| a)
        .collect()
}

/// What to do about a thin band that does not fit the grid.
pub const BAND_ROOM: &str = "Tip: split the squares beside the edge or round the star point near it first, or use Spread.";

/// The note an attached sheet's result carries: [`seam_note`], then one for each side whose saved
/// thin band has no room on the grid ([`unfit_bands`]). None when there is nothing to say.
pub fn attached_note(attached: &[Attachment], seams: &[kt::TSeam]) -> Option<String> {
    let unfit = unfit_bands(attached, seams);
    let bands = (!unfit.is_empty()).then(|| {
        let sides: Vec<String> = unfit.iter().map(|a| side_name(a.chart, a.side)).collect();
        format!("no room for the thin continuity band of {} on this grid, so it is spread until there is. {BAND_ROOM}", sides.join(" and "))
    });
    let parts: Vec<String> = seam_note(seams).into_iter().chain(bands).collect();
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// How a side is named in a message: `side t0` on chart 0, as before charts, and `side t1 of chart
/// 2` on another.
pub fn side_name(chart: usize, side: Side) -> String {
    match chart {
        0 => format!("side {}", side.as_str()),
        _ => format!("side {} of chart {chart}", side.as_str()),
    }
}

/// A merge's squares: 1 to [`MAX_PICKS`] (two or more, but in a star point's rings, which the
/// kernel says).
fn check_picks(squares: &[(usize, [f64; 2])]) -> Result<()> {
    if squares.is_empty() || squares.len() > MAX_PICKS {
        return Err(invalid(format!("merge 1 to {MAX_PICKS} squares at once (two or more, but in a star point's rings)")));
    }
    Ok(())
}

/// Refuse attachments `definition` cannot take before any of them is built: more attachments than
/// its charts have sides (a bound on the work before the kernel is asked), a chart the cage does
/// not have, an empty or oversized chain, a point that is not finite, an order the kernel does not
/// build, G1 or G2 on a side the cage is linear across ([`Side::degree_across`]), and a side of the
/// sheet attached twice: under one name, or, on a cage of several charts, under two names of one
/// run ([`Definition::sheet_run`]), which also refuses a name that is no side of the sheet. So each
/// side of the sheet is attached at most once, the exact limit.
fn check_attached(attached: &[Attachment], definition: &Definition) -> Result<()> {
    let charts = definition.chart_count();
    if attached.len() > Side::ALL.len().saturating_mul(charts) {
        return Err(invalid(format!(
            "{} attachments, more than the T-spline's {charts} chart(s) have sides (four each): each side of the sheet attaches once",
            attached.len()
        )));
    }
    for (k, a) in attached.iter().enumerate() {
        let side = side_name(a.chart, a.side);
        if a.chart >= charts {
            return Err(invalid(format!("{side}: the T-spline has no chart {}", a.chart)));
        }
        if attached.iter().take(k).any(|b| b.side == a.side && b.chart == a.chart) {
            return Err(invalid(format!("{side} is attached twice")));
        }
        match &a.to {
            AttachTo::Edges { edges, edge_names, .. } => {
                if edges.is_empty() || edges.len() > MAX_CHAIN_PICKS {
                    return Err(invalid(format!("{side}'s chain must be picked by 1 to {MAX_CHAIN_PICKS} points on its edges")));
                }
                if a.pins.len() > MAX_CHAIN_PICKS {
                    return Err(invalid(format!("{side} has more than {MAX_CHAIN_PICKS} pinned faces")));
                }
                if edges.iter().chain(a.pins.iter().flat_map(|p| [&p.edge, &p.face])).any(|p| !p.is_finite()) {
                    return Err(invalid(format!("{side}'s picks must be finite points")));
                }
                if edge_names.len() > edges.len() {
                    return Err(invalid(format!("{side} has more edge names than picks")));
                }
                if a.edge_orders.len() > edges.len() {
                    return Err(invalid(format!("{side} gives more edges their own order than its chain has picks")));
                }
                if a.edge_orders.iter().any(|e| !e.edge.is_finite()) {
                    return Err(invalid(format!("{side}'s picks must be finite points")));
                }
                if let Some(e) = a
                    .edge_orders
                    .iter()
                    .enumerate()
                    .find_map(|(k, e)| (!e.edge_name.is_empty() && a.edge_orders.iter().take(k).any(|d| d.edge_name == e.edge_name)).then_some(e))
                {
                    return Err(invalid(format!("{side} gives edge {} two orders: give each edge one", e.edge_name)));
                }
            }
            AttachTo::Curves { curves } => {
                if curves.is_empty() || curves.len() > MAX_CHAIN_PICKS {
                    return Err(invalid(format!("{side} must run along 1 to {MAX_CHAIN_PICKS} sketch curves")));
                }
                if !a.pins.is_empty() {
                    return Err(invalid(format!("{side} runs along sketch curves, which have no faces to pin")));
                }
                if a.top_order() > Continuity::G0 {
                    return Err(invalid(curves_touch_only(a.chart, a.side)));
                }
                if !a.edge_orders.is_empty() {
                    return Err(invalid(format!("{side} runs along sketch curves, which take the side's one order")));
                }
                if let Some(c) = curves.iter().enumerate().find_map(|(k, c)| curves.iter().take(k).any(|d| d == c).then_some(c)) {
                    return Err(invalid(format!("{side} names curve `{}` of sketch {} twice: pick each curve once", c.curve, c.sketch.0)));
                }
            }
        }
        if let Some(Band::Thin(f)) = a.band
            && !(f.is_finite() && (kt::BAND_LEAST..=kt::BAND_MOST).contains(&f))
        {
            return Err(invalid(format!("{side}: a thin band is {} to {} of the first cell, not {f}", kt::BAND_LEAST, kt::BAND_MOST)));
        }
        if a.top_order() > Continuity::G0 && a.side.degree_across(definition.degree) == 1 {
            return Err(invalid(format!(
                "{side}: a side the T-spline is linear across attaches at G0 only; one it is cubic across also attaches at G1 and G2"
            )));
        }
        for order in std::iter::once(a.order).chain(a.edge_orders.iter().map(|e| e.order)) {
            takes_order(&side, order)?;
        }
    }
    // Two names of one side of the sheet: the kernel would refuse them too, but only as a bad
    // argument once the sheet is being built.
    if definition.is_atlas() && attached.len() > 1 {
        let runs = definition.runs_of(attached)?.into_iter().collect::<Result<Vec<(usize, Side)>>>()?;
        for (k, (a, run)) in attached.iter().zip(&runs).enumerate() {
            if let Some((b, _)) = attached.iter().zip(&runs).take(k).find(|(_, r)| *r == run) {
                return Err(invalid(format!(
                    "{} and {} are one side of the sheet ({}), attached twice",
                    side_name(b.chart, b.side),
                    side_name(a.chart, a.side),
                    side_name(run.0, run.1)
                )));
            }
        }
    }
    Ok(())
}

/// The sheet of a T-spline Surface with attached sides, built in `st` (the model just before the
/// feature) as component `component` sees it: each target body found where it is shown from
/// there, as a blend finds its rims, each chain's edges and pins found by their names
/// ([`found`]), each side's sketch curves read exactly where their sketches are shown from there,
/// and the T-spline placed in the same frame.
pub fn build_attached(
    doc: &crate::Document,
    st: &crate::ModelState,
    component: u64,
    definition: &Definition,
    attached: &[Attachment],
) -> Result<kt::TAttached<Body>> {
    check_attached(attached, definition)?;
    let shown = crate::state_in_frame(doc, st, component)?;
    let attached = found_on(&shown, attached)?;
    let mut chains: Vec<Chain<'_>> = Vec::with_capacity(attached.len());
    for a in &attached {
        let side = side_name(a.chart, a.side);
        chains.push(match &a.to {
            AttachTo::Edges { body, .. } => Chain::Body(&shown.body(body).ok_or_else(|| not_before(&side, body))?.body),
            AttachTo::Curves { curves } => Chain::Curves(side_curves(doc, st, component, &side, curves)?),
        });
    }
    definition.attached_sheet(&attached, chains)
}

/// How a message names a fill's rim.
const RIM: &str = "the fill's rim";

/// What a fill is told when the model before it has no body `body` for its rim: the body may be
/// made after the fill now, which is all the document can tell; it never moves a feature itself.
fn rim_not_before(body: &BodyName) -> DocError {
    DocError::Unknown(format!(
        "body `{body}` for the fill's rim: it isn't in the model before this T-spline (it may now be made later in the timeline). Tip: move the T-spline after the feature that makes `{body}` in the timeline, or fill the opening again"
    ))
}

/// What a rim whose edge names are missing or lost is told.
const PICK_RIM_AGAIN: &str = "pick the edges round the opening again (surface.tspline.fill)";

/// How a message names a replaced face.
const FACE: &str = "the replaced face";

/// What a replacement is told when the model before it has no body `body` for its face, as
/// [`rim_not_before`] tells a fill.
fn face_not_before(body: &BodyName) -> DocError {
    DocError::Unknown(format!(
        "body `{body}` for the replaced face: it isn't in the model before this T-spline (it may now be made later in the timeline). Tip: move the T-spline after the feature that makes `{body}` in the timeline, or replace the face again"
    ))
}

/// Refuse edges with their own orders `orders` of `what` (a fill's rim, a replaced face) before
/// anything is built: more than [`MAX_CHAIN_PICKS`], a point that is not finite, and an edge given
/// two orders (named, or told by its point while it has no name).
fn check_orders(feature: &str, what: &str, orders: &[EdgeOrder]) -> Result<()> {
    if orders.len() > MAX_CHAIN_PICKS {
        return Err(invalid(format!("{feature}: {what} gives more than {MAX_CHAIN_PICKS} edges their own order")));
    }
    if orders.iter().any(|e| !e.edge.is_finite()) {
        return Err(invalid(format!("{feature}: {what}'s picks must be finite points")));
    }
    if let Some(e) = orders.iter().enumerate().find_map(|(k, e)| orders.iter().take(k).any(|d| d.edge_name == e.edge_name).then_some(e)) {
        // An order not named yet is told by its point.
        let edge = if e.edge_name.is_empty() { format!("at {:?}", e.edge.0) } else { e.edge_name.clone() };
        return Err(invalid(format!("{feature}: {what} gives edge {edge} two orders: give each edge one")));
    }
    Ok(())
}

/// Refuse a fill's or replacement's saved start before anything is built: the spans, the degrees,
/// offsets that are not finite or more than the cage has points; for a fill its rim (the picks' and
/// names' counts and bounds, an edge given two orders, a linear cage at Tangent or Curvature) and a
/// sewn body that is not the rim's; for a replacement its face (sewn, by name) and its orders.
/// `feature` names the feature in a refusal of malformed saved data.
fn check_start(feature: &str, definition: &Definition, start: &Start, sewn: Option<&Sewn>) -> Result<()> {
    if !kt::FILL_SPANS.contains(&start.spans) {
        return Err(invalid(format!(
            "{feature}: a fill is laid out with {} to {} spans, not {}",
            kt::FILL_SPANS.start(),
            kt::FILL_SPANS.end(),
            start.spans
        )));
    }
    if definition.degree[0] != definition.degree[1] {
        return Err(invalid(format!("{feature}: a fill's cage has one degree both ways, not {:?}", definition.degree)));
    }
    // One offset per free point: the kernel checks the exact count against its start; more than
    // the cage has points is malformed whatever the start.
    if start.offsets.len() > definition.points.len() || start.offsets.iter().any(|o| !o.is_finite()) {
        return Err(invalid(format!(
            "{feature}: the saved fill is malformed: {} offsets for a cage of {} points",
            start.offsets.len(),
            definition.points.len()
        )));
    }
    let linear = definition.degree[0] == 1;
    match start.kind {
        StartKind::Fill => {
            let Some(rim) = &start.rim else { return Err(invalid(format!("{feature}: the saved fill has no rim: it is malformed"))) };
            if start.order.is_some() || !start.edge_orders.is_empty() || sewn.is_some_and(|s| s.face.is_some()) {
                return Err(invalid(format!("{feature}: the saved fill carries a replacement's face or orders: it is malformed")));
            }
            if rim.edges.is_empty() || rim.edges.len() > MAX_CHAIN_PICKS {
                return Err(invalid(format!("{feature}: {RIM} must be picked by 1 to {MAX_CHAIN_PICKS} points on its edges")));
            }
            if rim.edges.iter().any(|p| !p.is_finite()) {
                return Err(invalid(format!("{feature}: {RIM}'s picks must be finite points")));
            }
            if rim.edge_names.len() > rim.edges.len() || rim.edge_orders.len() > rim.edges.len() {
                return Err(invalid(format!("{feature}: {RIM} has more names or orders than picks")));
            }
            check_orders(feature, RIM, &rim.edge_orders)?;
            if rim.corners.len() > MAX_CHAIN_PICKS || rim.corners.iter().any(|c| !c.at.is_finite()) {
                return Err(invalid(format!("{feature}: {RIM}'s marks must be at most {MAX_CHAIN_PICKS} finite points")));
            }
            let top = rim.edge_orders.iter().map(|e| e.order).fold(rim.order, Continuity::max);
            if top > Continuity::G0 && linear {
                return Err(invalid(format!("{feature}: a linear fill meets its rim at Touch (g0) only; a cubic one also at Tangent and Curvature")));
            }
            for order in std::iter::once(rim.order).chain(rim.edge_orders.iter().map(|e| e.order)) {
                takes_order(&format!("{feature}: {RIM}"), order)?;
            }
            if let Some(s) = sewn
                && s.body != rim.body
            {
                return Err(invalid(format!("{feature}: the fill is sewn into `{}`, but its rim is on `{}`", s.body, rim.body)));
            }
        }
        StartKind::Replace => {
            if start.rim.is_some() {
                return Err(invalid(format!("{feature}: the saved replacement carries a fill's rim: it is malformed")));
            }
            let Some(face) = sewn.and_then(|s| s.face.as_ref()) else {
                return Err(invalid(format!("{feature}: the saved replacement names no face: it is malformed")));
            };
            if !face.at.is_finite() {
                return Err(invalid(format!("{feature}: {FACE}'s pick must be a finite point")));
            }
            check_orders(feature, FACE, &start.edge_orders)?;
            // A linear cage meets the face's neighbours at Touch only, which "as the old face" may
            // not be: it is asked for outright.
            let orders: Vec<Continuity> = start.order.into_iter().chain(start.edge_orders.iter().map(|e| e.order)).collect();
            if linear && (start.order != Some(Continuity::G0) || orders.iter().any(|o| *o > Continuity::G0)) {
                return Err(invalid(format!("{feature}: a linear replacement meets the face's neighbours at Touch (g0) only, asked for outright")));
            }
            for order in orders {
                takes_order(&format!("{feature}: {FACE}"), order)?;
            }
        }
    }
    Ok(())
}

/// How to pick again a reference a T-spline Surface lost: its form shows no field for its edges or
/// its face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LostTip {
    Side,
    Fill,
    Replace,
}

impl LostTip {
    /// The tip for a lost reference, as this module names it in `DocError::reselect`. `None` for
    /// any other feature's.
    pub fn of(reference: &str) -> Option<Self> {
        if reference.starts_with(RIM) {
            return Some(Self::Fill);
        }
        if reference.starts_with(FACE) {
            return Some(Self::Replace);
        }
        let side = reference.strip_prefix("side ")?;
        ["s0", "s1", "t0", "t1"]
            .iter()
            .any(|name| side.strip_prefix(name).is_some_and(|rest| rest.starts_with("'s ") || rest.starts_with(" of chart ")))
            .then_some(Self::Side)
    }

    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::Side => "edit the T-spline, right-click the side, choose Detach Side, then Attach Side and pick again",
            Self::Fill => "delete this fill and fill the opening again",
            Self::Replace => "delete this feature and replace the face again",
        }
    }
}

/// How far apart, in mm, a mark and an edge are one place: the kernel's working tolerance.
const SAME_POINT: f64 = 1e-5;

/// `rim` with every name it lacks given, from its body as the feature's component sees it in
/// `shown`: each pick's edge name and each own order's, the orders tied to the rim's own names for their
/// edges (an order on no edge of the rim, or at the rim's order, is dropped), as [`named`] names an
/// attached chain.
fn named_rim(shown: &crate::ModelState, rim: &Rim) -> Result<Rim> {
    let b = shown.body(&rim.body).ok_or_else(|| DocError::Unknown(format!("body `{}`", rim.body)))?;
    let mut out = rim.clone();
    if out.edge_names.len() != out.edges.len() || out.edge_names.iter().any(String::is_empty) {
        out.edge_names = crate::eval::own_edge_names_for(shown, &Some(rim.body.clone()), &crate::plain(out.edges.as_slice()));
    }
    if out.edge_names.len() != out.edges.len() || out.edge_names.iter().any(String::is_empty) {
        return Err(invalid(format!("a point of {RIM} is on no edge of body `{}`", rim.body)));
    }
    let chain = chain_edge_indices(b, &out.edges, &out.edge_names);
    let mut kept: Vec<EdgeOrder> = Vec::with_capacity(out.edge_orders.len());
    for own in out.edge_orders.iter().filter(|e| e.order != rim.order) {
        let found = if own.edge_name.is_empty() {
            edge_at(b, own.edge.0)
        } else {
            crate::naming::locate_edge(b, &own.edge_name, own.edge.0).ok().map(|h| h.edge)
        };
        let Some(k) = found.and_then(|i| chain.iter().position(|c| *c == Some(i))) else { continue };
        let Some(name) = out.edge_names.get(k) else { continue };
        kept.retain(|e| e.edge_name != *name);
        kept.push(EdgeOrder { edge_name: name.clone(), ..own.clone() });
    }
    out.edge_orders = kept;
    // Each mark named by the rim's edge through its point (at a vertex an edge off the rim, a tube's
    // seam, is as near, and would carry the mark off the rim when the body changes); else by the
    // edge at its point, as the picks are.
    for c in &mut out.corners {
        if c.edge_name.is_empty() {
            let through = |name: &&String| crate::naming::locate_edge(b, name, c.at.0).is_ok_and(|h| h.point.dist(c.at.0) <= SAME_POINT);
            c.edge_name = out.edge_names.iter().find(through).cloned().unwrap_or_default();
        }
        if c.edge_name.is_empty() {
            c.edge_name = crate::eval::own_edge_names_for(shown, &Some(rim.body.clone()), &[c.at.0]).into_iter().next().unwrap_or_default();
        }
        if c.edge_name.is_empty() {
            return Err(invalid(format!("a mark of {RIM} is on no edge of body `{}`", rim.body)));
        }
    }
    Ok(out)
}

/// The kernel's fill call for `rim` on its body `b` (as the feature's component sees it): the picks
/// where their names find their edges now, each own order on the pick whose edge it names, and
/// `saved` the cage and offsets to build again (none for a new fill). A name that finds no edge
/// asks for the rim to be picked again.
fn rim_fill<'a>(
    b: &'a crate::ModelBody,
    rim: &Rim,
    spans: usize,
    degree: usize,
    join: bool,
    saved: Option<kt::TFillSaved<'a>>,
) -> Result<kt::TFill<'a, Body>> {
    if rim.edge_names.len() != rim.edges.len() {
        return Err(invalid(format!("{RIM} has {} edge names for {} picks: {PICK_RIM_AGAIN}", rim.edge_names.len(), rim.edges.len())));
    }
    let mut edges: Vec<Vec3> = Vec::with_capacity(rim.edges.len());
    for (p, name) in rim.edges.iter().zip(&rim.edge_names) {
        if name.is_empty() {
            return Err(invalid(format!("{RIM}'s edges have no names: {PICK_RIM_AGAIN}")));
        }
        let hit = crate::naming::locate_edge(b, name, p.0).map_err(|_| DocError::reselect(format!("{RIM}'s edge {name}")))?;
        edges.push(hit.point);
    }
    let mut orders: Vec<(usize, Continuity)> = Vec::with_capacity(rim.edge_orders.len());
    for own in &rim.edge_orders {
        let Some(k) = rim.edge_names.iter().position(|n| *n == own.edge_name) else { continue };
        orders.push((k, own.order));
    }
    // Each mark on its named edge, at the edge's point nearest where it was put.
    let mut marks: Vec<kt::TRimMark> = Vec::with_capacity(rim.corners.len());
    for c in &rim.corners {
        if c.edge_name.is_empty() {
            return Err(invalid(format!("{RIM}'s marks have no names: mark them again")));
        }
        let hit =
            crate::naming::locate_edge(b, &c.edge_name, c.at.0).map_err(|_| DocError::reselect(format!("{RIM}'s marked edge {}", c.edge_name)))?;
        marks.push(kt::TRimMark { at: hit.point, class: c.class.kernel() });
    }
    Ok(kt::TFill { target: &b.body, edges, order: rim.order, orders, spans, degree, join, saved, marks })
}

/// The kernel's fill of `rim` in `shown` (the model as the feature's component sees it), as
/// [`rim_fill`] names it.
fn kernel_fill(
    shown: &crate::ModelState,
    rim: &Rim,
    spans: usize,
    degree: usize,
    join: bool,
    saved: Option<kt::TFillSaved<'_>>,
) -> Result<kt::TFilled<Body>> {
    let b = shown.body(&rim.body).ok_or_else(|| rim_not_before(&rim.body))?;
    kt::fill(&rim_fill(b, rim, spans, degree, join, saved)?).map_err(DocError::from)
}

/// A new fill of `rim` (its body and picks in the feature's frame, `rim.order` and its own
/// orders), in `st` (the model just before the feature) as component `component` sees it: the
/// definition (the kernel's cage, in the feature's frame), the start to save (the rim named, every
/// offset zero) and what the kernel made, for the command's reply.
pub fn fill_new(
    doc: &crate::Document,
    st: &crate::ModelState,
    component: u64,
    rim: &Rim,
    spans: usize,
    degree: usize,
    join: bool,
) -> Result<(Definition, Start, kt::TFilled<Body>)> {
    let shown = crate::state_in_frame(doc, st, component)?;
    if shown.body(&rim.body).is_none() {
        return Err(rim_not_before(&rim.body));
    }
    let rim = named_rim(&shown, rim)?;
    let made = kernel_fill(&shown, &rim, spans, degree, join, None)?;
    let definition = Definition::from_local(Placement::default(), made.cage.clone())?;
    let start = Start { kind: StartKind::Fill, rim: Some(rim), order: None, edge_orders: Vec::new(), spans, offsets: made.offsets.clone() };
    check_start("the new fill", &definition, &start, None)?;
    Ok((definition, start, made))
}

/// A saved fill or replacement built again in `st` (the model just before the feature) as
/// component `component` sees it: its edges (and a replacement's face) found by their names, the
/// start the kernel gives now (a replacement's fitted to the face), each free point the start plus
/// its saved offset, the locked points fitted to their edges, and, with `sewn`, the sheet sewn into
/// its body (a replacement always is). A malformed saved start (counts, bounds, a sewn body not the
/// rim's) is refused naming `feature`; the kernel's refusals keep its words, those of the saved
/// data naming `feature` too.
pub fn build_fill(
    doc: &crate::Document,
    st: &crate::ModelState,
    component: u64,
    feature: &str,
    definition: &Definition,
    start: &Start,
    sewn: Option<&Sewn>,
) -> Result<kt::TFilled<Body>> {
    build_start(doc, st, component, feature, definition, start, sewn).map(|(made, _)| made)
}

/// [`build_fill`], with a replacement's fit (none for a fill).
pub fn build_start(
    doc: &crate::Document,
    st: &crate::ModelState,
    component: u64,
    feature: &str,
    definition: &Definition,
    start: &Start,
    sewn: Option<&Sewn>,
) -> Result<(kt::TFilled<Body>, Option<kt::TReplaceFit>)> {
    check_start(feature, definition, start, sewn)?;
    let shown = crate::state_in_frame(doc, st, component)?;
    let placed = definition.placed_spline()?;
    let offsets: Vec<Vec3> = start.offsets.iter().map(|o| definition.placement.vector(*o)).collect();
    let saved = kt::TFillSaved { cage: &placed, offsets: &offsets };
    let degree = definition.degree[0];
    let made = match (start.kind, &start.rim, sewn) {
        (StartKind::Fill, Some(rim), _) => kernel_fill(&shown, rim, start.spans, degree, sewn.is_some(), Some(saved)).map(|m| (m, None)),
        (StartKind::Replace, _, Some(sewn)) => kernel_replace(&shown, start, sewn, degree, Some(saved)).map(|r| (r.filled, Some(r.fit))),
        _ => Err(invalid(format!("{feature}: the saved start is malformed"))),
    };
    made.map_err(|e| named_refusal(feature, e))
}

/// The kernel's replacement of `sewn`'s face (found by its name, looked for first at its point)
/// in `shown` (the model as the feature's component sees it), at `start`'s orders (each edge of its
/// own found by its name) and spans, `saved` the cage and offsets to build again (none for a new
/// one). A name that finds no face or edge asks for it to be picked again.
fn kernel_replace(
    shown: &crate::ModelState,
    start: &Start,
    sewn: &Sewn,
    degree: usize,
    saved: Option<kt::TFillSaved<'_>>,
) -> Result<kt::TReplaced<Body>> {
    let b = shown.body(&sewn.body).ok_or_else(|| face_not_before(&sewn.body))?;
    replace_call(shown, b, start, sewn, degree, saved, |r| kt::replace(r).map_err(DocError::from))
}

/// `call` on the kernel's replacement of `sewn`'s face on its body `b` ([`kernel_replace`]).
fn replace_call<T>(
    shown: &crate::ModelState,
    b: &crate::ModelBody,
    start: &Start,
    sewn: &Sewn,
    degree: usize,
    saved: Option<kt::TFillSaved<'_>>,
    call: impl FnOnce(&kt::TReplace<'_, Body>) -> Result<T>,
) -> Result<T> {
    let Some(face) = &sewn.face else { return Err(invalid(format!("{FACE} is not saved: replace the face again"))) };
    if face.name.is_empty() {
        return Err(invalid(format!("{FACE} has no name: replace the face again")));
    }
    let (index, _) = crate::naming::face_pick_on_body(shown, &sewn.body, &face.name, face.at.0)
        .ok_or_else(|| DocError::reselect(format!("{FACE} {}", face.name)))?;
    let mut orders: Vec<(usize, Continuity)> = Vec::with_capacity(start.edge_orders.len());
    for own in &start.edge_orders {
        if own.edge_name.is_empty() {
            return Err(invalid(format!("{FACE}'s edges with their own order have no names: replace the face again")));
        }
        let hit =
            crate::naming::locate_edge(b, &own.edge_name, own.edge.0).map_err(|_| DocError::reselect(format!("{FACE}'s edge {}", own.edge_name)))?;
        orders.push((hit.edge, own.order));
    }
    call(&kt::TReplace { target: &b.body, face: index, order: start.order, orders, spans: start.spans, degree, saved })
}

/// A new replacement of the face of `body` at `at` (in the feature's frame) by a T-spline Surface,
/// meeting the face's neighbours at `order` (none: as the old face did) and each edge of
/// `edge_orders` at its own, in `st` (the model just before the feature) as component `component`
/// sees it: the definition (the kernel's fitted cage), the start and sewing to save (the face and
/// edges named, every offset zero to rounding) and what the kernel made, for the command's reply.
#[allow(clippy::too_many_arguments)]
pub fn replace_new(
    doc: &crate::Document,
    st: &crate::ModelState,
    component: u64,
    body: &BodyName,
    at: Vec3,
    order: Option<Continuity>,
    edge_orders: Vec<EdgeOrder>,
    spans: usize,
    degree: usize,
) -> Result<(Definition, Start, Sewn, kt::TReplaced<Body>)> {
    let shown = crate::state_in_frame(doc, st, component)?;
    let b = shown.body(body).ok_or_else(|| face_not_before(body))?;
    let name = crate::naming::face_name_at_body(b, at)
        .ok_or_else(|| invalid(format!("the point is on no face of body `{body}` with a name to keep it by: pick the face to replace")))?;
    let mut named: Vec<EdgeOrder> = Vec::with_capacity(edge_orders.len());
    for own in edge_orders {
        let edge_name = crate::eval::own_edge_names_for(&shown, &Some(body.clone()), &[own.edge.0]).into_iter().next().unwrap_or_default();
        if edge_name.is_empty() {
            return Err(invalid(format!("a point of `orders` is on no edge of body `{body}`")));
        }
        named.retain(|e| e.edge_name != edge_name);
        named.push(EdgeOrder { edge_name, ..own });
    }
    let sewn = Sewn { body: body.clone(), face: Some(SewnFace { name, at: crate::FacePick(at) }) };
    let mut start = Start { kind: StartKind::Replace, rim: None, order, edge_orders: named, spans, offsets: Vec::new() };
    let made = kernel_replace(&shown, &start, &sewn, degree, None)?;
    let definition = Definition::from_local(Placement::default(), made.filled.cage.clone())?;
    start.offsets = made.filled.offsets.clone();
    check_start("the new replacement", &definition, &start, Some(&sewn))?;
    Ok((definition, start, sewn, made))
}

/// A refusal of a saved fill's rebuild or rebase, named by its feature so the timeline says which:
/// the kernel's refusals of the input (each with its tip, the saved cage's among them) keep their
/// words after the name; anything else as it is.
fn named_refusal(feature: &str, e: DocError) -> DocError {
    match e {
        DocError::Kernel(solidcraft_kernel::KernelError::Invalid(m)) => invalid(format!("{feature}: {m}")),
        e => e,
    }
}

/// A fill's cage after an edit of its grid (`edited`: a split, a split in two, a merge or a weight
/// change, in the definition's frame) or of its orders ([`with_fill_order`]), rebased in `st` (the model just before the feature) as
/// component `component` sees it: closed under its sides' attach rule, the start
/// solved on the new grid, and each free point's offset its absolute point less the start's, so the
/// shape does not move at the edit. Gives the definition and start to save, and the kernel's
/// answer (the closure's lines, for the reply). Refusals as [`build_fill`]'s.
pub fn rebase_fill(
    doc: &crate::Document,
    st: &crate::ModelState,
    component: u64,
    feature: &str,
    edited: &Definition,
    start: &Start,
    sewn: Option<&Sewn>,
) -> Result<(Definition, Start, kt::TFillRebased)> {
    // The old offsets are of the old grid: only the rest of the start is checked.
    check_start(feature, edited, &Start { offsets: Vec::new(), ..start.clone() }, sewn)?;
    let shown = crate::state_in_frame(doc, st, component)?;
    let placed = edited.placed_spline()?;
    let degree = edited.degree[0];
    let rebased = match (start.kind, &start.rim, sewn) {
        (StartKind::Fill, Some(rim), _) => {
            let b = shown.body(&rim.body).ok_or_else(|| rim_not_before(&rim.body))?;
            let fill = rim_fill(b, rim, start.spans, degree, sewn.is_some(), None)?;
            kt::fill_rebase(&fill, &placed).map_err(DocError::from)
        }
        (StartKind::Replace, _, Some(sewn)) => {
            let b = shown.body(&sewn.body).ok_or_else(|| face_not_before(&sewn.body))?;
            replace_call(&shown, b, start, sewn, degree, None, |r| kt::replace_rebase(r, &placed).map_err(DocError::from))
        }
        _ => Err(invalid(format!("{feature}: the saved start is malformed"))),
    }
    .map_err(|e| named_refusal(feature, e))?;
    let definition = edited.fitted(rebased.cage.clone())?;
    let offsets = rebased.offsets.iter().map(|o| edited.placement.local_vector(*o)).collect();
    Ok((definition, Start { offsets, ..start.clone() }, rebased))
}

/// How far a fill's free point stands off its start, or off where it stood, before it counts as
/// shaped or moved (mm): above the rounding of a rebuild, far below any move a user makes.
const STANDS: f64 = 1e-6;

/// Whether the fill `start` was shaped: a free point stands off the start.
pub fn is_shaped(start: &Start) -> bool {
    start.offsets.iter().any(|o| o.len() > STANDS)
}

/// How many of the free points a fill's user had placed (`before`, its last build, off the start)
/// no longer stand there in `after`, its build at other orders: now held by the edges and fitted to
/// them, or moved by a line the rule added beside them. Told by index on one grid, by place where
/// the rule changed it.
pub fn refitted(before: &kt::TFilled<Body>, after: &kt::TFilled<Body>) -> usize {
    let same_grid = before.cage.points.len() == after.cage.points.len();
    let stands = |k: usize, p: Vec3| after.free.get(k) == Some(&true) && after.cage.points.get(k).is_some_and(|q| q.dist(p) <= STANDS);
    let free = before.free.iter().zip(&before.cage.points).enumerate().filter(|(_, (free, _))| **free);
    free.zip(&before.offsets)
        .filter(|(_, offset)| offset.len() > STANDS)
        .filter(|((k, (_, p)), _)| if same_grid { !stands(*k, **p) } else { !(0..after.cage.points.len()).any(|j| stands(j, **p)) })
        .count()
}

/// For each of `edges` (points on a fill's or replacement's edges, in the feature's frame), the edge
/// it lies on, by its index in the body the start is made on, and whether `start` gives that edge its
/// own order, by its name; in `st` (the model just before the feature) as component `component` sees
/// it. Two pieces of an edge a mark cuts are one edge here.
pub fn own_orders(
    doc: &crate::Document,
    st: &crate::ModelState,
    component: u64,
    start: &Start,
    sewn: Option<&Sewn>,
    edges: &[Vec3],
) -> Vec<(Option<usize>, bool)> {
    let orders = start.rim.as_ref().map_or(&start.edge_orders, |r| &r.edge_orders);
    let none = vec![(None, false); edges.len()];
    let Ok(shown) = crate::state_in_frame(doc, st, component) else { return none };
    let Some(b) = start.target(sewn).and_then(|body| shown.body(body)) else { return none };
    let own: Vec<usize> = orders.iter().filter_map(|e| crate::naming::locate_edge(b, &e.edge_name, e.edge.0).ok().map(|h| h.edge)).collect();
    edges.iter().map(|p| edge_at(b, *p)).map(|e| (e, e.is_some_and(|e| own.contains(&e)))).collect()
}

/// `start` with its sheet meeting the edges at `edges` (points on them, in the feature's frame;
/// none: every edge) at `order`, or with `None` as the replaced face met them. In `st` (the model
/// just before the feature) as component `component` sees it; each edge kept by its name. Every
/// edge at once becomes the start's own order and takes the edges' own away; so do edges that come
/// to one order one by one. Refused with a tip, changing nothing: a point on no edge the sheet
/// meets, and `None` where there is no old face or, for some edges only, where the replacement
/// itself no longer follows it. The offsets are the old orders': rebase next ([`rebase_fill`]).
pub fn with_fill_order(
    doc: &crate::Document,
    st: &crate::ModelState,
    component: u64,
    start: &Start,
    sewn: Option<&Sewn>,
    edges: Option<&[Vec3]>,
    order: Option<Continuity>,
) -> Result<Start> {
    let mut out = start.clone();
    let shown = crate::state_in_frame(doc, st, component)?;
    let body = start.target(sewn).ok_or_else(|| invalid("the saved start is malformed"))?;
    if let Some(rim) = &mut out.rim {
        let order = order.ok_or_else(|| invalid("An opening has no old face to follow. Tip: choose Touch (g0), Tangent (g1) or Curvature (g2)."))?;
        let Some(edges) = edges else {
            rim.order = order;
            rim.edge_orders.clear();
            return Ok(out);
        };
        let b = shown.body(body).ok_or_else(|| rim_not_before(body))?;
        let chain = chain_edge_indices(b, &rim.edges, &rim.edge_names);
        for at in edges {
            let name = edge_at(b, *at)
                .and_then(|i| chain.iter().position(|c| *c == Some(i)))
                .and_then(|k| rim.edge_names.get(k).cloned())
                .ok_or_else(|| invalid("The point is on no edge of the fill's rim. Tip: pick an edge round the opening."))?;
            set_own(&mut rim.edge_orders, name, *at, order, Some(rim.order));
        }
        // Every edge at one order of its own: that is the rim's order.
        let distinct = chain.iter().flatten().collect::<std::collections::BTreeSet<_>>().len();
        if rim.edge_orders.len() == distinct && rim.edge_orders.iter().all(|e| e.order == order) {
            rim.order = order;
            rim.edge_orders.clear();
        }
        return Ok(out);
    }
    let Some(edges) = edges else {
        out.order = order;
        out.edge_orders.clear();
        return Ok(out);
    };
    if order.is_none() && start.order.is_some() {
        return Err(invalid(
            "This replacement no longer follows the old face, so one edge can't either. Tip: set all sides to As the face was first, then change the edges that differ.",
        ));
    }
    if shown.body(body).is_none() {
        return Err(face_not_before(body));
    }
    for at in edges {
        let name = crate::eval::own_edge_names_for(&shown, &Some(body.clone()), &[*at]).into_iter().next().unwrap_or_default();
        if name.is_empty() {
            return Err(invalid("The point is on no edge of the replaced face. Tip: pick an edge round it."));
        }
        match order {
            Some(order) => set_own(&mut out.edge_orders, name, *at, order, start.order),
            None => out.edge_orders.retain(|e| e.edge_name != name),
        }
    }
    Ok(out)
}

/// Give the edge named `name` the order `order` in `orders`, or at `base`, the order of every edge
/// not listed, take its own away. An edge at `order` already keeps its entry as it is.
fn set_own(orders: &mut Vec<EdgeOrder>, name: String, at: Vec3, order: Continuity, base: Option<Continuity>) {
    if orders.iter().any(|e| e.edge_name == name && e.order == order) {
        return;
    }
    orders.retain(|e| e.edge_name != name);
    if base != Some(order) {
        orders.push(EdgeOrder { edge: Position(at), edge_name: name, order });
    }
}

/// A fill's saved `offsets` after `moves` (each `(point, move)`, the move in the feature's frame,
/// as [`Definition::moved`] takes them) of its free points, which `made` (its last build) says
/// (a move changes a point's offset by the move, and nothing else). `definition` is
/// the fill's, whose frame the offsets are saved in. A point that is not free is refused.
pub fn fill_offsets(definition: &Definition, offsets: &[Vec3], made: &kt::TFilled<Body>, moves: &[(usize, Vec3)]) -> Result<Vec<Vec3>> {
    let free = made.free.iter().filter(|f| **f).count();
    if offsets.len() != free {
        return Err(invalid(format!("the saved fill is malformed: {} offsets for the {free} free points of its start", offsets.len())));
    }
    let mut out = offsets.to_vec();
    for &(k, by) in moves {
        if !made.free.get(k).copied().unwrap_or(false) {
            return Err(invalid(format!("cage point {k} follows the fill's rim")));
        }
        let at = made.free.iter().take(k).filter(|f| **f).count();
        if let Some(o) = out.get_mut(at) {
            *o += definition.placement.local_vector(by);
        }
    }
    Ok(out)
}

/// What an attached side's chain is read from, one per attachment ([`Definition::attached_sheet`]):
/// the body whose edges it runs along, or its sketch curves, read exactly.
pub enum Chain<'a> {
    /// The target body of a side along edges.
    Body(&'a Body),
    /// The curves of a side along sketch curves, in the attachment's order.
    Curves(Vec<kt::TCurve>),
}

/// The note for a side whose own cage points lie back over the faces it is attached to
/// (`turned_back`): the sheet still meets the faces at its order, so only this tells of the fold.
/// None where the sheet leaves them all along the side.
fn back_note(s: &kt::TSeam) -> Option<String> {
    let [back, read] = s.turned_back;
    (back > 0).then(|| {
        format!(
            "the sheet folds back or bends sharply beside {}: at {back} of {read} grid lines its points beside the edge lie over the faces it is attached to. \
             Tip: move the points of the first rows beside that side away from those faces, past the edge, or attach the side with Touch",
            side_name(s.chart, Side::from_kernel(s.side))
        )
    })
}

/// Whether [`seam_note`]'s figures for `s` show anything but zeros: half of the last digit of its
/// angle (0.001°) or of its lengths (0.0001 mm), or more. A figure that is not a number shows.
fn seam_shows(s: &kt::TSeam) -> bool {
    let nil = s.angle.to_degrees() < 0.0005 && s.gap < 0.000_05 && s.join_mismatch < 0.000_05;
    !nil
}

/// The note for the attached sides that the kernel met only as measured (`seams` not exact): each
/// side's worst angle between the normals across its chain, in degrees, and its worst gap; and,
/// where the side runs across a join of two charts whose strips differed there past the sheet's
/// tolerance before they were made one, by how much (`join_mismatch`); then each side's
/// [`back_note`]. None when every side is met exactly, or so closely that the note's own digits
/// would all read 0 ([`seam_shows`]), and leaves its faces.
pub fn seam_note(seams: &[kt::TSeam]) -> Option<String> {
    let parts: Vec<String> = seams
        .iter()
        .filter(|s| !s.exact && seam_shows(s))
        .map(|s| {
            let mut note = format!(
                "{} meets the faces beside its edges to within {:.3}° and {:.4} mm, as measured at stations along the chain",
                side_name(s.chart, Side::from_kernel(s.side)),
                s.angle.to_degrees(),
                s.gap
            );
            if s.join_mismatch > 0.0 {
                note.push_str(&format!(", and its sheet was moved by {:.4} mm where its charts' strips meet", s.join_mismatch));
            }
            note
        })
        .chain(seams.iter().filter_map(back_note))
        .collect();
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// The least spans at which Curvature was measured to help a corner inside one grid square.
const CORNER_SPANS: usize = 6;

/// The note a fill's result carries: [`seam_note`], then where its sheet bends tighter than a rounded
/// corner of its rim, with both radii, and where it turns over on itself. The tips name only what
/// was measured to help and `start` (the fill as asked) does not have yet. None when there is
/// nothing to say.
pub fn fill_note(made: &kt::TFilled<Body>, start: &Start) -> Option<String> {
    told_note(&made.seams, made.turned_over, start)
}

/// [`fill_note`] of the fill's `seams` and the place it turns over.
fn told_note(seams: &[kt::TSeam], turned_over: Option<Vec3>, start: &Start) -> Option<String> {
    let point = |p: Vec3| {
        let mm = |v: f64| (v * 100.0).round() / 100.0 + 0.0;
        crate::kernel::warned_at(format!("({}, {}, {})", mm(p.x), mm(p.y), mm(p.z)), crate::kernel::failure::location::Site::point(p))
    };
    let corners = || seams.iter().filter_map(|s| s.tight_corners);
    let count: usize = corners().map(|c| c.count).sum();
    let tight = corners().min_by(|a, b| a.bend.total_cmp(&b.bend)).map(|c| {
        let bend = if c.bend < 0.001 { "less than 0.001".to_string() } else { format!("about {}", (c.bend * 1000.0).round() / 1000.0) };
        let curved = start.rim.as_ref().is_some_and(|r| r.order == Continuity::G2 && r.edge_orders.iter().all(|e| e.order == Continuity::G2));
        let also = match (curved, start.spans >= CORNER_SPANS) {
            (true, true) => String::new(),
            (true, false) => format!("; {CORNER_SPANS} or more spans can help too"),
            (false, true) => "; Curvature can help too".to_string(),
            (false, false) => format!("; Curvature with {CORNER_SPANS} or more spans can help too"),
        };
        let more = match count {
            0 | 1 => String::new(),
            n => format!(" This is the tightest of {n} such corners."),
        };
        format!(
            "beside the rounded corner at {} the fill bends to a radius of {bend} mm, tighter than the corner itself (about {} mm): the whole corner lies inside one grid square.{more} Tip: use a larger corner radius{also}",
            point(c.at),
            (c.radius * 100.0).round() / 100.0
        )
    });
    // Another number of spans was measured to help only where no rounded corner is the cause.
    let over = turned_over.map(|p| {
        let touch = start.rim.as_ref().is_some_and(|r| r.order == Continuity::G0);
        if start.kind == StartKind::Replace {
            return format!(
                "the new surface turns over on itself near {}. Tip: move its points there back, or try another number of spans",
                point(p)
            );
        }
        let tip = match (count, touch) {
            (0, false) => ". Tip: try another number of spans",
            (0, true) => ". Tip: try Tangent with more spans",
            _ => "",
        };
        format!("the fill turns over on itself near {}{tip}", point(p))
    });
    let parts: Vec<String> = seam_note(seams).into_iter().chain(tight).chain(over).collect();
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// `attached` with chart `chart`'s side `side`'s pin (the side as saved, named by its run,
/// [`Definition::sheet_run`]) for the chain edge whose flip widget (`flips`, from the last build)
/// sits nearest `edge` set to continue the face of that edge nearest `face`, or cleared with
/// `None`. The new pin holds the widget's point, the middle of the edge, and no names yet
/// ([`named`] gives them). Points are in the feature's frame, as the flips are; `attached` should
/// be as [`found`] gives it, so the saved pins are matched to the widgets where they are now.
pub fn with_pin(attached: &[Attachment], flips: &[kt::TFlip], chart: usize, side: Side, edge: Vec3, face: Option<Vec3>) -> Result<Vec<Attachment>> {
    let word = side_name(chart, side);
    if !edge.is_finite() || face.is_some_and(|f| !f.is_finite()) {
        return Err(invalid("`edge` and `face` must be finite points"));
    }
    let mut out = attached.to_vec();
    let a = out.iter_mut().find(|a| a.side == side && a.chart == chart).ok_or_else(|| invalid(format!("{word} is not attached")))?;
    let own: Vec<&kt::TFlip> = flips.iter().filter(|f| f.side == side.kernel() && f.chart == chart).collect();
    let nearest = |at: Vec3| vec_geom::nearest_point(own.iter().enumerate().map(|(k, f)| (k, f.at)), at);
    let k = nearest(edge)
        .ok_or_else(|| invalid(format!("{word} has no edge with two faces beside it to choose between (a side continues a face at G1 and G2)")))?;
    let flip = own.get(k).ok_or_else(|| invalid("the edge's widget is missing"))?;
    a.pins.retain(|p| nearest(p.edge.0) != Some(k));
    if let Some(face) = face {
        let chosen = vec_geom::nearest_point(flip.faces.iter().map(|q| (*q, *q)), face).ok_or_else(|| invalid("the edge has no face to continue"))?;
        a.pins.push(FacePin { edge: Position(flip.at), edge_name: String::new(), face: Position(chosen), face_name: String::new() });
    }
    Ok(out)
}

/// `attached` with the edge of chart `chart`'s side `side` (the side as saved, named by its run,
/// [`Definition::sheet_run`]) that `edge` lies on given its own order, `order` ([`EdgeOrder`]); an
/// order equal to the side's takes the edge's own order away. The edge is named as the chain's
/// edges are, from the model `st` (just before the feature) as component `component` sees it, and
/// must be one of the chain's: a point on another edge is refused with the tip to pick an edge the
/// side runs along. `edge` is in the feature's frame. A side along sketch curves takes Touch only:
/// a higher order is refused with the reason and the tip, and Touch changes nothing.
#[allow(clippy::too_many_arguments)]
pub fn with_edge_order(
    doc: &crate::Document,
    st: &crate::ModelState,
    component: u64,
    attached: &[Attachment],
    chart: usize,
    side: Side,
    edge: Vec3,
    order: Continuity,
) -> Result<Vec<Attachment>> {
    let word = side_name(chart, side);
    if !edge.is_finite() {
        return Err(invalid("`edge` must be a finite point"));
    }
    let a = attached.iter().find(|a| a.side == side && a.chart == chart).ok_or_else(|| invalid(format!("{word} is not attached")))?;
    let Some(body) = a.body().cloned() else {
        if order > Continuity::G0 {
            return Err(invalid(curves_touch_only(chart, side)));
        }
        return Ok(attached.to_vec());
    };
    // The chain's edges as their names find them now, and the edge at the point among them: told
    // apart by edge, and the order saved under the chain's own name for it.
    let mut out = named(doc, st, component, attached)?;
    let shown = crate::state_in_frame(doc, st, component)?;
    let b = shown.body(&body).ok_or_else(|| not_before(&word, &body))?;
    let a = out.iter_mut().find(|a| a.side == side && a.chart == chart).ok_or_else(|| invalid(format!("{word} is not attached")))?;
    let AttachTo::Edges { edges, edge_names, .. } = &a.to else { return Err(invalid(format!("{word} is not attached to edges"))) };
    let chain = chain_edge_indices(b, edges, edge_names);
    let at = edge_at(b, edge)
        .ok_or_else(|| invalid(format!("The point is on no edge of {body}, which {word} runs along. Tip: pick an edge of {word}'s chain.")))?;
    let name = chain
        .iter()
        .position(|c| *c == Some(at))
        .and_then(|k| edge_names.get(k).cloned())
        .ok_or_else(|| invalid(format!("That edge is not one {word} runs along. Tip: pick an edge of {word}'s chain.")))?;
    a.edge_orders.retain(|e| e.edge_name != name);
    if order != a.order {
        a.edge_orders.push(EdgeOrder { edge: Position(edge), edge_name: name, order });
    }
    Ok(out)
}

/// An edge of an attached side's chain of edges, as the cage editor shows it ([`chain_edges`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ChainEdge {
    /// The side whose chain holds it, as saved.
    pub chart: usize,
    pub side: Side,
    /// The middle of the edge, in the feature's frame.
    pub at: Vec3,
    /// The order the side meets the faces beside it at: its own, else the side's.
    pub order: Continuity,
    /// Whether it has its own order ([`EdgeOrder`]).
    pub own: bool,
}

/// Every edge of the chains of edges `attached` ties, once each, found by its name in the model
/// `st` (just before the feature) as component `component` sees it, in the order of the
/// attachments and of the picks: its middle and the order the side meets it at. An edge whose name
/// finds nothing is left out (the sheet says why when it is built).
pub fn chain_edges(doc: &crate::Document, st: &crate::ModelState, component: u64, attached: &[Attachment]) -> Vec<ChainEdge> {
    let Ok(shown) = crate::state_in_frame(doc, st, component) else { return Vec::new() };
    let mut out = Vec::new();
    for a in attached {
        let AttachTo::Edges { body, edges, edge_names } = &a.to else { continue };
        let Some(b) = shown.body(body) else { continue };
        let mut seen: Vec<&str> = Vec::new();
        for (pick, name) in edges.iter().zip(edge_names) {
            if name.is_empty() || seen.contains(&name.as_str()) {
                continue;
            }
            seen.push(name);
            let Ok(hit) = crate::naming::locate_edge(b, name, pick.0) else { continue };
            let at = solidcraft_kernel::edge_middle(&b.body, hit.edge).ok().flatten().unwrap_or(hit.point);
            let own = a.edge_orders.iter().any(|e| e.edge_name == *name);
            out.push(ChainEdge { chart: a.chart, side: a.side, at, order: a.edge_order(name), own });
        }
    }
    out
}

/// A run of grid edges on one grid line, by line indices: along the column `line` (constant s)
/// from row `from` to row `to`, or along the row `line` (constant t) from column `from` to `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Run {
    /// `[line, from, to]` on a column.
    Column([usize; 3]),
    /// `[line, from, to]` on a row.
    Row([usize; 3]),
}

/// A chart of the cage after the first ([`Definition::charts`]): a rectangle of grid lines of its
/// own, as the definition's own grid is saved. A knot value is `null` where it is carried from a
/// lower chart through a join; each chart saves its first line's value each way.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chart {
    /// The knot values of its columns, `null` where carried.
    pub s: Vec<Option<f64>>,
    /// The knot values of its rows, `null` where carried.
    pub t: Vec<Option<f64>>,
    /// Its grid edges present, as runs along lines.
    pub runs: Vec<Run>,
}

/// A join ([`Definition::joins`]): chart `a[0]`'s whole side `a[1]` glued to chart `b[0]`'s whole
/// side `b[1]`, saved as `{"a": [chart, side], "b": [chart, side]}`, chart 0 being the definition's
/// own grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Join {
    /// One chart and its side.
    pub a: (usize, Side),
    /// The other chart and its side.
    pub b: (usize, Side),
}

/// A saved T-spline: its frame, degrees, grid and control points. Every field is written (`charts`
/// and `joins` when there are any), so an edit that sets the definition replaces it whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    /// The frame the grid and its points are in.
    pub placement: Placement,
    /// The degrees along s and t: odd.
    pub degree: [usize; 2],
    /// The knot values of the columns (of chart 0, in a cage of several charts).
    pub s: Vec<f64>,
    /// The knot values of the rows (of chart 0).
    pub t: Vec<f64>,
    /// The grid edges present, as runs along lines (of chart 0).
    pub runs: Vec<Run>,
    /// The charts after the first: chart `k + 1` is `charts[k]`. Not written for a cage of one
    /// chart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub charts: Vec<Chart>,
    /// The joins gluing the charts' sides. Not written for a cage of one chart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joins: Vec<Join>,
    /// One control point per grid vertex, in the T-mesh's vertex order (row by row), in the frame.
    /// In a cage of several charts, one per point of the cage, in the order the points first
    /// appear: chart 0's vertices, then each further chart's not listed yet (a point on a join is
    /// listed once).
    pub points: Vec<Vec3>,
    /// One positive weight per control point.
    pub weights: Vec<f64>,
}

/// `runs` as the kernel takes them.
fn kernel_runs(runs: &[Run]) -> Vec<TRun> {
    runs.iter()
        .map(|r| match *r {
            Run::Column([i, j0, j1]) => TRun::Column { i, j0, j1 },
            Run::Row([j, i0, i1]) => TRun::Row { j, i0, i1 },
        })
        .collect()
}

/// The kernel's runs as saved.
fn saved_runs(runs: &[TRun]) -> Vec<Run> {
    runs.iter()
        .map(|r| match *r {
            TRun::Column { i, j0, j1 } => Run::Column([i, j0, j1]),
            TRun::Row { j, i0, i1 } => Run::Row([j, i0, i1]),
        })
        .collect()
}

fn invalid(m: impl Into<String>) -> DocError {
    DocError::Invalid(m.into())
}

/// The kernel's answer to a T-spline call. One that waits for scx ([`kt::NOT_BUILT`]) keeps its own
/// words alone, so every step refuses with the one sentence the catalogs have.
fn spline_err(e: TSplineError) -> DocError {
    match e {
        TSplineError::Unsupported(why) => DocError::Kernel(solidcraft_kernel::KernelError::Unsupported(why.into())),
        TSplineError::Invalid(why) => invalid(format!("T-spline: {why}")),
    }
}

/// Refuse an order an attached side cannot take, naming `what` (the side, a fill's rim, a replaced
/// face).
fn takes_order(what: &str, order: Continuity) -> Result<()> {
    match solidcraft_kernel::built_by(order, Construction::TsplineAttach) {
        Ok(_) => Ok(()),
        Err(solidcraft_kernel::KernelError::Invalid(why)) => Err(invalid(format!("{what}: {why}"))),
        Err(e) => Err(e.into()),
    }
}

/// An edit of the cage with what it did besides what it was asked ([`Definition::split_report`],
/// [`Definition::attach_rule_closed`]): what a command's reply says.
#[derive(Clone, Debug, PartialEq)]
pub struct Edited {
    /// The cage after the edit.
    pub definition: Definition,
    /// The star points whose rings were split (a square asked for lay in them, or a line the
    /// closure carried would have crossed them), once per ring split, as indices into the result's
    /// points.
    pub round_star: Vec<usize>,
    /// The grid lines added to close the cage to analysis-suitability, in the order they were
    /// added: their points sit by the split rule, so the sheet moves slightly there.
    pub closed: Vec<kt::TAddedLine>,
}

/// The note a sheet's result carries for its star points, from the kernel's `notes`
/// ([`kt::sheet_noted`]): one per star point whose ring is degenerate, so its tangent plane is not
/// certified, joined. None when there is none.
pub fn star_note(notes: &[String]) -> Option<String> {
    (!notes.is_empty()).then(|| notes.join("; "))
}

/// The chart corner `x` stands for in `parent` (a union of corners, [`Definition::check_size`]):
/// followed at most once per corner, so a parent list that loops still ends.
fn corner_root(parent: &[usize], mut x: usize) -> usize {
    for _ in 0..parent.len() {
        match parent.get(x) {
            Some(&p) if p != x => x = p,
            _ => break,
        }
    }
    x
}

/// The corners a side runs between, anticlockwise round its chart: corner 0 is `(s0, t0)`, 1
/// `(s1, t0)`, 2 `(s1, t1)` and 3 `(s0, t1)`.
fn side_ends(side: Side) -> [usize; 2] {
    match side {
        Side::T0 => [0, 1],
        Side::S1 => [1, 2],
        Side::T1 => [2, 3],
        Side::S0 => [3, 0],
    }
}

impl Definition {
    /// A flat cage of `spans` squares over `size` (width along the frame's x axis, height along its
    /// y axis), its corner at the frame's origin, degree `degree` both ways ([`kt::flat_cage`]:
    /// the cage's points even, the sheet exactly the rectangle).
    pub fn flat(placement: Placement, size: [f64; 2], spans: [usize; 2], degree: usize) -> Result<Definition> {
        placement.validate()?;
        if !DEGREES.contains(&degree) {
            return Err(invalid(format!("the degree must be 1 or 3, not {degree}")));
        }
        if size.iter().any(|w| !(w.is_finite() && *w > 0.0 && *w <= MAX_SIZE)) {
            return Err(invalid(format!("the size must be more than 0 and at most {MAX_SIZE} mm each way")));
        }
        if spans.iter().any(|n| !(1..=MAX_SPANS).contains(n)) {
            return Err(invalid(format!("the spans must be 1 to {MAX_SPANS} each way")));
        }
        let ts = kt::flat_cage(size, spans, degree).map_err(spline_err)?;
        Definition::from_local(placement, ts)
    }

    /// A flat polygon start of `sides` sides ([`kt::polygon_cage`]): a regular
    /// polygon inscribed in the `size` ellipse (width along the frame's x axis, height along its
    /// y), a corner on +y, of one chart per side round one star point at its middle, each chart a
    /// kite of `spans × spans` squares, degree `degree` both ways. `placement` is the frame of the
    /// `size` box's corner, as [`Definition::flat`] takes it: the kernel makes the polygon round
    /// its own origin, so the frame's origin moves to the box's middle, and a start centred or put
    /// by its corner lands where a flat sheet of that size would. Four sides is the plain
    /// rectangle, [`Definition::flat`] with `spans` each way. A cubic start needs 2 spans or more
    /// (its star point stands 2 squares from the sheet's side), which the kernel says.
    pub fn polygon(placement: Placement, sides: usize, size: [f64; 2], spans: usize, degree: usize) -> Result<Definition> {
        placement.validate()?;
        if !SIDES.contains(&sides) {
            return Err(invalid(format!("a polygon start has {} to {} sides, not {sides}", SIDES.start(), SIDES.end())));
        }
        if sides == 4 {
            return Definition::flat(placement, size, [spans, spans], degree);
        }
        if !DEGREES.contains(&degree) {
            return Err(invalid(format!("the degree must be 1 or 3, not {degree}")));
        }
        if size.iter().any(|w| !(w.is_finite() && *w > 0.0 && *w <= MAX_SIZE)) {
            return Err(invalid(format!("the size must be more than 0 and at most {MAX_SIZE} mm each way")));
        }
        if !(1..=MAX_SPANS).contains(&spans) {
            return Err(invalid(format!("the spans must be 1 to {MAX_SPANS}")));
        }
        let ts = kt::polygon_cage(sides, size, spans, degree).map_err(spline_err)?;
        // The centred translation: the box's middle in the frame, as the frame places it.
        let middle = placement.point(Vec3::new(size[0] / 2.0, size[1] / 2.0, 0.0));
        let centred = Placement { origin: middle, axes: placement.axes };
        centred.validate()?;
        Definition::from_local(centred, ts)
    }

    /// The saved form of `ts` (as the kernel gives it back: the maximal runs of present edges along
    /// each line), whose points are in `placement`'s frame.
    pub fn from_local(placement: Placement, ts: TSplineDef) -> Result<Definition> {
        let charts = ts.charts.into_iter().map(|c| Chart { runs: saved_runs(&c.runs), s: c.s, t: c.t }).collect();
        let joins = ts.joins.iter().map(|j| Join { a: (j.a.0, Side::from_kernel(j.a.1)), b: (j.b.0, Side::from_kernel(j.b.1)) }).collect();
        let d = Definition {
            placement,
            degree: ts.degree,
            s: ts.s,
            t: ts.t,
            runs: saved_runs(&ts.runs),
            charts,
            joins,
            points: ts.points,
            weights: ts.weights,
        };
        d.check_size()?;
        Ok(d)
    }

    /// Refuse a saved T-spline past this module's limits before any of it is built: the degrees a
    /// T-spline Surface takes, the grid's size, the charts round one corner ([`MAX_VALENCE`]), and
    /// finite points within reach.
    fn check_size(&self) -> Result<()> {
        if self.degree.iter().any(|p| !DEGREES.contains(p)) {
            return Err(invalid(format!("a T-spline Surface's degrees are 1 or 3, not {:?}", self.degree)));
        }
        if self.charts.len() >= MAX_CHARTS {
            return Err(invalid(format!("a T-spline has at most {MAX_CHARTS} charts")));
        }
        // Each join glues two of the charts' four sides, each side at most once.
        if self.joins.len() > 2 * (self.charts.len() + 1) {
            return Err(invalid("a T-spline has more joins than its charts have sides"));
        }
        let charts = self.charts.iter().map(|c| (c.s.len(), c.t.len(), c.runs.len()));
        let mut runs = 0usize;
        for (s, t, r) in std::iter::once((self.s.len(), self.t.len(), self.runs.len())).chain(charts) {
            if s > MAX_LINES || t > MAX_LINES {
                return Err(invalid(format!("a T-spline has at most {MAX_LINES} grid lines each way")));
            }
            runs = runs.saturating_add(r);
        }
        if self.points.len() > MAX_POINTS {
            return Err(invalid(format!("a T-spline has at most {MAX_POINTS} control points")));
        }
        if runs > 2 * MAX_POINTS {
            return Err(invalid("a T-spline's grid has too many runs of edges"));
        }
        if self.points.iter().any(|p| !p.is_finite() || p.x.abs().max(p.y.abs()).max(p.z.abs()) > MAX_SIZE) {
            return Err(invalid(format!("a control point is not a finite position within {MAX_SIZE} mm")));
        }
        self.check_valence()
    }

    /// Refuse more than [`MAX_VALENCE`] charts round one corner of the cage, counted from the joins
    /// alone: each join meets its two sides end to end, a side's start at the other's end (joins
    /// keep the charts' anticlockwise turning), so the chart corners at one point of the cage are
    /// one class of the corners the joins meet. Only a count: whether the joins make a cage, and
    /// where a star point may stand, are the kernel's to say. A join naming a chart the cage lacks
    /// is skipped here, and refused by the kernel.
    fn check_valence(&self) -> Result<()> {
        if self.joins.is_empty() {
            return Ok(());
        }
        let corners = 4 * (self.charts.len() + 1);
        let mut parent: Vec<usize> = (0..corners).collect();
        let corner = |chart: usize, k: usize| chart.checked_mul(4).and_then(|c| c.checked_add(k)).filter(|c| *c < corners);
        for j in &self.joins {
            let ([a0, a1], [b0, b1]) = (side_ends(j.a.1), side_ends(j.b.1));
            for (x, y) in [(corner(j.a.0, a0), corner(j.b.0, b1)), (corner(j.a.0, a1), corner(j.b.0, b0))] {
                let (Some(x), Some(y)) = (x, y) else { continue };
                let (rx, ry) = (corner_root(&parent, x), corner_root(&parent, y));
                if rx != ry
                    && let Some(p) = parent.get_mut(rx)
                {
                    *p = ry;
                }
            }
        }
        let mut round = vec![0usize; corners];
        for c in 0..corners {
            if let Some(n) = round.get_mut(corner_root(&parent, c)) {
                *n += 1;
            }
        }
        if round.iter().any(|&n| n > MAX_VALENCE) {
            return Err(invalid(format!("a T-spline has at most {MAX_VALENCE} charts round one point (a star point's valence)")));
        }
        Ok(())
    }

    /// The T-spline with its points as saved, unchecked.
    fn local_def(&self) -> TSplineDef {
        TSplineDef {
            degree: self.degree,
            s: self.s.clone(),
            t: self.t.clone(),
            runs: kernel_runs(&self.runs),
            points: self.points.clone(),
            weights: self.weights.clone(),
            charts: self.charts.iter().map(|c| TChart { s: c.s.clone(), t: c.t.clone(), runs: kernel_runs(&c.runs) }).collect(),
            joins: self.joins.iter().map(|j| TJoin { a: (j.a.0, j.a.1.kernel()), b: (j.b.0, j.b.1.kernel()) }).collect(),
        }
    }

    /// The T-spline in its own frame, checked by the kernel: the saved file is untrusted.
    pub fn local_spline(&self) -> Result<TSplineDef> {
        self.placement.validate()?;
        self.check_size()?;
        let ts = self.local_def();
        kt::check(&ts).map_err(spline_err)?;
        // The saved points, not the kernel's read-back: an edit starts from what is saved.
        Ok(ts)
    }

    /// The T-spline in the frame the feature is in, checked: its control points placed (a rigid
    /// move of a rational spline's control points moves the surface the same way; the weights
    /// stay).
    pub fn placed_spline(&self) -> Result<TSplineDef> {
        let ts = self.placed_def()?;
        kt::check(&ts).map_err(spline_err)?;
        Ok(ts)
    }

    /// [`Definition::placed_spline`] before its placed form is checked: for a call that checks
    /// what it is given itself ([`Definition::net`]).
    fn placed_def(&self) -> Result<TSplineDef> {
        self.placement.validate()?;
        self.check_size()?;
        // The points as the kernel holds them, placed: the same T-spline, moved.
        let mut ts = self.local_def();
        let read = kt::check(&ts).map_err(spline_err)?;
        ts.points = read.points.into_iter().map(|p| self.placement.point(p)).collect();
        ts.weights = read.weights;
        Ok(ts)
    }

    /// The control points in the feature's frame, one per grid vertex.
    pub fn placed_points(&self) -> Vec<Vec3> {
        self.points.iter().map(|p| self.placement.point(*p)).collect()
    }

    /// Whether each control point is a frame point: hidden, it follows the cage's edge.
    pub fn frame_points(&self) -> Result<Vec<bool>> {
        kt::frame_vertices(&self.local_spline()?).map_err(spline_err)
    }

    /// The index of the cage point (not a frame point) nearest `at`, in the feature's frame.
    pub fn nearest_point(&self, at: Vec3) -> Option<usize> {
        let hidden = self.frame_points().ok()?;
        let cage = self.placed_points().into_iter().enumerate().filter(|(k, _)| !hidden.get(*k).copied().unwrap_or(true));
        vec_geom::nearest_point(cage, at)
    }

    /// This T-spline with cage points `moves` moved, each `(index, offset)` with the offset in the
    /// feature's frame, and the frame points moved with them so the edge follows the cage's edge
    /// points ([`kt::edge_shares`], which says where that rule stops near a split). The grid
    /// does not change.
    pub fn moved(&self, moves: &[(usize, Vec3)]) -> Result<Definition> {
        if moves.len() > MAX_POINTS {
            return Err(invalid(format!("at most {MAX_POINTS} control points move at once")));
        }
        let ts = self.local_spline()?;
        let frame = kt::frame_vertices(&ts).map_err(spline_err)?;
        let mut delta = vec![Vec3::ZERO; self.points.len()];
        for &(k, by) in moves {
            if !by.is_finite() {
                return Err(invalid("a move must be a finite vector"));
            }
            if frame.get(k).copied().unwrap_or(true) {
                return Err(invalid(format!("no cage point {k}")));
            }
            if let Some(d) = delta.get_mut(k) {
                *d += self.placement.local_vector(by);
            }
        }
        kt::edge_shares(&ts, &mut delta).map_err(spline_err)?;
        let mut out = self.clone();
        for (p, d) in out.points.iter_mut().zip(&delta) {
            *p += *d;
        }
        out.local_spline()?;
        Ok(out)
    }

    /// The cage's lines, as pairs of control point indices ([`kt::cage_lines`]).
    pub fn net_lines(&self) -> Result<Vec<[usize; 2]>> {
        kt::cage_lines(&self.local_spline()?).map_err(spline_err)
    }

    /// The cage's squares, their points in the feature's frame ([`kt::cage_squares`]).
    pub fn squares(&self) -> Result<Vec<Square>> {
        kt::cage_squares(&self.placed_spline()?).map_err(spline_err)
    }

    /// This T-spline with the squares that hold the parameter points `squares` split in four
    /// ([`kt::split`]: a cross in each, the new points on the cage). Each square is
    /// `(chart, [s, t])`, the point in that chart's parameters.
    pub fn split(&self, squares: &[(usize, [f64; 2])]) -> Result<Definition> {
        self.split_report(squares).map(|e| e.definition)
    }

    /// [`Definition::split`], with what it did besides the crosses: a square in a star point's
    /// rings splits its cluster's rings, and the cage is closed to analysis-suitability after it
    /// ([`Edited`]).
    pub fn split_report(&self, squares: &[(usize, [f64; 2])]) -> Result<Edited> {
        if squares.is_empty() || squares.len() > MAX_PICKS {
            return Err(invalid(format!("split 1 to {MAX_PICKS} squares at once")));
        }
        let made = kt::split(&self.local_spline()?, squares).map_err(spline_err)?;
        let definition = Definition::from_local(self.placement.clone(), made.cage)?;
        Ok(Edited { definition, round_star: made.round_star, closed: made.closed })
    }

    /// [`Definition::split_report`] with each square cut in two instead of four ([`kt::split_in_two`]):
    /// one line through its middle, along or across the row the squares make (`cut`). A square in a
    /// star point's rings splits its cluster's rings, as a split in four does ([`Edited`]).
    pub fn split_in_two(&self, squares: &[(usize, [f64; 2])], cut: kt::TRowCut) -> Result<Edited> {
        if squares.is_empty() || squares.len() > MAX_PICKS {
            return Err(invalid(format!("split 1 to {MAX_PICKS} squares at once")));
        }
        let made = kt::split_in_two(&self.local_spline()?, squares, cut).map_err(spline_err)?;
        let definition = Definition::from_local(self.placement.clone(), made.cage)?;
        Ok(Edited { definition, round_star: made.round_star, closed: made.closed })
    }

    /// This T-spline with the squares that hold the parameter points `squares` made one
    /// ([`kt::merge`]: two or more in one chart that make a rectangle), each `(chart, [s, t])`. One
    /// square of a star point's rings is enough: it merges its cluster's last ring split back, and
    /// the kernel refuses one square anywhere else.
    pub fn merge(&self, squares: &[(usize, [f64; 2])]) -> Result<Definition> {
        check_picks(squares)?;
        let ts = kt::merge(&self.local_spline()?, squares).map_err(spline_err)?;
        Definition::from_local(self.placement.clone(), ts)
    }

    /// [`Definition::merge`] on a sheet with the sides `attached`, then their attachment rule
    /// ([`kt::merge_ruled`]), as [`Definition::attach_rule_closed`] gives it; with nothing attached,
    /// the merge alone. A merge the rule would undo (part of a line that runs on through an attached
    /// side's band) changes nothing, so the kernel refuses it, naming the line, with a tip.
    pub fn merge_ruled(&self, squares: &[(usize, [f64; 2])], attached: &[Attachment]) -> Result<Edited> {
        check_picks(squares)?;
        check_attached(attached, self)?;
        let ruled = kt::merge_ruled(&self.local_spline()?, squares, &sides(attached)).map_err(spline_err)?;
        let definition = Definition::from_local(self.placement.clone(), ruled.cage)?;
        Ok(Edited { definition, round_star: ruled.round_star, closed: ruled.closed })
    }

    /// The star points of the cage ([`kt::stars`]): their point indices, valences and notes. None
    /// on a cage of one chart.
    pub fn stars(&self) -> Result<Vec<kt::TStar>> {
        kt::stars(&self.local_spline()?).map_err(spline_err)
    }

    /// The sides of the sheet ([`kt::sides`]): every chart side not joined to another, with the
    /// control points along it and the side of the sheet it lies on.
    pub fn sheet_sides(&self) -> Result<Vec<kt::TSheetSide>> {
        kt::sides(&self.local_spline()?).map_err(spline_err)
    }

    /// The number of charts, chart 0 included.
    pub fn chart_count(&self) -> usize {
        self.charts.len().saturating_add(1)
    }

    /// The side of the sheet that chart `chart`'s side `side` lies on, as an attachment saves it
    /// ([`kt::sheet_run`]): the run of chart sides between two corners of the sheet, named by its
    /// lowest chart and that chart's side. `(0, side)` on a cage of one chart; refused for a chart
    /// the cage does not have, a side joined to another chart, and a loop round a ring of charts.
    pub fn sheet_run(&self, chart: usize, side: Side) -> Result<(usize, Side)> {
        let (c, s) = kt::sheet_run(&self.local_spline()?, chart, side.kernel()).map_err(spline_err)?;
        Ok((c, Side::from_kernel(s)))
    }

    /// Whether the cage is an atlas: several charts, or one joined to itself. Its sides are then
    /// named by their runs; on a cage of one chart each side is its own.
    pub fn is_atlas(&self) -> bool {
        !self.charts.is_empty() || !self.joins.is_empty()
    }

    /// Each of `attached`'s sides named by its run ([`Definition::sheet_run`]), from one check of
    /// the cage: an error for a name that is no side of the sheet. Refused as a whole only when
    /// the cage itself is.
    fn runs_of(&self, attached: &[Attachment]) -> Result<Vec<Result<(usize, Side)>>> {
        let ts = self.local_spline()?;
        Ok(attached
            .iter()
            .map(|a| kt::sheet_run(&ts, a.chart, a.side.kernel()).map(|(c, s)| (c, Side::from_kernel(s))).map_err(spline_err))
            .collect())
    }

    /// `attached` with each side named as it is saved: by the run its chart side lies on
    /// ([`Definition::sheet_run`]). On a cage of one chart, `attached` as it is.
    pub fn named_by_run(&self, attached: &[Attachment]) -> Result<Vec<Attachment>> {
        if !self.is_atlas() {
            return Ok(attached.to_vec());
        }
        let mut out = attached.to_vec();
        for (a, run) in out.iter_mut().zip(self.runs_of(attached)?) {
            (a.chart, a.side) = run?;
        }
        Ok(out)
    }

    /// `attached` as saved, read with each side named by its run where it names one
    /// ([`Definition::named_by_run`]), so a side saved under another name of its run (a file
    /// written by hand, `timeline.edit`) is found by either. A name that is no side of the sheet,
    /// every name of a cage the kernel refuses, and a list longer than the charts have sides, are
    /// kept as saved, for the build to refuse.
    pub fn read_by_run(&self, attached: &[Attachment]) -> Vec<Attachment> {
        // More than the charts have sides is refused by the build ([`check_attached`]): not read
        // here, so a hostile list costs no kernel call per entry.
        if !self.is_atlas() || attached.len() > Side::ALL.len().saturating_mul(self.chart_count()) {
            return attached.to_vec();
        }
        let Ok(runs) = self.runs_of(attached) else { return attached.to_vec() };
        let mut out = attached.to_vec();
        for (a, run) in out.iter_mut().zip(runs) {
            if let Ok((chart, side)) = run {
                (a.chart, a.side) = (chart, side);
            }
        }
        out
    }

    /// The sheet: this T-spline in the feature's frame, its grid lines carried across so it is one
    /// tensor face ([`kt::sheet`]).
    pub fn sheet(&self) -> Result<solidcraft_kernel::Body> {
        self.sheet_noted().map(|(body, _)| body)
    }

    /// [`Definition::sheet`], with the note its result carries from the same build ([`star_note`]):
    /// none unless a star point's ring is degenerate.
    pub fn sheet_noted(&self) -> Result<(solidcraft_kernel::Body, Option<String>)> {
        let (body, notes) = kt::sheet_noted(&self.placed_spline()?, true)?;
        Ok((body, star_note(&notes)))
    }

    /// The cage's net from one build of the kernel's T-spline ([`kt::net`]): its lines, its squares
    /// with their points in the feature's frame, its frame points, star points and sheet sides,
    /// each as [`Definition::net_lines`], [`Definition::squares`], [`Definition::frame_points`],
    /// [`Definition::stars`] and [`Definition::sheet_sides`] give it. The point indices are the
    /// saved ones, whatever the frame.
    pub fn net(&self) -> Result<kt::TNet> {
        kt::net(&self.placed_def()?).map_err(spline_err)
    }

    /// This T-spline refined, its surface unchanged, so each side `attached` ties can take its
    /// order ([`kt::attach_rule`]); itself when nothing is attached. Refused, before the kernel is
    /// asked, for attachments it cannot take: G1 and G2 across a linear side among them.
    pub fn attach_rule(&self, attached: &[Attachment]) -> Result<Definition> {
        self.attach_rule_closed(attached).map(|e| e.definition)
    }

    /// [`Definition::attach_rule`], with the grid lines added first to close the cage to
    /// analysis-suitability, which moves the sheet slightly where they go (none when it was
    /// suitable already, or nothing is attached), and the star points whose rings that closure
    /// split first ([`Edited`]).
    pub fn attach_rule_closed(&self, attached: &[Attachment]) -> Result<Edited> {
        check_attached(attached, self)?;
        if attached.is_empty() {
            return Ok(Edited { definition: self.clone(), round_star: Vec::new(), closed: Vec::new() });
        }
        let ruled = kt::attach_rule(&self.local_spline()?, &sides(attached)).map_err(spline_err)?;
        let definition = Definition::from_local(self.placement.clone(), ruled.cage)?;
        Ok(Edited { definition, round_star: ruled.round_star, closed: ruled.closed })
    }

    /// Whether each control point is locked by `attached` ([`kt::locked`]): set by the
    /// attachment, so a move may not take it. None is locked when nothing is attached.
    pub fn locked(&self, attached: &[Attachment]) -> Result<Vec<bool>> {
        if attached.is_empty() {
            return Ok(vec![false; self.points.len()]);
        }
        check_attached(attached, self)?;
        kt::locked(&self.local_spline()?, &sides(attached)).map_err(spline_err)
    }

    /// The sheet with the sides `attached` ties met on their chains ([`kt::attached_sheet`]), one
    /// chain per attachment (its target body, or its curves), in the feature's frame as the sheet
    /// is.
    pub fn attached_sheet(&self, attached: &[Attachment], chains: Vec<Chain<'_>>) -> Result<kt::TAttached<Body>> {
        check_attached(attached, self)?;
        if attached.is_empty() || chains.len() != attached.len() {
            return Err(invalid("an attached T-spline needs one chain for each attached side"));
        }
        let ts = self.placed_spline()?;
        let mut ties: Vec<kt::TTie<'_, Body>> = Vec::with_capacity(attached.len());
        for (a, chain) in attached.iter().zip(chains) {
            let chain = match (&a.to, chain) {
                (AttachTo::Edges { edges, edge_names, .. }, Chain::Body(target)) => {
                    let pins = a.pins.iter().map(|p| (p.edge.0, p.face.0)).collect();
                    // Each per-edge order by the pick its edge's name is saved under: the kernel
                    // finds that pick's edge as it finds the chain's.
                    let mut orders = Vec::with_capacity(a.edge_orders.len());
                    for e in &a.edge_orders {
                        let k = edge_names.iter().position(|n| *n == e.edge_name).ok_or_else(|| {
                            invalid(format!(
                                "{}: edge {} has its own order but is not on its chain: {PICK_AGAIN}",
                                side_name(a.chart, a.side),
                                e.edge_name
                            ))
                        })?;
                        orders.push((k, e.order));
                    }
                    kt::TChain::Edges { target, edges: crate::plain(edges), pins, orders }
                }
                (AttachTo::Curves { .. }, Chain::Curves(curves)) => kt::TChain::Curves(curves),
                _ => return Err(invalid(format!("{}'s chain is not of the kind it saves", side_name(a.chart, a.side)))),
            };
            ties.push(kt::TTie {
                side: a.side.kernel(),
                chart: a.chart,
                order: a.order,
                chain,
                band: a.band.map_or(kt::TBand::Spread, Band::kernel),
            });
        }
        Ok(kt::attached_sheet(&ts, &ties)?)
    }

    /// This T-spline with the picked cage points' weights (`picks`, points the user sees) changed
    /// by `change`, each point keeping its place, and the hidden frame points taking their share
    /// so the sheet's edge follows its edge points ([`kt::weighted`]). The grid does not change.
    /// Refused, before the kernel is asked: no pick or too many, a factor or weight that is not a
    /// positive number, a new weight outside [`MIN_WEIGHT`] to [`MAX_WEIGHT`], and a point a side of
    /// `attached` locks (naming the side, and the point where `frame`, from the feature's frame into
    /// the world, shows it; with `built_locks`, the build's mask where an edge has its own order,
    /// only the points it locks too); then the kernel's refusals, and a cage it will not build
    /// (star faces whose weights are not provably positive).
    pub fn weighted(
        &self,
        picks: &[usize],
        change: WeightChange<'_>,
        attached: &[Attachment],
        built_locks: Option<&[bool]>,
        frame: &crate::Mat,
    ) -> Result<Definition> {
        if picks.is_empty() || picks.len() > MAX_POINTS {
            return Err(invalid(format!("pick 1 to {MAX_POINTS} control points to weight")));
        }
        let positive = |w: f64| w.is_finite() && w > 0.0;
        let olds =
            picks.iter().map(|&k| self.weights.get(k).copied().ok_or_else(|| invalid(format!("no cage point {k}")))).collect::<Result<Vec<f64>>>()?;
        let news: Vec<f64> = match change {
            WeightChange::By(f) if positive(f) => olds.iter().map(|w| w * f).collect(),
            WeightChange::To(ws) if ws.len() != picks.len() => return Err(invalid("give one weight for each picked point")),
            WeightChange::To(ws) if ws.iter().all(|w| positive(*w)) => ws.to_vec(),
            _ => return Err(invalid("A weight must be a positive number.")),
        };
        if let Some(w) = news.iter().find(|w| !(MIN_WEIGHT..=MAX_WEIGHT).contains(*w)) {
            return Err(invalid(format!("Weights go from 1/8 to 8; {} is past that. Tip: keep weights within that range.", rounded(*w))));
        }
        for a in attached {
            // A side's rows, at its highest order; where an edge has its own order, only those the
            // build locks among them (`built_locks`, per piece of the chain).
            let locked = self.locked(std::slice::from_ref(a))?;
            let held = |k: usize| locked.get(k).copied().unwrap_or(false) && built_locks.is_none_or(|b| b.get(k).copied().unwrap_or(false));
            if let Some(p) = picks.iter().find(|k| held(**k)).and_then(|k| self.placed_points().get(*k).copied()) {
                let side = side_name(a.chart, a.side);
                let chain = if a.body().is_some() { "edges" } else { "curves" };
                let at = crate::apply_point(frame, p);
                return Err(invalid(format!(
                    "Point ({}, {}, {}) follows {side}'s {chain}, so its weight is fixed. Tip: detach {side} to change it.",
                    rounded(at.x),
                    rounded(at.y),
                    rounded(at.z)
                ))
                .at(crate::kernel::failure::location::Site::point(at)));
            }
        }
        let made = kt::weighted(&self.local_spline()?, picks, change).map_err(spline_err)?;
        if made.weights.len() != self.weights.len() {
            return Err(invalid("the kernel gave back a weight count other than the cage's"));
        }
        let mut out = self.clone();
        out.weights = made.weights;
        for (k, p) in made.moved {
            let slot = out.points.get_mut(k).ok_or_else(|| invalid(format!("no cage point {k}")))?;
            *slot = p;
        }
        out.local_spline()?;
        Ok(out)
    }

    /// The factors the picked cage points' weights may be scaled by ([`kt::weight_range`]): every
    /// factor from `min` to `max` builds, with every weight within [`MIN_WEIGHT`] to
    /// [`MAX_WEIGHT`].
    pub fn weight_range(&self, picks: &[usize]) -> Result<kt::TWeightRange> {
        if picks.is_empty() || picks.len() > MAX_POINTS {
            return Err(invalid(format!("pick 1 to {MAX_POINTS} control points to weight")));
        }
        kt::weight_range(&self.local_spline()?, picks).map_err(spline_err)
    }

    /// This T-spline with the grid and points of `cage`, a fitted cage in the feature's frame (as
    /// [`kt::attached_sheet`] gives it back), taken back into this definition's own frame: what an
    /// edit saves, so the saved cage keeps the last fit.
    pub fn fitted(&self, cage: TSplineDef) -> Result<Definition> {
        let mut ts = cage;
        ts.points = ts.points.into_iter().map(|p| self.placement.local_point(p)).collect();
        Definition::from_local(self.placement.clone(), ts)
    }
}

impl crate::walk::Walk for Definition {
    fn walk_refs<'a>(&'a self, _f: &mut dyn FnMut(crate::walk::RefItem<'a>)) {}
    fn walk_refs_mut<'a>(&'a mut self, _f: &mut dyn FnMut(crate::walk::RefItemMut<'a>)) {}
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(crate::walk::GeoItem<'a>)) {
        f(crate::walk::Geo::Pos(&self.placement.origin));
        for axis in &self.placement.axes {
            f(crate::walk::Geo::Dir(axis));
        }
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(crate::walk::GeoItemMut<'a>)) {
        f(crate::walk::Geo::Pos(&mut self.placement.origin));
        for axis in &mut self.placement.axes {
            f(crate::walk::Geo::Dir(axis));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_reference_message_reads_back_with_what_is_gone_and_its_tip() {
        for reference in ["side t0's edge F1:+y|F1:+z", "F1:+y|F1:+z"] {
            for lost in [None, Some("edge made by \"Cut2\"")] {
                let error = match lost {
                    Some(lost) => DocError::reselect_described(reference, lost),
                    None => DocError::reselect(reference),
                };
                let message = error.in_feature("Sheet").to_string();
                assert_eq!(message.contains(". Tip: "), LostTip::of(reference).is_some(), "{message}");
                assert_eq!(crate::reselect_parts(&message), Some(("Sheet", reference)), "{message}");
                assert_eq!(crate::reselect_lost(&message), lost, "{message}");
                assert_eq!(crate::reselect_parts(&format!("{message} later")), None);
            }
        }
    }

    fn flat(spans: [usize; 2]) -> Definition {
        Definition::flat(Placement::default(), [100.0, 60.0], spans, 3).unwrap()
    }

    /// A flat cage saves and reads back the same; split and merged back, it is the same
    /// definition; a frame point cannot be picked or moved. The maths is solidcore's own tests'.
    #[test]
    fn a_definition_round_trips_and_its_edits_go_through_the_cage() {
        let d = flat([4, 4]);
        let json = serde_json::to_value(&d).unwrap();
        assert_eq!(serde_json::from_value::<Definition>(json).unwrap(), d);
        let r = d.split(&[(0, [1.5, 1.5])]).unwrap();
        assert_eq!(r.points.len(), d.points.len() + 5);
        assert_eq!(r.merge(&[[1.25, 1.25], [1.75, 1.25], [1.25, 1.75], [1.75, 1.75]].map(|q| (0, q))).unwrap(), d);
        // Grid lines −1…5 each way, vertex (i, j) number 7j + i: the cage corner is vertex 8.
        assert_eq!(d.nearest_point(Vec3::new(-30.0, -30.0, 0.0)), Some(8), "a pick past the corner takes the cage corner, not a frame point");
        assert!(d.moved(&[(0, Vec3::new(0.0, 0.0, 1.0))]).is_err(), "vertex 0 is a frame point");
        assert!(d.split(&[]).is_err());
        assert!(d.merge(&[(0, [0.5, 0.5])]).is_err());
        assert!(d.split(&[(1, [1.5, 1.5])]).is_err(), "a cage of one chart has no chart 1");
    }

    /// A cubic cage over grid lines −1…7 along s and −1…5 along t (unit knots), its points
    /// `(10 s, 10 t, 0)`, cut along the full column s = 3 into two charts joined there: chart 1's
    /// rows are carried from chart 0 (`null` but its first), and the 7 points on the join are
    /// listed once, chart 0's first.
    fn two_charts() -> Definition {
        let lines = |a: i32, b: i32| (a..=b).map(f64::from).collect::<Vec<_>>();
        let tensor = |ns: usize, nt: usize| {
            let columns = (0..ns).map(|i| Run::Column([i, 0, nt - 1]));
            columns.chain((0..nt).map(|j| Run::Row([j, 0, ns - 1]))).collect::<Vec<_>>()
        };
        let (rows, left, right) = (lines(-1, 5), lines(-1, 3), lines(4, 7));
        let at = |s: f64, t: f64| Vec3::new(10.0 * s, 10.0 * t, 0.0);
        let points: Vec<Vec3> = rows
            .iter()
            .flat_map(|&t| left.iter().map(move |&s| at(s, t)))
            .chain(rows.iter().flat_map(|&t| right.iter().map(move |&s| at(s, t))))
            .collect();
        Definition {
            placement: Placement::default(),
            degree: [3, 3],
            s: left,
            t: rows,
            runs: tensor(5, 7),
            charts: vec![Chart {
                s: lines(3, 7).into_iter().map(Some).collect(),
                t: std::iter::once(Some(-1.0)).chain(std::iter::repeat_n(None, 6)).collect(),
                runs: tensor(5, 7),
            }],
            joins: vec![Join { a: (0, Side::S1), b: (1, Side::S0) }],
            weights: vec![1.0; points.len()],
            points,
        }
    }

    /// A cage of two charts saves its charts and joins and reads back the same: a
    /// carried knot value is `null`, a join `{"a": [chart, side], "b": [chart, side]}`; the kernel
    /// takes it, and a split in chart 1 merged back gives it back. A cage of one chart saves no
    /// `charts` or `joins` key, as before; more charts than the limit are refused.
    #[test]
    fn a_cage_of_several_charts_round_trips_and_one_chart_saves_as_before() {
        let d = two_charts();
        let json = serde_json::to_value(&d).unwrap();
        assert_eq!(json["joins"], serde_json::json!([{"a": [0, "s1"], "b": [1, "s0"]}]), "{json}");
        assert_eq!(json["charts"][0]["t"][0], serde_json::json!(-1.0), "{json}");
        assert!(json["charts"][0]["t"][1].is_null(), "a carried value is null: {json}");
        assert_eq!(serde_json::from_value::<Definition>(json).unwrap(), d);
        d.local_spline().unwrap();
        let split = d.split(&[(1, [4.5, 1.5])]).unwrap();
        assert_eq!(split.points.len(), d.points.len() + 5);
        assert_eq!(split.merge(&[[4.25, 1.25], [4.75, 1.25], [4.25, 1.75], [4.75, 1.75]].map(|q| (1, q))).unwrap(), d);
        let squares = d.squares().unwrap();
        assert!(squares.iter().any(|q| q.chart == 1) && squares.iter().all(|q| q.star.is_none()));

        let one = serde_json::to_value(flat([2, 2])).unwrap();
        let mut keys: Vec<&str> = one.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
        keys.sort_unstable();
        assert_eq!(keys, ["degree", "placement", "points", "runs", "s", "t", "weights"], "a cage of one chart saves as before: {one}");

        let mut many = d.clone();
        many.charts = vec![d.charts[0].clone(); MAX_CHARTS];
        assert!(matches!(many.local_spline(), Err(DocError::Invalid(m)) if m.contains("charts")));
        let mut unknown = serde_json::to_value(&d).unwrap();
        unknown["charts"][0]["extra"] = serde_json::json!(1);
        assert!(serde_json::from_value::<Definition>(unknown).is_err(), "a chart's unknown key is refused");
    }

    /// A plain sheet as 0.69 wrote it (that release's own fixture, with every key it always saved):
    /// it reads as a sheet with nothing attached and no start, builds its cage, and saves again to
    /// the same keys and values, so a design from 0.69 needs no migration.
    #[test]
    fn a_plain_sheet_saved_by_0_69_opens_and_saves_the_same() {
        let saved: serde_json::Value = serde_json::from_str(
            r#"{"type":"surface_tspline","definition":{
                "placement":{"origin":[2.0,3.0,4.0],"axes":[[1.0,0.0,0.0],[0.0,1.0,0.0],[0.0,0.0,1.0]]},
                "degree":[1,1],"s":[0.0,1.0],"t":[0.0,1.0],
                "runs":[{"column":[0,0,1]},{"column":[1,0,1]},{"row":[0,0,1]},{"row":[1,0,1]}],
                "points":[[0.0,0.0,0.0],[10.0,0.0,0.0],[0.0,10.0,0.0],[10.0,10.0,0.0]],
                "weights":[1.0,1.0,1.0,1.0]}}"#,
        )
        .unwrap();
        let read: crate::FeatureKind = serde_json::from_value(saved.clone()).unwrap();
        let crate::FeatureKind::SurfaceTspline { definition, attached, sewn: None, start: None } = &read else {
            panic!("not a plain sheet: {read:?}");
        };
        assert!(attached.is_empty() && definition.charts.is_empty() && definition.joins.is_empty());
        definition.local_spline().unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), saved);
    }

    /// An attachment saves its side and order as words and reads back the same, with no
    /// `edge_orders` key where no edge has its own order; a sheet with no attachment saves no
    /// `attached` key, as before attachments; one with an attachment reads
    /// back with it. G1 on a linear cage, a side attached twice and an empty chain are refused
    /// before the kernel is asked.
    #[test]
    fn an_attachment_round_trips_and_a_sheet_without_one_saves_as_before() {
        let at = Position(Vec3::new(5.0, 0.0, 10.0));
        let a = Attachment {
            side: Side::T0,
            chart: 0,
            to: AttachTo::Edges { body: BodyName::from("Box1"), edges: vec![at], edge_names: vec!["F1:side:y0|F1:top".into()] },
            order: Continuity::G1,
            pins: vec![FacePin {
                edge: at,
                edge_name: "F1:side:y0|F1:top".into(),
                face: Position(Vec3::new(5.0, 5.0, 10.0)),
                face_name: String::new(),
            }],
            edge_orders: Vec::new(),
            band: None,
        };
        let json = serde_json::to_value(&a).unwrap();
        assert_eq!(json["side"], "t0", "{json}");
        assert_eq!(json["order"], "g1", "{json}");
        assert_eq!(json["edge_names"], serde_json::json!(["F1:side:y0|F1:top"]), "{json}");
        assert!(json["pins"][0].get("face_name").is_none(), "a face without a name saves no key: {json}");
        assert!(json.get("chart").is_none(), "chart 0 saves no key: {json}");
        assert_eq!(serde_json::from_value::<Attachment>(json).unwrap(), a);
        // An attachment to edges saves exactly as before curves: its keys in this order.
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            r#"{"side":"t0","body":"Box1","edges":[[5.0,0.0,10.0]],"edge_names":["F1:side:y0|F1:top"],"order":"g1","pins":[{"edge":[5.0,0.0,10.0],"edge_name":"F1:side:y0|F1:top","face":[5.0,5.0,10.0]}]}"#
        );
        let bare = Attachment { pins: Vec::new(), ..a.clone() };
        assert!(serde_json::to_value(&bare).unwrap().get("pins").is_none(), "no pins, no key");
        assert!(serde_json::to_value(&a).unwrap().get("edge_orders").is_none(), "no edge of its own order, no key: saved as before");
        // A band is saved only when given: a fraction, or "spread"; none is Spread too.
        assert!(serde_json::to_value(&a).unwrap().get("band").is_none(), "no band, no key");
        for (band, word) in [(Band::Thin(0.25), serde_json::json!(0.25)), (Band::SPREAD, serde_json::json!("spread"))] {
            let banded = Attachment { band: Some(band), ..a.clone() };
            let json = serde_json::to_value(&banded).unwrap();
            assert_eq!(json["band"], word, "{json}");
            assert_eq!(serde_json::from_value::<Attachment>(json).unwrap(), banded, "the band reads back as written");
        }
        // A copy renumbers the features its names hold.
        let mut copied = a.clone();
        copied.remap_names(&[(1, 7)].into_iter().collect(), &Default::default());
        assert!(matches!(&copied.to, AttachTo::Edges { edge_names, .. } if *edge_names == ["F7:side:y0|F7:top"]), "{copied:?}");
        assert_eq!(copied.pins[0].edge_name, "F7:side:y0|F7:top", "{copied:?}");
        assert!(copied.pins[0].face_name.is_empty(), "an empty name stays empty");

        let plain = crate::FeatureKind::SurfaceTspline { definition: Box::new(flat([2, 2])), attached: Vec::new(), sewn: None, start: None };
        let v = serde_json::to_value(&plain).unwrap();
        assert!(v.get("attached").is_none(), "a sheet without attachments saves as before: {v}");
        assert_eq!(serde_json::from_value::<crate::FeatureKind>(v).unwrap(), plain);
        let tied = crate::FeatureKind::SurfaceTspline { definition: Box::new(flat([2, 2])), attached: vec![a.clone()], sewn: None, start: None };
        let v = serde_json::to_value(&tied).unwrap();
        assert_eq!(v["attached"][0]["side"], "t0", "{v}");
        assert_eq!(serde_json::from_value::<crate::FeatureKind>(v).unwrap(), tied);

        // A side along sketch curves saves `curves` in place of the chain's
        // keys, `{"sketch": id, "curve": id}` each, and reads back the same; it takes G0 only, no
        // pins and no curve twice, refused before the kernel is asked. A copy renumbers its
        // sketches, as a sweep's path's; a curve cut in its sketch is followed by its pieces.
        let rail = |curve: &str| AttachedCurve { sketch: SketchId(3), curve: curve.into() };
        let along = Attachment {
            side: Side::T1,
            chart: 0,
            to: AttachTo::Curves { curves: vec![rail("w1")] },
            order: Continuity::G0,
            pins: Vec::new(),
            edge_orders: Vec::new(),
            band: None,
        };
        assert_eq!(serde_json::to_string(&along).unwrap(), r#"{"side":"t1","curves":[{"sketch":3,"curve":"w1"}],"order":"g0"}"#);
        assert_eq!(serde_json::from_str::<Attachment>(r#"{"side":"t1","curves":[{"sketch":3,"curve":"w1"}],"order":"g0"}"#).unwrap(), along);
        assert_eq!(along.body(), None);
        for (bad, words) in [
            (r#"{"side":"t1","body":"B","edges":[[0,0,0]],"curves":[{"sketch":3,"curve":"w1"}],"order":"g0"}"#, "not both"),
            (r#"{"side":"t1","edges":[[0,0,0]],"order":"g0"}"#, "needs `body`"),
            (r#"{"side":"t1","order":"g0"}"#, "needs `body` and `edges`"),
        ] {
            let read = serde_json::from_str::<Attachment>(bad).map_err(|e| e.to_string());
            assert!(read.as_ref().is_err_and(|e| e.contains(words)), "{bad}: {read:?}");
        }
        let cubic = flat([2, 2]);
        let refused = |a: Attachment| match check_attached(&[a], &cubic) {
            Err(DocError::Invalid(m)) => m,
            other => format!("not refused: {other:?}"),
        };
        assert!(refused(Attachment { order: Continuity::G1, ..along.clone() }).starts_with("Side t1 is attached to sketch curves"));
        assert!(refused(Attachment { pins: a.pins.clone(), ..along.clone() }).contains("no faces to pin"));
        assert!(refused(Attachment { to: AttachTo::Curves { curves: vec![rail("w1"), rail("w1")] }, ..along.clone() }).contains("twice"));
        assert!(refused(Attachment { to: AttachTo::Curves { curves: Vec::new() }, ..along.clone() }).contains("1 to"));
        let mut doc = crate::Document::new("Curves");
        let kind = crate::FeatureKind::SurfaceTspline { definition: Box::new(flat([2, 2])), attached: vec![along.clone()], sewn: None, start: None };
        assert_eq!(kind.input_sketches(), vec![3], "the sheet is built from the curve's sketch");
        let id = doc.add_feature(kind, None).unwrap();
        let mut copied = doc.feature(id).unwrap().clone();
        let none = std::collections::BTreeMap::new();
        copied.remap_clone(&[(3, 9)].into_iter().collect(), &none, &none, &none, None).unwrap();
        let crate::FeatureKind::SurfaceTspline { attached, .. } = &copied.kind else { panic!("a T-spline Surface") };
        assert_eq!(attached[0].to, AttachTo::Curves { curves: vec![AttachedCurve { sketch: SketchId(9), curve: "w1".into() }] });
        doc.follow_split_curve(3, "w1", &["w1".into(), "w4".into()]);
        let crate::FeatureKind::SurfaceTspline { attached, .. } = &doc.feature(id).unwrap().kind else { panic!("a T-spline Surface") };
        assert_eq!(attached[0].to, AttachTo::Curves { curves: vec![rail("w1"), rail("w4")] }, "the cut curve's pieces, in its place");

        assert_eq!(Side::parse("S1"), Some(Side::S1));
        assert_eq!(Side::parse("u0"), None);
        let linear = Definition::flat(Placement::default(), [10.0, 10.0], [2, 2], 1).unwrap();
        assert!(matches!(linear.attach_rule(std::slice::from_ref(&bare)), Err(DocError::Invalid(m)) if m.contains("G0 only")));
        // The rule is the degree across the side: linear along s, cubic along t, s0 takes G0 only
        // and t0 is not refused for it.
        let g1 = |side| Attachment { side, ..bare.clone() };
        let mut mixed = flat([2, 2]);
        mixed.degree = [1, 3];
        assert!(matches!(check_attached(&[g1(Side::S0)], &mixed), Err(DocError::Invalid(m)) if m.contains("G0 only")));
        assert!(!matches!(check_attached(&[g1(Side::T0)], &mixed), Err(DocError::Invalid(m)) if m.contains("G0 only")));
        assert_eq!((Side::S1.degree_across([1, 3]), Side::T1.degree_across([1, 3])), (1, 3));
        let cubic = flat([2, 2]);
        assert!(cubic.attach_rule(&[bare.clone(), bare.clone()]).is_err(), "a side attached twice");
        let empty = AttachTo::Edges { body: BodyName::from("Box1"), edges: Vec::new(), edge_names: Vec::new() };
        assert!(cubic.attach_rule(&[Attachment { to: empty, ..bare.clone() }]).is_err(), "an empty chain");
        let other = Attachment { chart: 1, ..bare.clone() };
        assert!(matches!(cubic.attach_rule(std::slice::from_ref(&other)), Err(DocError::Invalid(m)) if m.contains("no chart 1")));
        // On a cage of one chart each side is its own side of the sheet: attachments are saved as
        // they were before charts.
        assert_eq!(cubic.named_by_run(std::slice::from_ref(&bare)).unwrap(), vec![bare.clone()]);
        for side in Side::ALL {
            assert_eq!(cubic.sheet_run(0, side).unwrap(), (0, side));
        }
    }

    /// Per-edge orders: one edge at Tangent saves `{edge, edge_name, order}`
    /// after the side's order and reads back the same (a side without one saves no key, as
    /// `an_attachment_round_trips_and_a_sheet_without_one_saves_as_before` pins). The side's
    /// highest order is the rule's, so Tangent on one edge of a side the cage is linear across is
    /// refused, as is any edge order above Touch on sketch curves and two orders for one edge. A
    /// copy renames the edge's name with the chain's.
    #[test]
    fn per_edge_orders_round_trip_and_set_the_sides_rule() {
        let (left, front) = (Position(Vec3::new(0.0, -5.0, 10.0)), Position(Vec3::new(5.0, 0.0, 10.0)));
        let names = || vec!["F1:side:x0|F1:top".to_string(), "F1:side:y0|F1:top".to_string()];
        let a = Attachment {
            side: Side::T0,
            chart: 0,
            to: AttachTo::Edges { body: BodyName::from("Box1"), edges: vec![left, front], edge_names: names() },
            order: Continuity::G0,
            pins: Vec::new(),
            edge_orders: Vec::new(),
            band: None,
        };
        let own = EdgeOrder { edge: front, edge_name: "F1:side:y0|F1:top".into(), order: Continuity::G1 };
        let tangent = Attachment { edge_orders: vec![own.clone()], ..a.clone() };
        let saved = serde_json::to_string(&tangent).unwrap();
        assert!(saved.ends_with(r#""order":"g0","edge_orders":[{"edge":[5.0,0.0,10.0],"edge_name":"F1:side:y0|F1:top","order":"g1"}]}"#), "{saved}");
        assert_eq!(serde_json::from_str::<Attachment>(&saved).unwrap(), tangent);
        assert_eq!(
            (tangent.top_order(), tangent.edge_order("F1:side:y0|F1:top"), tangent.edge_order("F1:side:x0|F1:top")),
            (Continuity::G1, Continuity::G1, Continuity::G0)
        );
        assert_eq!(sides(std::slice::from_ref(&tangent)), vec![(0, TSide::T0, Continuity::G1)], "the side's highest order");
        assert!(check_attached(std::slice::from_ref(&tangent), &flat([2, 2])).is_ok());

        let linear = Definition::flat(Placement::default(), [10.0, 10.0], [2, 2], 1).unwrap();
        let refused = |a: &Attachment, d: &Definition| match check_attached(std::slice::from_ref(a), d) {
            Err(DocError::Invalid(m)) => m,
            other => format!("not refused: {other:?}"),
        };
        assert!(refused(&tangent, &linear).contains("G0 only"));
        let curves = AttachTo::Curves { curves: vec![AttachedCurve { sketch: SketchId(3), curve: "w1".into() }] };
        assert!(refused(&Attachment { to: curves, ..tangent.clone() }, &flat([2, 2])).contains("Tangent and Curvature need a body's edges"));
        let twice = Attachment { edge_orders: vec![own.clone(), EdgeOrder { order: Continuity::G2, ..own.clone() }], ..a.clone() };
        assert!(refused(&twice, &flat([2, 2])).contains("two orders"));

        let mut copied = tangent.clone();
        copied.remap_names(&[(1, 7)].into_iter().collect(), &Default::default());
        assert_eq!(copied.edge_orders[0].edge_name, "F7:side:y0|F7:top", "{copied:?}");
    }

    /// A side of a pentagon: each side of the sheet is two kites'
    /// sides, kite 1's `t1` and kite 2's `s1` for the bottom one. An attachment on either part is
    /// saved named by the run's lowest chart, its `chart` key written; the rule and the locked
    /// points take it by either name, and both names at once are one side attached twice. A joined
    /// side and a chart the cage lacks are refused. The note and the flip pins name the chart.
    #[test]
    fn a_pentagons_side_is_saved_named_by_its_run() {
        let d = Definition::polygon(Placement::default(), 5, [20.0, 20.0], 2, 3).unwrap();
        assert_eq!(d.chart_count(), 5);
        assert_eq!(d.sheet_run(2, Side::S1).unwrap(), (1, Side::T1));
        assert_eq!(d.sheet_run(1, Side::T1).unwrap(), (1, Side::T1));
        assert!(d.sheet_run(0, Side::S0).is_err(), "a joined side is no side of the sheet");
        assert!(d.sheet_run(5, Side::S1).is_err(), "no chart 5");
        let sides = d.sheet_sides().unwrap();
        assert!(sides.iter().all(|q| q.run.is_some()), "{sides:?}");

        let a = Attachment {
            side: Side::S1,
            chart: 2,
            to: AttachTo::Edges {
                body: BodyName::from("Box1"),
                edges: vec![Position(Vec3::new(0.0, -8.0, 0.0))],
                edge_names: vec!["F1:side:y0|F1:top".into()],
            },
            order: Continuity::G1,
            pins: Vec::new(),
            edge_orders: Vec::new(),
            band: None,
        };
        let named = d.named_by_run(std::slice::from_ref(&a)).unwrap();
        assert_eq!((named[0].chart, named[0].side), (1, Side::T1), "named by the run's lowest chart");
        assert_eq!(Attachment { chart: a.chart, side: a.side, ..named[0].clone() }, a, "nothing else changes");
        let json = serde_json::to_value(&named[0]).unwrap();
        assert_eq!((&json["chart"], &json["side"]), (&serde_json::json!(1), &serde_json::json!("t1")), "{json}");
        assert_eq!(serde_json::from_value::<Attachment>(json).unwrap(), named[0]);

        let ruled = d.attach_rule_closed(&named).unwrap();
        assert_eq!(ruled.definition, d.attach_rule(std::slice::from_ref(&a)).unwrap(), "either part names the side");
        let locked = d.locked(&named).unwrap();
        assert_eq!(locked, d.locked(std::slice::from_ref(&a)).unwrap());
        assert!(locked.iter().any(|l| *l) && !locked.iter().all(|l| *l), "the side's rows, not the rest");
        let twice = d.attach_rule(&[named[0].clone(), a.clone()]);
        assert!(
            matches!(&twice, Err(DocError::Invalid(m)) if m.contains("side t1 of chart 1 and side s1 of chart 2 are one side of the sheet")),
            "one side attached twice, by its two names, refused before the kernel builds: {twice:?}"
        );
        // Read by its run, a side saved under its other name is the run's; a name that is no side of
        // the sheet is kept as saved, for the build to refuse.
        let joined = Attachment { chart: 0, side: Side::S0, ..a.clone() };
        let read = d.read_by_run(&[a.clone(), joined.clone()]);
        assert_eq!(((read[0].chart, read[0].side), &read[1]), ((1, Side::T1), &joined));
        assert!(d.named_by_run(std::slice::from_ref(&joined)).is_err());
        assert_eq!(flat([2, 2]).read_by_run(std::slice::from_ref(&joined)), vec![joined.clone()], "one chart: as saved");
        assert!(d.attach_rule(std::slice::from_ref(&joined)).is_err(), "a joined side");
        assert!(matches!(d.attach_rule(&[Attachment { chart: 5, ..a.clone() }]), Err(DocError::Invalid(m)) if m.contains("no chart 5")));

        let seam = |chart| kt::TSeam {
            chart,
            side: TSide::T1,
            exact: false,
            gap: 0.01,
            angle: 0.01,
            curvature: 0.0,
            join_mismatch: 0.0,
            turned_back: [0, 5],
            tight_corners: None,
            ease_angle: 0.0,
            ease_curvature: 0.0,
            band: None,
        };
        let note = seam_note(&[seam(1)]).unwrap_or_default();
        assert!(note.starts_with("side t1 of chart 1 meets"), "{note}");
        assert!(!note.contains("join"), "no mismatch, no word of it: {note}");
        assert!(seam_note(&[seam(0)]).unwrap_or_default().starts_with("side t1 meets"), "chart 0 is named as before charts");
        let parted = seam_note(&[kt::TSeam { join_mismatch: 2e-4, ..seam(1) }]).unwrap_or_default();
        assert!(parted.contains("0.0002 mm where its charts' strips meet"), "{parted}");
        assert_eq!(seam_note(&[kt::TSeam { exact: true, ..seam(1) }]), None, "an exact seam has no note");
        // A round tube's fill: measured, not exact, and 3e-11 mm off. A warning of zeros says nothing.
        let nil = kt::TSeam { gap: 3e-11, angle: 0.0, ..seam(1) };
        assert_eq!(seam_note(std::slice::from_ref(&nil)), None);
        assert!(seam_note(&[kt::TSeam { gap: 1e-4, ..nil.clone() }]).unwrap_or_default().contains("0.0001 mm"));
        assert!(seam_note(&[kt::TSeam { gap: f64::NAN, ..nil }]).is_some(), "a gap that was not measured is told");
        let back = seam_note(&[kt::TSeam { exact: true, turned_back: [2, 5], ..seam(1) }]).unwrap_or_default();
        assert!(back.contains("beside side t1 of chart 1") && back.contains("at 2 of 5 grid lines"), "{back}");
        // A fill says the tightest of its corners with both radii, and tips only what it lacks.
        let corner = |bend, x| kt::TTightCorners { count: 2, at: Vec3::new(x, 5.0, 60.0), radius: 3.0, bend };
        let clean = kt::TSeam { exact: true, ..seam(0) };
        let told = [
            kt::TSeam { tight_corners: Some(corner(1.5, 1.0)), ..clean.clone() },
            kt::TSeam { tight_corners: Some(corner(0.0219, -2.0)), ..clean.clone() },
        ];
        let fill = |order, spans| Start {
            kind: StartKind::Fill,
            rim: Some(Rim { body: "Body1".into(), edges: Vec::new(), edge_names: Vec::new(), order, edge_orders: Vec::new(), corners: Vec::new() }),
            order: None,
            edge_orders: Vec::new(),
            spans,
            offsets: Vec::new(),
        };
        assert_eq!(told_note(std::slice::from_ref(&clean), None, &fill(Continuity::G1, 3)), None);
        let note = told_note(&told, None, &fill(Continuity::G1, 3)).unwrap_or_default();
        assert!(
            note.contains("(-2, 5, 60)") && note.contains("about 0.022 mm") && note.contains("about 3 mm") && note.contains("of 4 such corners"),
            "{note}"
        );
        for (order, spans, tip) in [
            (Continuity::G1, 3, "Tip: use a larger corner radius; Curvature with 6 or more spans can help too"),
            (Continuity::G1, 8, "Tip: use a larger corner radius; Curvature can help too"),
            (Continuity::G2, 3, "Tip: use a larger corner radius; 6 or more spans can help too"),
            (Continuity::G2, 6, "Tip: use a larger corner radius"),
        ] {
            let note = told_note(&told, None, &fill(order, spans)).unwrap_or_default();
            assert!(note.ends_with(tip), "{note}");
        }
        let at = Some(Vec3::new(1.0, 2.0, 3.0));
        let replaced = Start { kind: StartKind::Replace, rim: None, ..fill(Continuity::G0, 4) };
        let note = told_note(std::slice::from_ref(&clean), at, &replaced).unwrap_or_default();
        assert!(note.contains("the new surface turns over on itself near (1, 2, 3). Tip: move its points there back"), "{note}");
        let note = told_note(&[clean], at, &fill(Continuity::G1, 4)).unwrap_or_default();
        assert!(note.contains("turns over on itself near (1, 2, 3)") && note.ends_with("Tip: try another number of spans"), "{note}");
        let note = told_note(&told, at, &fill(Continuity::G1, 3)).unwrap_or_default();
        assert_eq!(note.matches("Tip:").count(), 1, "the corner's tip alone: {note}");
        // A saved thin band the build had no room for (a seam with no band) is told with the way out;
        // a side with none asked for has nothing to say.
        let exact = [kt::TSeam { exact: true, ..seam(1) }];
        assert_eq!(attached_note(&named, &exact), None);
        let thin = [Attachment { band: Some(Band::Thin(0.5)), ..named[0].clone() }];
        let told = attached_note(&thin, &exact).unwrap_or_default();
        assert!(told.contains("side t1 of chart 1") && told.contains("Tip:"), "{told}");
        let at = Vec3::new(0.0, -8.0, 0.0);
        let flip = kt::TFlip {
            chart: 1,
            side: TSide::T1,
            at,
            into: Vec3::new(0.0, -1.0, 0.0),
            faces: [Vec3::new(0.0, -9.0, 0.0), Vec3::new(0.0, -8.0, -1.0)],
            pinned: false,
        };
        let pinned = with_pin(&named, std::slice::from_ref(&flip), 1, Side::T1, at, Some(Vec3::new(0.0, -8.0, -2.0))).unwrap();
        assert_eq!(pinned[0].pins.len(), 1);
        assert_eq!(pinned[0].pins[0].face, Position(flip.faces[1]), "the other face");
        assert!(with_pin(&named, std::slice::from_ref(&flip), 2, Side::S1, at, None).is_err(), "saved by its run's name only");
        let elsewhere = kt::TFlip { chart: 3, ..flip };
        assert!(with_pin(&named, &[elsewhere], 1, Side::T1, at, None).is_err(), "another side's widget");
    }

    /// An attachment's chart survives a save, and a copy and paste, which renames what it names
    /// and keeps the rest.
    #[test]
    fn an_attachments_chart_survives_copy_and_paste() {
        let a = Attachment {
            side: Side::S1,
            chart: 1,
            to: AttachTo::Edges {
                body: BodyName::from("Box1"),
                edges: vec![Position(Vec3::new(5.0, 0.0, 10.0))],
                edge_names: vec!["F1:side:y0|F1:top".into()],
            },
            order: Continuity::G0,
            pins: Vec::new(),
            edge_orders: Vec::new(),
            band: None,
        };
        let json = serde_json::to_value(&a).unwrap();
        assert_eq!(json["chart"], 1, "{json}");
        assert_eq!(serde_json::from_value::<Attachment>(json).unwrap(), a);
        let mut doc = crate::Document::new("Copy");
        let kind = crate::FeatureKind::SurfaceTspline { definition: Box::new(two_charts()), attached: vec![a.clone()], sewn: None, start: None };
        let id = doc.add_feature(kind.clone(), None).unwrap();
        let mut copied = doc.feature(id).unwrap().clone();
        let none = std::collections::BTreeMap::new();
        copied.remap_clone(&[(1, 7)].into_iter().collect(), &none, &none, &none, None).unwrap();
        let crate::FeatureKind::SurfaceTspline { definition, attached, .. } = &copied.kind else { panic!("a T-spline Surface") };
        assert_eq!(**definition, two_charts(), "the charts and joins are copied as they are");
        assert_eq!(attached.len(), 1);
        assert_eq!((attached[0].side, attached[0].chart), (Side::S1, 1), "{attached:?}");
        assert!(matches!(&attached[0].to, AttachTo::Edges { edge_names, .. } if *edge_names == ["F7:side:y0|F7:top"]), "{attached:?}");
        let pasted: crate::FeatureKind = serde_json::from_value(serde_json::to_value(&copied.kind).unwrap()).unwrap();
        assert_eq!(pasted, copied.kind);
    }

    /// A pentagon start: five kites round one star point, saved as
    /// chart 0 and four more charts with five joins, and read back the same. The kernel makes it
    /// round its own origin, so the frame's origin moves to the middle of the 40 × 30 box whose
    /// corner the placement names, where the star point is. Its ring is the flat polygon's, so it
    /// carries no note; its sheet has two sides per kite. Four sides is the plain rectangle; side
    /// counts, sizes, spans and degrees the start does not take are refused, a cubic with one span
    /// by the kernel, naming its rule (Z) (the star point stands 2 squares from the side).
    #[test]
    fn a_polygon_start_has_one_star_point_at_its_middle() {
        let d = Definition::polygon(Placement::default(), 5, [40.0, 30.0], 3, 3).unwrap();
        assert_eq!((d.charts.len(), d.joins.len()), (4, 5));
        assert_eq!(d.placement.origin, Vec3::new(20.0, 15.0, 0.0), "the polygon's middle is the box's");
        let json = serde_json::to_value(&d).unwrap();
        assert_eq!(serde_json::from_value::<Definition>(json).unwrap(), d);
        let stars = d.stars().unwrap();
        assert_eq!(stars.len(), 1, "{stars:?}");
        assert_eq!(stars[0].valence, 5);
        assert_eq!(stars[0].note, None, "a flat polygon's ring is not degenerate");
        let (sheet, note) = d.sheet_noted().unwrap();
        assert_eq!((sheet.face_count(), note), (15, None), "three faces per kite, and no note");
        let net = d.net().unwrap();
        assert_eq!((net.stars, net.sides), (stars.clone(), d.sheet_sides().unwrap()), "the net from one build");
        assert_eq!((net.lines, net.frame), (d.net_lines().unwrap(), d.frame_points().unwrap()));
        assert_eq!(net.squares, d.squares().unwrap());
        let middle = d.placed_points()[stars[0].point];
        let off = middle - Vec3::new(20.0, 15.0, 0.0);
        assert!(off.x.abs().max(off.y.abs()).max(off.z.abs()) < 1e-12, "the star point is at {middle:?}");
        assert_eq!(d.sheet_sides().unwrap().len(), 10, "two sheet sides per kite");
        assert!(d.squares().unwrap().iter().any(|q| q.star == Some(stars[0].point)), "the squares at it name it");

        let four = Definition::polygon(Placement::default(), 4, [40.0, 30.0], 3, 3).unwrap();
        assert_eq!(four, Definition::flat(Placement::default(), [40.0, 30.0], [3, 3], 3).unwrap(), "four sides is the rectangle");
        assert!(four.stars().unwrap().is_empty());
        for (sides, size, spans, degree) in [
            (0, [40.0, 30.0], 3, 3),
            (2, [40.0, 30.0], 3, 3),
            (9, [40.0, 30.0], 3, 3),
            (usize::MAX, [40.0, 30.0], 3, 3),
            (5, [f64::NAN, 30.0], 3, 3),
            (5, [0.0, 30.0], 3, 3),
            (5, [40.0, 30.0], 0, 3),
            (5, [40.0, 30.0], MAX_SPANS + 1, 3),
            (5, [40.0, 30.0], 3, 2),
        ] {
            assert!(Definition::polygon(Placement::default(), sides, size, spans, degree).is_err(), "{sides} {size:?} {spans} {degree}");
        }
        let one = Definition::polygon(Placement::default(), 5, [40.0, 30.0], 1, 3);
        assert!(matches!(&one, Err(DocError::Invalid(m)) if m.contains("(Z)")), "{one:?}");
        assert!(Definition::polygon(Placement::default(), 5, [40.0, 30.0], 2, 1).is_ok(), "a linear start");
    }

    /// More than [`MAX_VALENCE`] charts round one point are refused before the kernel is asked:
    /// seventeen kites joined in a fan, each one's side s0 to the next one's t0, meet at their
    /// first corners. An octagon's eight are taken. The notes of star points are joined into one.
    #[test]
    fn too_many_charts_round_one_point_are_refused() {
        let d = Definition::polygon(Placement::default(), 8, [40.0, 30.0], 2, 3).unwrap();
        d.local_spline().unwrap();
        let n = MAX_VALENCE + 1;
        let mut fan = d.clone();
        fan.charts = vec![d.charts[0].clone(); n - 1];
        fan.joins = (0..n).map(|k| Join { a: (k, Side::S0), b: ((k + 1) % n, Side::T0) }).collect();
        let refused = fan.local_spline();
        assert!(matches!(&refused, Err(DocError::Invalid(m)) if m.contains("valence")), "{refused:?}");
        let mut hostile = d.clone();
        hostile.joins.push(Join { a: (usize::MAX, Side::S0), b: (0, Side::T0) });
        assert!(hostile.local_spline().is_err(), "a join to a chart the cage lacks");

        assert_eq!(star_note(&["a".to_string(), "b".to_string()]), Some("a; b".to_string()));
        assert_eq!(star_note(&[]), None);
    }

    #[test]
    fn hostile_saved_definitions_are_refused() {
        let d = flat([2, 2]);
        let mut bad = d.clone();
        bad.points.pop();
        assert!(bad.local_spline().is_err());
        let mut bad = d.clone();
        bad.weights[0] = -1.0;
        assert!(bad.local_spline().is_err());
        let mut bad = d.clone();
        bad.runs.push(Run::Column([99, 0, 1]));
        assert!(bad.local_spline().is_err());
        let mut bad = d.clone();
        bad.points[0].x = f64::NAN;
        assert!(bad.local_spline().is_err());
        let mut bad = d.clone();
        bad.s = vec![0.0; MAX_LINES + 1];
        assert!(bad.local_spline().is_err());
        // The library takes odd degrees up to 16; a T-spline Surface only 1 and 3, whose frame rule
        // it has. A 4 × 4 grid has the 7 lines each way the library needs for degree 5, so only the
        // degree check refuses it.
        let mut bad = flat([4, 4]);
        bad.degree = [5, 5];
        assert!(matches!(bad.local_spline(), Err(DocError::Invalid(m)) if m.contains("1 or 3")));
        assert!(d.moved(&[(999, Vec3::new(0.0, 0.0, 1.0))]).is_err());
        assert!(d.moved(&[(8, Vec3::new(f64::INFINITY, 0.0, 1.0))]).is_err());
        for (size, spans, degree) in [
            ([0.0, 1.0], [1, 1], 3),
            ([1.0, 1.0], [0, 1], 3),
            ([1.0, 1.0], [65, 1], 3),
            ([1.0, 1.0], [1, 1], 2),
            ([1.0, 1.0], [1, 1], 5),
            ([f64::NAN, 1.0], [1, 1], 3),
        ] {
            assert!(Definition::flat(Placement::default(), size, spans, degree).is_err(), "{size:?} {spans:?} {degree}");
        }
    }
}

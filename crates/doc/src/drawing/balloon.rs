//! A drawing's balloons (W26, #3874): each points at a part placed in its view's model, by an edge
//! of it, to number that part on the drawing. A balloon saves what it points at by name, never a
//! picked point, as a dimension does ([`super::dimension`]): when the model changes it follows the
//! part, or says what it lost, and it never moves to another part.
//!
//! - **The part** it numbers is the occurrence its edge's body is placed through: the full path,
//!   from the top. A body of the design itself is not a placed part, so no balloon points at one.
//! - **The arrow** ends on the middle of its edge, whichever way the kernel runs the edge.
//! - **The balloon** sits at a place on paper, in millimetres from its view's centre, so it moves
//!   with the view and not with the model.
//!
//! The number a balloon shows comes from a parts list, worked out and never saved: the one it names,
//! else its sheet's only one, else the drawing's only one ([`Drawing::parts_list_for`]). It keeps the
//! balloon whatever becomes of the row. A parts list's editor shows how many balloons point at each of
//! its rows ([`balloons_by_row`]), worked out the same way.
//!
//! The rules, beside the record's: a balloon is on one of the drawing's views; its edge reference
//! keeps a dimension's rules, with an occurrence path of 1 to [`crate::MAX_PLACEMENT_DEPTH`] ids; its place
//! is on paper ([`is_paper_coordinate`]); the list it names is one of the drawing's parts lists; at
//! most [`MAX_BALLOONS`] balloons, listed by id.
//!
//! [`Document::resolve_balloons`] finds each balloon's edge again as a dimension's is found
//! ([`super::dimension::Status`]): by name, strictly, and what it can't decide it says.
//! [`balloon_rows`] reads each balloon's number, the one rule for `drawing.balloon.inspect`
//! and the sheet, from the design its list's source means as the engine answers it ([`Design`]): a
//! list whose design can't be read numbers none.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_geom::drawing_view::is_paper_coordinate;
use solidcraft_geom::paper::MAX_SIDE_MM;
use solidcraft_geom::table::Ballooned;

use super::by_id::Record;
use super::dimension::{Lookup, ModelEdge, ModelFace, Reference, Status, check_edge, check_face};
use super::table::{Kind, PartsList};
use super::{Drawing, require};
use crate::bom::{self, Bom, Tree, Unlisted, item_text};
use crate::{DocError, Document, Model, ModelState, Result, ids};

/// The most balloons a drawing may have.
pub const MAX_BALLOONS: usize = 10_000;

/// Named face and interior point in the component's own coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    pub face: ModelFace,
    pub local: [f64; 3],
}

/// One balloon of a drawing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Balloon {
    #[serde(with = "crate::ids")]
    pub id: u64,
    /// The view it points into and moves with.
    #[serde(with = "crate::ids")]
    pub view: u64,
    /// The edge its arrow points at. Its occurrence path is the part the balloon numbers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<ModelEdge>,
    /// A filled dot on a face, mutually exclusive with an edge attachment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<Surface>,
    /// The balloon's centre, in millimetres of paper from its view's centre.
    pub at: [f64; 2],
    /// The parts list it names, when it names one.
    #[serde(default, with = "crate::ids::option", skip_serializing_if = "Option::is_none")]
    pub parts_list: Option<u64>,
    /// Where on its edge its arrow ends, as a part of the edge's length from its start (#22195);
    /// none, its middle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub along: Option<f64>,
    /// Manual override for where its arrow tip sits on paper, in millimetres from its view's centre;
    /// none places the arrow tip on `edge` (at `along`, or the edge's middle).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip: Option<[f64; 2]>,
}

impl Balloon {
    /// The part it numbers: the occurrences its edge's body is placed through, from the top.
    pub fn occurrence(&self) -> &[u64] {
        self.reference().map_or(&[], |r| r.path())
    }

    /// The geometry the balloon follows, absent on a malformed record.
    pub fn reference(&self) -> Option<Reference<'_>> {
        match (&self.edge, &self.surface) {
            (Some(edge), None) => Some(Reference::Edge(edge)),
            (None, Some(surface)) => Some(Reference::Face(&surface.face)),
            _ => None,
        }
    }
}

impl Record for Balloon {
    fn id(&self) -> u64 {
        self.id
    }
}

impl Drawing {
    /// The parts list balloon `b` reads, by its id: the one it names, else its sheet's only one, else
    /// the drawing's only one. With none to go by, the lists it could name, by id.
    pub fn parts_list_for(&self, b: &Balloon) -> std::result::Result<(u64, PartsList), Vec<u64>> {
        if let Some(named) = b.parts_list.and_then(|id| self.parts_lists().find(|(list, ..)| *list == id)) {
            return Ok((named.0, named.2));
        }
        self.only_parts_list(self.view(b.view).map(|v| v.sheet))
    }

    /// The parts list to go by when none is named, by its id: `sheet`'s only one, else the drawing's
    /// only one. With neither, the lists there are, by id. A balloon and a renumber both use it.
    pub fn only_parts_list(&self, sheet: Option<u64>) -> std::result::Result<(u64, PartsList), Vec<u64>> {
        let mut on_sheet = self.parts_lists().filter(|(_, on, _)| Some(*on) == sheet);
        if let (Some(only), None) = (on_sheet.next(), on_sheet.next()) {
            return Ok((only.0, only.2));
        }
        let mut lists = self.parts_lists();
        match (lists.next(), lists.next()) {
            (Some(only), None) => Ok((only.0, only.2)),
            _ => Err(self.parts_lists().map(|(id, ..)| id).collect()),
        }
    }

    /// Each parts list of the drawing: its id, its sheet and what it lists.
    fn parts_lists(&self) -> impl Iterator<Item = (u64, u64, PartsList)> + '_ {
        self.tables.iter().filter_map(|t| match t.kind {
            Kind::PartsList(list) => Some((t.id, t.sheet, list)),
            Kind::Revision => None,
        })
    }

    /// The balloons each parts list counts ([`Self::parts_list_for`]), by the list's id: each balloon's
    /// list worked out once. A list whose filter shows only what its sheet's balloons read
    /// ([`Ballooned::Sheet`]) counts only the balloons on its sheet. A balloon with no list to go by
    /// reads none.
    pub fn balloons_by_list(&self) -> HashMap<u64, Vec<&Balloon>> {
        let mut by_list: HashMap<u64, Vec<&Balloon>> = HashMap::new();
        for b in &self.balloons {
            let Ok((list, _)) = self.parts_list_for(b) else { continue };
            let sheet_only = self.tables.by_id(list).filter(|t| t.table.filter.ballooned == Some(Ballooned::Sheet)).map(|t| t.sheet);
            if sheet_only.is_none_or(|sheet| self.view(b.view).is_some_and(|v| v.sheet == sheet)) {
                by_list.entry(list).or_default().push(b);
            }
        }
        by_list
    }

    /// The balloons' rules (the module's notes). The views and the tables are checked first, so they
    /// are in id order here.
    pub(super) fn check_balloons(&self) -> Result<()> {
        self.balloons.check(MAX_BALLOONS, "balloon", |b| self.check_balloon(b))
    }

    fn check_balloon(&self, b: &Balloon) -> Result<()> {
        require(self.view(b.view).is_some(), || format!("it is on view {}, which the drawing doesn't have", ids::encode(b.view)))?;
        if let Some(list) = b.parts_list {
            let named = || format!("it names table {}, which isn't one of the drawing's parts lists", ids::encode(list));
            require(self.tables.by_id(list).is_some_and(|t| matches!(t.kind, Kind::PartsList(_))), named)?;
        }
        match (&b.edge, &b.surface) {
            (Some(edge), None) => check_edge(edge)?,
            (None, Some(surface)) => {
                check_face(&surface.face)?;
                require(surface.local.iter().all(|x| x.is_finite()) && b.along.is_none() && b.tip.is_none(), || {
                    "a face balloon has a finite point and no manual tip or edge fraction".into()
                })?;
            }
            _ => return Err(DocError::Invalid("a balloon requires exactly one edge or face".into())),
        }
        require(!b.occurrence().is_empty(), || {
            "a balloon points at a part placed as a component of an assembly: an edge with no `path` is on the design's own body, so place the part as a component and give its occurrence in the edge's `path`".into()
        })?;
        require(b.along.is_none_or(|t| (0.0..=1.0).contains(&t)), || "where its arrow ends along its edge is a part of it from 0 to 1".into())?;
        if let Some([tx, ty]) = b.tip {
            require(is_paper_coordinate(tx) && is_paper_coordinate(ty), || format!("its arrow tip is at most {MAX_SIDE_MM} mm on paper"))?;
        }
        let [x, y] = b.at;
        require(is_paper_coordinate(x) && is_paper_coordinate(y), || format!("its place is at most {MAX_SIDE_MM} mm on paper"))
    }
}

/// How many of `balloons`, those that read one parts list ([`Drawing::balloons_by_list`]), point at
/// each of its rows, by item ("1.2"): every row of `listed` (that list, made from `tree` with its
/// members) in its order, 0 included. A balloon whose row is lost counts for none.
pub fn balloons_by_row(balloons: &[&Balloon], listed: &Bom, tree: &Tree) -> Vec<(String, usize)> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for b in balloons {
        if let Ok(item) = listed.item_of(tree, b.occurrence()) {
            *counts.entry(item).or_default() += 1;
        }
    }
    listed
        .rows_deep()
        .iter()
        .map(|(item, _)| {
            let item = item_text(item);
            let n = counts.get(&item).copied().unwrap_or(0);
            (item, n)
        })
        .collect()
}

/// What a balloon reads of the parts list it goes by ([`balloon_rows`]): never saved.
#[derive(Clone, Debug, PartialEq)]
pub enum RowRead {
    /// Its row's item in list `list`.
    Item { list: u64, item: String },
    /// No list to go by: the lists it could name ([`Drawing::parts_list_for`]).
    NoList(Vec<u64>),
    /// List `list` has no row for it, and why. A list whose component is deleted, or too large to
    /// list, reads [`Unlisted::NotFound`].
    Unlisted { list: u64, why: Unlisted },
    /// The design list `list` documents can't be read, and why ([`Design`]): no row, never another
    /// design's.
    Unread { list: u64, why: String },
}

impl RowRead {
    /// The parts list it reads, when it has one to go by.
    pub fn list(&self) -> Option<u64> {
        match self {
            RowRead::Item { list, .. } | RowRead::Unlisted { list, .. } | RowRead::Unread { list, .. } => Some(*list),
            RowRead::NoList(_) => None,
        }
    }

    /// Its row's item, when it has one.
    pub fn item(&self) -> Option<&str> {
        match self {
            RowRead::Item { item, .. } => Some(item),
            _ => None,
        }
    }
}

/// A balloon as the model has it now ([`Document::resolve_balloons`]): never saved.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub status: Status,
    /// Where its arrow ends on its edge (its middle unless it says), in the design's frame: when the edge was found.
    pub point: Option<Vec3>,
    /// Its edge was found by exact history, as one edge.
    pub exact: bool,
}

impl Document {
    /// The balloons `wanted` of `drawing` (one of this design's drawings) as `model` (this
    /// design's) has them now: each one's edge found again by name, and the middle of it. A body is
    /// looked up and its edge names worked out once for the call, however many balloons name it.
    /// `Err` only for an id the drawing doesn't have.
    pub fn resolve_balloons(&self, model: &Model, drawing: &Drawing, wanted: &[u64]) -> Result<Vec<Resolved>> {
        let mut lookup = Lookup::new(self, model);
        wanted
            .iter()
            .map(|id| {
                let b = drawing.balloons.by_id(*id).ok_or_else(|| DocError::Unknown(format!("balloon {}", ids::encode(*id))))?;
                let (status, point, exact) = match (&b.edge, &b.surface) {
                    (Some(edge), None) => lookup.along(edge, b.along),
                    (None, Some(surface)) => lookup.surface_tip(surface),
                    _ => return Err(DocError::Invalid("a balloon requires exactly one edge or face".into())),
                };
                Ok(Resolved { status, point, exact })
            })
            .collect()
    }
}

/// The design a drawing's source means, to list its parts from, as it is now; or why it can't be
/// read. The engine answers it (`Session::drawn`), the one place that decides which design a source
/// means.
pub type Design<'a> = std::result::Result<(&'a Document, Arc<ModelState>), String>;

/// Each of `balloons`' rows, in their order: one list made for each parts list they read, from the
/// design its source means (`design`, asked once per source, one tree per source), with each row's
/// members, then one lookup per level of each balloon's path. A list whose design can't be read
/// reads [`RowRead::Unread`] for each of its balloons.
pub fn balloon_rows<'a>(drawing: &Drawing, balloons: &[&Balloon], mut design: impl FnMut(u64) -> Design<'a>) -> Vec<RowRead> {
    let mut rows: Vec<RowRead> = Vec::with_capacity(balloons.len());
    // By source, then by list: the places in `balloons` of each list's balloons.
    let mut by_source: BTreeMap<u64, BTreeMap<u64, (PartsList, Vec<usize>)>> = BTreeMap::new();
    for (at, balloon) in balloons.iter().enumerate() {
        match drawing.parts_list_for(balloon) {
            Ok((list, parts_list)) => {
                let lists = by_source.entry(parts_list.of.source).or_default();
                lists.entry(list).or_insert((parts_list, Vec::new())).1.push(at);
                rows.push(RowRead::Unlisted { list, why: Unlisted::NotFound });
            }
            Err(choices) => rows.push(RowRead::NoList(choices)),
        }
    }
    for (source, lists) in by_source {
        let (doc, state) = match design(source) {
            Ok(read) => read,
            Err(why) => {
                for (list, (_, places)) in lists {
                    for at in places {
                        let Some(row) = rows.get_mut(at) else { continue };
                        *row = RowRead::Unread { list, why: why.clone() };
                    }
                }
                continue;
            }
        };
        let mut tree = Tree::new(doc, &state);
        for (list, (parts_list, places)) in lists {
            // Its component deleted, or too large to list: nothing it can read.
            let Ok(listed) = bom::list_with(&mut tree, &parts_list.request(), true) else { continue };
            for at in places {
                let (Some(balloon), Some(row)) = (balloons.get(at), rows.get_mut(at)) else { continue };
                *row = match listed.item_of(&tree, balloon.occurrence()) {
                    Ok(item) => RowRead::Item { list, item },
                    Err(why) => RowRead::Unlisted { list, why },
                };
            }
        }
    }
    rows
}

#[cfg(test)]
#[path = "balloon_tests.rs"]
mod tests;

//! Marks on a Fill's rim : places the user
//! marks on the rim's edges, each a corner or a straight point, made loop vertices of that class
//! before the layout (the parent's module notes, step 0).
//!
//! **Where a mark goes.** A mark names a record edge of the rim or of a hole and a point: it goes
//! at the edge's point nearest that point (the kernel's `edge_closest_point`, exact on the edge's
//! curve). A mark on an edge that is not the opening's is refused, naming its point.
//!
//! **The cut.** Every mark (but a straight one inside an edge, below) is a cut on its edge at that
//! point, made by `trim::split_edges` on a
//! copy of the body (F0a; the body itself is never changed): one that falls on a vertex already
//! there (by the split's own rule: within the larger of the edge's and the body's tolerance of
//! it) is that vertex and edits nothing; one inside the edge makes a vertex there, the edge's
//! curve and parameter kept by its two pieces. So the mark is a loop vertex, the start of a link,
//! with its point the edge curve's, and the layout, the ties and the attachment see it as any
//! other vertex: a corner's runs end on it and the sheet's corner is put on it exactly (a stop of
//! its runs), never near it. Two marks that fall on one vertex are refused, naming both: they lie
//! closer than the rim's tolerance, so no edge of the rim could lie between them.
//!
//! **Why a real vertex, not one only in the layout.** The ties name whole record edges, and the
//! attachment pins the sheet's corners and join points to the chain's vertices
//! (`tspline_attach`): a corner inside an edge would need a chain of parts of edges there. The cut
//! copy gives the layout, the start and the attachment a vertex with no change to them. With Join
//! off it is only the fill's working copy; with Join on the target is split anyway where the
//! sheet's sides break (the `join` module), so the copy is the target that split starts from, the
//! sheet's corner at a mark falls on the mark's vertex (`OnVertex`, no second cut), and the two
//! histories are composed ([`Marked::compose`]): each rim piece from its edge.
//!
//! **What is renumbered.** The cut opening's loops are the picked loops with each cut edge its
//! pieces in loop order; the links' orders, the pins (each on every piece of its edge, its face as
//! the split kept it) and the classes by loop vertex follow them, the marks' classes first.
//!
//! **A straight mark inside an edge cuts nothing**: the rim is straight there already, so it
//! asks for nothing (a corner's marker switched to straight, comes back to the rim as
//! it was). Its cut is made with the others, to read where it lands, and the copy is cut again
//! without it. Cut, it would be a vertex passed inside a side of the sheet between two pieces of
//! one edge on one neighbour face, which the attachment does not take yet (it fails with the
//! kernel's bare status on a triangle's side marked a quarter along).
//!
//! Not upstream.

use std::collections::BTreeSet;

use solidcore_nurbs::layout::Class;
use solidcore_record::brep::Brep;

use super::join::Prepared;
use super::{declined, FillRim};
use crate::body::Body;
use crate::history::{Change, FaceHistory, FaceOrigin, History};
use crate::trim::{split_edges, CutAt, CutMade, EdgeCut};
use crate::{Error, Result};

/// A mark on the rim (module notes): a place on an edge of the opening
/// made a loop vertex of its class.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RimMark {
    /// The record edge of [`FillRim::body`] it is on: an edge of the rim or of a hole.
    pub edge: usize,
    /// A point: the mark goes at the edge's point nearest it.
    pub at: [f64; 3],
    /// Its class: [`Class::Corner`], a corner of the layout where the rim turns, and where it runs
    /// on smoothly (or turns back) a turn of the grid, a split point of the layout there (the
    /// parent's module notes, step 2); or [`Class::Straight`], a corner made straight.
    pub class: Class,
}

/// A rim with its marks cut in (module notes): the opening's loops, orders, pins and classes on
/// the cut copy of the body, with the copy and its history over the body's record.
pub(super) struct Marked {
    /// The cut copy, its record and its history over the body's record; `None` where no mark
    /// made a vertex (the body stands).
    cut: Option<(Body, Brep, History)>,
    /// How many edges the body has.
    body_edges: usize,
    chain: Vec<(usize, bool)>,
    holes: Vec<Vec<(usize, bool)>>,
    orders: Vec<(usize, usize)>,
    pins: Vec<(usize, usize)>,
    classes: Vec<(usize, Class)>,
}

impl Marked {
    /// The rim as Fill lays it out: on the cut copy where there is one, its marks made classes.
    pub(super) fn rim<'b>(&'b self, rim: &FillRim<'b>) -> FillRim<'b> {
        FillRim {
            body: self.body(rim),
            chain: self.chain.clone(),
            holes: self.holes.clone(),
            order: rim.order,
            orders: self.orders.clone(),
            pins: self.pins.clone(),
            marks: Vec::new(),
            classes: self.classes.clone(),
            spans: rim.spans,
            degree: rim.degree,
        }
    }

    /// The body the rim is laid out on: the cut copy, or `rim`'s own where no mark cut it.
    pub(super) fn body<'b>(&'b self, rim: &FillRim<'b>) -> &'b Body {
        self.cut.as_ref().map_or(rim.body, |c| &c.0)
    }

    /// `prepared`, the cut copy split again where the sheet's sides break (the `join` module),
    /// with its history and pieces made over the body's record (module notes): a face's origins
    /// and an edge's through the cut's, and each edge of the body that either cut made pieces of
    /// with all its pieces in increasing parameter (the order the doc numbers `~k` by).
    pub(super) fn compose(&self, prepared: Prepared) -> Result<Prepared> {
        let Some((_, record, cut)) = &self.cut else {
            return Ok(prepared);
        };
        let defect = |what: &str| Error::Internal(format!("tspline_fill: the marks' cut: {what}"));
        let Prepared {
            record: split,
            history,
            pieces,
        } = prepared;
        // each edge of the body: its pieces on the copy in increasing parameter, then each of
        // those as the sheet's split left it
        let mut out = Vec::new();
        for e in 0..self.body_edges {
            let on_copy = pieces_of(cut, record, e);
            let mut list = Vec::new();
            let mut cut_again = false;
            for c in &on_copy {
                if let Some((_, again)) = pieces.iter().find(|(p, _)| p == c) {
                    list.extend(again.iter().copied());
                    cut_again = true;
                } else {
                    let j = history
                        .edges
                        .iter()
                        .position(|from| from.as_slice() == [*c])
                        .ok_or_else(|| defect("a piece the sheet's split lost"))?;
                    list.push(j);
                }
            }
            if on_copy.len() > 1 || cut_again {
                out.push((e, list));
            }
        }
        let mut faces = Vec::with_capacity(history.faces.len());
        for h in &history.faces {
            let mut origins: BTreeSet<FaceOrigin> = BTreeSet::new();
            let mut change = h.change;
            for o in &h.origins {
                let FaceOrigin::Face(i) = *o else {
                    return Err(defect("a split that made a face"));
                };
                let before = cut
                    .faces
                    .get(i)
                    .ok_or_else(|| defect("a face it did not make"))?;
                origins.extend(before.origins.iter().copied());
                if h.change == Change::Kept {
                    change = before.change;
                }
            }
            faces.push(FaceHistory {
                change,
                origins: origins.into_iter().collect(),
            });
        }
        let edges = history
            .edges
            .iter()
            .map(|from| {
                let mut origins: BTreeSet<usize> = BTreeSet::new();
                for &i in from {
                    origins.extend(cut.edges.get(i).into_iter().flatten().copied());
                }
                origins.into_iter().collect()
            })
            .collect();
        Ok(Prepared {
            record: split,
            history: History { faces, edges },
            pieces: out,
        })
    }
}

/// Edge `e` of the body as the cut left it: the copy's edges from it, in increasing parameter
/// (the pieces keep the edge's parameter).
fn pieces_of(cut: &History, record: &Brep, e: usize) -> Vec<usize> {
    let mut list: Vec<(f64, usize)> = cut
        .edges
        .iter()
        .enumerate()
        .filter(|(_, from)| from.as_slice() == [e])
        .map(|(j, _)| {
            let start = record.edges.get(j).map_or(f64::NAN, |x| {
                let [a, _] = x.interval;
                a
            });
            (start, j)
        })
        .collect();
    list.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    list.into_iter().map(|(_, j)| j).collect()
}

/// `rim` as it is: no mark cuts it.
fn unmarked(rim: &FillRim<'_>) -> Marked {
    Marked {
        cut: None,
        body_edges: 0,
        chain: rim.chain.clone(),
        holes: rim.holes.clone(),
        orders: rim.orders.clone(),
        pins: rim.pins.clone(),
        classes: rim.classes.clone(),
    }
}

/// `rim` with its marks cut in (module notes).
///
/// # Errors
/// [`Error::Argument`] for a mark's edge past the body's edges or a point that is not finite, a
/// link's order past the opening's links; declined, naming the mark's point: a mark on no edge of
/// the opening, or one whose nearest point the kernel finds none of; declined, naming both: two
/// marks on one vertex; `trim::split_edges`'s; the kernel's.
pub(super) fn marked(rim: &FillRim<'_>) -> Result<Marked> {
    if rim.marks.is_empty() {
        return Ok(unmarked(rim));
    }
    let (record, order) = rim.body.to_record()?;
    let links: Vec<(usize, bool)> = rim
        .chain
        .iter()
        .chain(rim.holes.iter().flatten())
        .copied()
        .collect();
    let mut cuts = Vec::new();
    for m in &rim.marks {
        if m.edge >= record.edges.len() || m.at.iter().any(|x| !x.is_finite()) {
            return Err(Error::Argument);
        }
        if !links.iter().any(|&(e, _)| e == m.edge) {
            return Err(declined(format!(
                "the mark at {:?} is not on the rim: it is on an edge that does not bound the opening: click on the rim",
                m.at
            )));
        }
        let near = rim
            .body
            .edge_closest_point(&order, m.edge, m.at)?
            .ok_or_else(|| {
                declined(format!(
                    "Fill finds no point of the rim's edge nearest the mark at {:?}: click on the rim again",
                    m.at
                ))
            })?;
        cuts.push(EdgeCut {
            edge: m.edge,
            at: CutAt::Point(near.point),
        });
    }
    let made = split_edges(rim.body, &order, &cuts)?;
    // each mark's vertex, two on one refused
    let mut at_vertex: Vec<(usize, usize)> = Vec::new();
    let mut inside_straight = Vec::new();
    for (i, (m, c)) in rim.marks.iter().zip(&made.cuts).enumerate() {
        let v = match *c {
            CutMade::Vertex(v) => {
                if m.class == Class::Straight {
                    inside_straight.push(i);
                }
                v
            }
            CutMade::OnVertex(v) => v,
            CutMade::Missed => {
                return Err(declined(format!(
                    "the mark at {:?} is not on the rim: click on the rim",
                    m.at
                )))
            }
        };
        if let Some(&(j, _)) = at_vertex.iter().find(|(_, w)| *w == v) {
            let other = rim.marks.get(j).map_or([f64::NAN; 3], |x| x.at);
            return Err(declined(format!(
                "the marks at {other:?} and {:?} fall on one point of the rim: they lie closer than its tolerance, so no part of the rim lies between them: remove one",
                m.at
            )));
        }
        at_vertex.push((i, v));
    }
    // a straight mark inside an edge cuts nothing: the rim is straight there already
    let made = if inside_straight.is_empty() {
        made
    } else {
        let kept: Vec<usize> = (0..rim.marks.len())
            .filter(|i| !inside_straight.contains(i))
            .collect();
        if kept.is_empty() {
            return Ok(unmarked(rim));
        }
        let again: Vec<EdgeCut> = kept.iter().filter_map(|&i| cuts.get(i).copied()).collect();
        let made = split_edges(rim.body, &order, &again)?;
        at_vertex = kept
            .iter()
            .zip(&made.cuts)
            .map(|(&i, c)| match *c {
                CutMade::Vertex(v) | CutMade::OnVertex(v) => Ok((i, v)),
                CutMade::Missed => Err(Error::Internal(
                    "tspline_fill: a mark's cut missed the second time".into(),
                )),
            })
            .collect::<Result<_>>()?;
        made
    };
    let (cut, after) = match made.split {
        Some((body, history)) => {
            let (after, _) = body.to_record()?;
            if history.edges.len() != after.edges.len() || history.faces.len() != after.faces.len()
            {
                return Err(Error::Internal(
                    "tspline_fill: the marks' cut's history does not number its result".into(),
                ));
            }
            (Some((body, after.clone(), history)), after)
        }
        None => (None, record.clone()),
    };
    // the loops on the copy: each edge its pieces in loop order
    let history = cut.as_ref().map(|c| &c.2);
    let pieces = |e: usize| -> Vec<usize> {
        match history {
            Some(h) => pieces_of(h, &after, e),
            None => vec![e],
        }
    };
    let mut renumbered: Vec<Vec<usize>> = Vec::new();
    let mut next = 0usize;
    let mut new_loops: Vec<Vec<(usize, bool)>> = Vec::new();
    for l in std::iter::once(&rim.chain).chain(&rim.holes) {
        let mut out = Vec::new();
        for &(e, along) in l {
            let mut list = pieces(e);
            if list.is_empty() {
                return Err(Error::Internal(
                    "tspline_fill: the marks' cut lost a rim edge".into(),
                ));
            }
            if !along {
                list.reverse();
            }
            let first = next;
            for p in list {
                out.push((p, along));
                next += 1;
            }
            renumbered.push((first..next).collect());
        }
        new_loops.push(out);
    }
    let mut new_loops = new_loops.into_iter();
    let chain = new_loops.next().unwrap_or_default();
    let holes: Vec<Vec<(usize, bool)>> = new_loops.collect();
    let orders = rim
        .orders
        .iter()
        .map(|&(k, o)| {
            renumbered
                .get(k)
                .map(|l| l.iter().map(|&n| (n, o)).collect::<Vec<_>>())
                .ok_or(Error::Argument)
        })
        .collect::<Result<Vec<_>>>()?
        .concat();
    let face_of = |f: usize| -> Option<usize> {
        match history {
            Some(h) => h
                .faces
                .iter()
                .position(|x| x.origins.as_slice() == [FaceOrigin::Face(f)]),
            None => Some(f),
        }
    };
    let mut pins = Vec::new();
    for &(e, f) in &rim.pins {
        let Some(g) = face_of(f) else {
            return Err(Error::Argument);
        };
        pins.extend(pieces(e).into_iter().map(|p| (p, g)));
    }
    // the classes by the cut opening's loop vertices: each link's start
    let starts: Vec<u32> = chain
        .iter()
        .chain(holes.iter().flatten())
        .map(|&(e, along)| {
            after.edges.get(e).map_or(u32::MAX, |x| {
                let [v0, v1] = x.vertices;
                if along {
                    v0
                } else {
                    v1
                }
            })
        })
        .collect();
    let mut classes = Vec::new();
    for &(i, v) in &at_vertex {
        let k = starts
            .iter()
            .position(|&s| s as usize == v)
            .ok_or_else(|| Error::Internal("tspline_fill: a mark on no loop vertex".into()))?;
        let class = rim.marks.get(i).map_or(Class::Straight, |m| m.class);
        classes.push((k, class));
    }
    for &(k, c) in &rim.classes {
        let first = renumbered
            .get(k)
            .and_then(|l| l.first())
            .ok_or(Error::Argument)?;
        classes.push((*first, c));
    }
    Ok(Marked {
        cut,
        body_edges: record.edges.len(),
        chain,
        holes,
        orders,
        pins,
        classes,
    })
}

//! Where one body's straight edges meet another body, in record indices
//! ([`solidcore::query::edge_contacts`]): an edge lying on the other's planar face in an open
//! inside corner, and edges of the two side by side with the faces beside them flush. Each body
//! is read on its own and only read; nothing is copied.
//!
//! An application asks this for the places two parts could be joined (a weld's joint picking)
//! and computes nothing itself: [`contacts`] gives every such place between two bodies, and
//! [`Body::open_stretches`] (or [`open_stretches_among`] for several) tells it where a third
//! part stands on one.

use std::collections::HashMap;

use solidcore::query::edge_contacts::{self as q, SideEdge};
use solidcore::topology::{EdgeId, FaceId};
use solidcore::{Point3, Vec3};

use crate::body::Body;
use crate::order::Order;
use crate::session::with_body;
use crate::{Error, Result};

/// One body's straight edges with exactly two planar faces ([`Body::side_edges`]), for
/// [`Body::edges_on_faces`] on another body and for [`flush_edges`].
#[derive(Clone, Debug)]
pub struct SideEdges {
    list: Vec<SideEdge>,
    /// Each entry's edge and faces as record indices.
    index: Vec<(usize, [usize; 2])>,
}

/// A straight edge of one body lying on a planar face of another in an open inside corner,
/// in record indices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeOnFace {
    /// The edge (the edges' body).
    pub edge: usize,
    /// The face beside the edge that faces `face` (the edges' body).
    pub against: usize,
    /// The other face beside the edge, rising from `face` (the edges' body).
    pub rising: usize,
    /// The face the edge lies on (the faces' body).
    pub face: usize,
    /// The stretch of the edge over `face`, its two ends.
    pub run: [[f64; 3]; 2],
    /// The distance from `face`'s plane at the run's ends; negative inside the faces' body.
    pub gap: [f64; 2],
    /// The unit direction off the run into the open corner, for [`Body::open_stretches`].
    pub air: [f64; 3],
}

/// An edge of each body side by side with the faces beside them flush, in record indices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlushEdges {
    /// The first body's edge, then the second's.
    pub edges: [usize; 2],
    /// The flush faces beside them, the first body's first.
    pub flush: [usize; 2],
    /// The stretch the edges share, its ends on the first body's edge.
    pub run: [[f64; 3]; 2],
    /// The gap across the facing faces at the run's ends; negative where the bodies overlap.
    pub gap: [f64; 2],
    /// The unit direction off the run into the open space over the joint (the first body's
    /// flush face's normal), for [`Body::open_stretches`].
    pub air: [f64; 3],
}

/// A stretch of a run that a body leaves open ([`Body::open_stretches`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpenStretch {
    /// Where it starts and ends along the run, from 0 at its first end to 1 at its second.
    pub t: [f64; 2],
    /// Its two ends on the run.
    pub run: [[f64; 3]; 2],
    /// The gap at its two ends, taken along the run from the run's own.
    pub gap: [f64; 2],
}

impl Body {
    /// The body's straight edges longer than `tol` with exactly two faces, both planar
    /// ([`q::side_edges`]); an edge or face that `order` does not hold is left out. The body is
    /// only read.
    ///
    /// # Errors
    /// [`Error::Argument`] for a `tol` that is not finite and positive; the kernel's error.
    pub fn side_edges(&self, order: &Order, tol: f64) -> Result<SideEdges> {
        if !(tol.is_finite() && tol > 0.0) {
            return Err(Error::Argument);
        }
        let all = with_body("side_edges", self, |k, b| q::side_edges(k, b, tol).map(Ok))??;
        let (edges, faces) = (places(&order.edges), places(&order.faces));
        let mut out = SideEdges {
            list: Vec::new(),
            index: Vec::new(),
        };
        for s in all {
            let [(f0, _), (f1, _)] = s.faces;
            if let (Some(&e), Some(&a), Some(&b)) =
                (edges.get(&s.edge), faces.get(&f0), faces.get(&f1))
            {
                out.list.push(s);
                out.index.push((e, [a, b]));
            }
        }
        Ok(out)
    }

    /// The edges among `edges` (another body's, from [`Body::side_edges`]) lying on this body's
    /// planar faces within `reach` at both ends of the stretch over the face, in an open inside
    /// corner ([`q::edges_on_faces`]). This body is only read.
    ///
    /// # Errors
    /// [`Error::Argument`] for a `reach` that is not finite and at least 0 or a `tol` that is not
    /// finite and positive; the kernel's error.
    pub fn edges_on_faces(
        &self,
        order: &Order,
        edges: &SideEdges,
        reach: f64,
        tol: f64,
    ) -> Result<Vec<EdgeOnFace>> {
        if !(reach.is_finite() && reach >= 0.0 && tol.is_finite() && tol > 0.0) {
            return Err(Error::Argument);
        }
        let found = with_body("edges_on_faces", self, |k, b| {
            q::edges_on_faces(k, b, &edges.list, reach, tol).map(Ok)
        })??;
        let faces = places(&order.faces);
        let own = |e: EdgeId, f: FaceId| -> Option<(usize, usize)> {
            let i = edges.list.iter().position(|s| s.edge == e)?;
            let (edge, [a, b]) = *edges.index.get(i)?;
            let side = edges.list.get(i)?;
            Some((edge, if side.faces[0].0 == f { a } else { b }))
        };
        Ok(found
            .into_iter()
            .filter_map(|j| {
                let (edge, against) = own(j.edge, j.against)?;
                let (_, rising) = own(j.edge, j.rising)?;
                Some(EdgeOnFace {
                    edge,
                    against,
                    rising,
                    face: *faces.get(&j.face)?,
                    run: j.run.map(array),
                    gap: j.gap,
                    air: array(j.air),
                })
            })
            .collect())
    }

    /// The stretches of `run` (another body's contact, from [`Body::edges_on_faces`] or
    /// [`flush_edges`], or a stretch of one this gave) that this body leaves open beside it,
    /// `gap` and `air` that contact's own ([`q::open_stretches`]): where this body does not stand
    /// on it, with the gap at each stretch's ends. All of it when this body keeps clear. This
    /// body is only read.
    ///
    /// # Errors
    /// [`Error::Argument`] for a `tol` that is not finite and positive or a coordinate or gap
    /// that is not finite; the kernel's error (a run of no length among them).
    pub fn open_stretches(
        &self,
        run: [[f64; 3]; 2],
        gap: [f64; 2],
        air: [f64; 3],
        tol: f64,
    ) -> Result<Vec<OpenStretch>> {
        check_stretch_args(run, gap, air, tol)?;
        let run = run.map(point);
        let air = point(air);
        let open = with_body("open_stretches", self, |k, b| {
            q::open_stretches(k, b, run, gap, air, tol).map(Ok)
        })??;
        Ok(open
            .into_iter()
            .map(|o| OpenStretch {
                t: o.t,
                run: o.run.map(array),
                gap: o.gap,
            })
            .collect())
    }
}

/// Edges of two bodies (each from [`Body::side_edges`]) side by side within `reach` over the
/// stretch they share, the faces beside them flush ([`q::flush_edges`]). Swapping the two swaps
/// each entry's fields and nothing else.
#[must_use]
pub fn flush_edges(a: &SideEdges, b: &SideEdges, reach: f64, tol: f64) -> Vec<FlushEdges> {
    let index = |s: &SideEdges, e: EdgeId, f: FaceId| -> Option<(usize, usize)> {
        let i = s.list.iter().position(|x| x.edge == e)?;
        let (edge, [f0, f1]) = *s.index.get(i)?;
        let side = s.list.get(i)?;
        Some((edge, if side.faces[0].0 == f { f0 } else { f1 }))
    };
    q::flush_edges(&a.list, &b.list, reach, tol)
        .into_iter()
        .filter_map(|j| {
            let (ea, fa) = index(a, j.edges[0], j.flush[0])?;
            let (eb, fb) = index(b, j.edges[1], j.flush[1])?;
            Some(FlushEdges {
                edges: [ea, eb],
                flush: [fa, fb],
                run: j.run.map(array),
                gap: j.gap,
                air: array(j.air),
            })
        })
        .collect()
}

/// One body's circular edges between a planar face and a cylinder about the circle's axis
/// ([`Body::side_arcs`]), for [`flush_arcs`].
#[derive(Clone, Debug)]
pub struct SideArcs {
    list: Vec<q::SideArc>,
    /// Each entry's edge and planar face as record indices.
    index: Vec<(usize, usize)>,
}

/// The arc a run turns along: from the run's first end round `axis` (right-hand rule) by `sweep`
/// to its second, on the circle about `centre` of `radius`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunArc {
    /// The circle's centre.
    pub centre: [f64; 3],
    /// The unit axis it turns about.
    pub axis: [f64; 3],
    /// The circle's radius.
    pub radius: f64,
    /// The angle it turns through, radians, more than 0 and less than a whole turn.
    pub sweep: f64,
}

/// A circular edge of each body side by side with the faces beside them flush, in record
/// indices ([`flush_arcs`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlushArcs {
    /// The first body's edge, then the second's.
    pub edges: [usize; 2],
    /// The flush faces beside them, the first body's first.
    pub flush: [usize; 2],
    /// The stretch the arcs share, its ends on the first body's edge.
    pub run: [[f64; 3]; 2],
    /// The arc it turns along, from `run[0]` to `run[1]`.
    pub arc: RunArc,
    /// The gap across the facing cylinders at the run's ends; negative where the bodies overlap.
    pub gap: [f64; 2],
    /// The unit direction off the run into the open space over the joint (the first body's
    /// flush face's normal).
    pub air: [f64; 3],
}

impl Body {
    /// The body's circular edges between a planar face square to the circle's axis and a
    /// cylinder about it ([`q::side_arcs`]); an edge or face that `order` does not hold is left
    /// out. The body is only read.
    ///
    /// # Errors
    /// [`Error::Argument`] for a `tol` that is not finite and positive; the kernel's error.
    pub fn side_arcs(&self, order: &Order, tol: f64) -> Result<SideArcs> {
        if !(tol.is_finite() && tol > 0.0) {
            return Err(Error::Argument);
        }
        let all = with_body("side_arcs", self, |k, b| q::side_arcs(k, b, tol).map(Ok))??;
        let (edges, faces) = (places(&order.edges), places(&order.faces));
        let mut out = SideArcs {
            list: Vec::new(),
            index: Vec::new(),
        };
        for s in all {
            if let (Some(&e), Some(&f), Some(_)) = (
                edges.get(&s.edge),
                faces.get(&s.flat.0),
                faces.get(&s.round),
            ) {
                out.list.push(s);
                out.index.push((e, f));
            }
        }
        Ok(out)
    }
}

/// Circular edges of two bodies (each from [`Body::side_arcs`]) side by side within `reach`,
/// their flat faces flush and their cylinders facing each other ([`q::flush_arcs`]).
#[must_use]
pub fn flush_arcs(a: &SideArcs, b: &SideArcs, reach: f64, tol: f64) -> Vec<FlushArcs> {
    let index = |s: &SideArcs, e: EdgeId| -> Option<(usize, usize)> {
        let i = s.list.iter().position(|x| x.edge == e)?;
        s.index.get(i).copied()
    };
    q::flush_arcs(&a.list, &b.list, reach, tol)
        .into_iter()
        .filter_map(|j| {
            let (ea, fa) = index(a, j.edges[0])?;
            let (eb, fb) = index(b, j.edges[1])?;
            Some(FlushArcs {
                edges: [ea, eb],
                flush: [fa, fb],
                run: j.run.map(array),
                arc: RunArc {
                    centre: array(j.centre),
                    axis: array(j.axis),
                    radius: j.radius,
                    sweep: j.sweep,
                },
                gap: j.gap,
                air: array(j.air),
            })
        })
        .collect()
}

/// How two bodies meet along a [`Contact`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContactKind {
    /// An edge of one body on a planar face of the other, in an open inside corner
    /// ([`Body::edges_on_faces`]).
    InsideCorner,
    /// An edge of each body side by side, the faces beside them flush ([`flush_edges`],
    /// [`flush_arcs`]).
    Flush,
}

/// A place where two bodies meet along a straight run or an arc ([`contacts`]), in record
/// indices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// Whether it is an inside corner or flush edges.
    pub kind: ContactKind,
    /// `(body, face)`, the body 0 or 1 as given to [`contacts`]. Inside corner: the face the
    /// edge lies on, then the face beside the edge rising from it. Flush: the two flush faces,
    /// body 0's first.
    pub faces: [(usize, usize); 2],
    /// `(body, edge)`: the edge lying on the other body (inside corner), body 0's edge (flush).
    pub edge: (usize, usize),
    /// The stretch where the bodies meet, its two ends.
    pub run: [[f64; 3]; 2],
    /// The arc the run turns along between its ends; None for a straight run.
    pub arc: Option<RunArc>,
    /// The gap across the contact at the run's ends; negative where the bodies overlap.
    pub gap: [f64; 2],
    /// The unit direction off the run into the open space beside it, for
    /// [`Body::open_stretches`] (straight runs only).
    pub air: [f64; 3],
}

/// Every contact between two bodies within `reach`, each given with its order: inside corners
/// first (body 0's edges on body 1's faces, then body 1's on body 0's), then flush straight
/// edges, then flush arcs (where flush edges go round a bend). A corner found along an edge of
/// each body (two plates edge to edge) is given once, from body 0's edge. Both bodies are only
/// read.
///
/// # Errors
/// [`Error::Argument`] for a `reach` that is not finite and at least 0 or a `tol` that is not
/// finite and positive; the kernel's error.
pub fn contacts(
    body0: (&Body, &Order),
    body1: (&Body, &Order),
    reach: f64,
    tol: f64,
) -> Result<Vec<Contact>> {
    let sides0 = body0.0.side_edges(body0.1, tol)?;
    let sides1 = body1.0.side_edges(body1.1, tol)?;
    let mut found: Vec<Contact> = Vec::new();
    for (x, edges, (faces, order)) in [(0, &sides0, body1), (1, &sides1, body0)] {
        for j in faces.edges_on_faces(order, edges, reach, tol)? {
            let (on, rising) = ((1 - x, j.face), (x, j.rising));
            let corner = Contact {
                kind: ContactKind::InsideCorner,
                faces: [on, rising],
                edge: (x, j.edge),
                run: j.run,
                arc: None,
                gap: j.gap,
                air: j.air,
            };
            // The same faces can meet on both sides of a hole. Give the first body's
            // edge precedence only where it actually covers the second body's run.
            let mut opposite = found
                .iter()
                .filter(|f| f.faces == [rising, on])
                .map(|f| f.run.map(point))
                .peekable();
            if x == 0 || opposite.peek().is_none() {
                found.push(corner);
                continue;
            }
            for piece in q::unshared_stretches(j.run.map(point), j.gap, opposite, tol) {
                found.push(Contact {
                    run: piece.run.map(array),
                    gap: piece.gap,
                    ..corner
                });
            }
        }
    }
    for j in flush_edges(&sides0, &sides1, reach, tol) {
        found.push(Contact {
            kind: ContactKind::Flush,
            faces: [(0, j.flush[0]), (1, j.flush[1])],
            edge: (0, j.edges[0]),
            run: j.run,
            arc: None,
            gap: j.gap,
            air: j.air,
        });
    }
    let arcs0 = body0.0.side_arcs(body0.1, tol)?;
    let arcs1 = body1.0.side_arcs(body1.1, tol)?;
    for j in flush_arcs(&arcs0, &arcs1, reach, tol) {
        found.push(Contact {
            kind: ContactKind::Flush,
            faces: [(0, j.flush[0]), (1, j.flush[1])],
            edge: (0, j.edges[0]),
            run: j.run,
            arc: Some(j.arc),
            gap: j.gap,
            air: j.air,
        });
    }
    Ok(found)
}

/// The stretches of a contact's `run` (from [`contacts`]) that every body of `others` leaves
/// open beside it, [`Body::open_stretches`] by each in turn on what the ones before left; `gap`
/// and `air` the contact's own, each stretch's `t` along `run`. All of it when `others` is empty,
/// none when one of them stands on all of it. The bodies are only read.
///
/// # Errors
/// As [`Body::open_stretches`]: [`Error::Argument`] for a `tol` that is not finite and positive
/// or a coordinate or gap that is not finite, also when `others` is empty.
pub fn open_stretches_among(
    others: &[&Body],
    run: [[f64; 3]; 2],
    gap: [f64; 2],
    air: [f64; 3],
    tol: f64,
) -> Result<Vec<OpenStretch>> {
    check_stretch_args(run, gap, air, tol)?;
    let mut pieces = vec![OpenStretch {
        t: [0.0, 1.0],
        run,
        gap,
    }];
    for other in others {
        let mut kept = Vec::new();
        for piece in pieces {
            let [s, e] = piece.t;
            for open in other.open_stretches(piece.run, piece.gap, air, tol)? {
                kept.push(OpenStretch {
                    t: open.t.map(|t| along(s, e, t)),
                    ..open
                });
            }
        }
        pieces = kept;
    }
    Ok(pieces)
}

/// Fraction `t` of the piece from fraction `s` to fraction `e` of a run, as a fraction of the run.
#[allow(
    clippy::float_arithmetic,
    reason = "a fraction of a fraction the kernel gave, not a geometric quantity (docs/layers.md)"
)]
fn along(s: f64, e: f64, t: f64) -> f64 {
    s + t * (e - s)
}

/// [`Error::Argument`] for a `tol` that is not finite and positive or a coordinate or gap that is
/// not finite: the arguments [`Body::open_stretches`] and [`open_stretches_among`] take.
fn check_stretch_args(run: [[f64; 3]; 2], gap: [f64; 2], air: [f64; 3], tol: f64) -> Result<()> {
    let finite = |p: [f64; 3]| p.iter().all(|x| x.is_finite());
    if tol.is_finite()
        && tol > 0.0
        && run.iter().all(|&p| finite(p))
        && finite(air)
        && gap.iter().all(|g| g.is_finite())
    {
        Ok(())
    } else {
        Err(Error::Argument)
    }
}

/// Each id's first place in `list`.
fn places<T: Copy + Eq + std::hash::Hash>(list: &[T]) -> HashMap<T, usize> {
    let mut out = HashMap::with_capacity(list.len());
    for (i, &x) in list.iter().enumerate() {
        out.entry(x).or_insert(i);
    }
    out
}

fn array(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn point([x, y, z]: [f64; 3]) -> Point3 {
    Point3::new(x, y, z)
}

#[cfg(test)]
#[path = "edge_contacts_tests.rs"]
mod tests;

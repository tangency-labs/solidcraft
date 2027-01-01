//! (not in the fork, solidcraft#38616) What a move of a surface body's faces leaves as it was.
//!
//! A solid's move is judged by the solid it must give back. A surface body has free edges
//! before the move and after, so nothing about the result alone tells a free edge that was there
//! from one where two faces came apart. The two shapes together do: a move takes the faces and
//! their edges elsewhere, but the same faces are joined into the same pieces, round the same
//! rims.
//!
//! - Two faces that come apart along an edge from rim to rim make one piece more, or one rim more
//!   or less.
//! - Two that come apart along an edge with an end inside the body leave a slit: the pieces and
//!   the rims are as many, the free edges two more.
//! - Where a moved face's free edge and its neighbour's no longer end in one point, the longer
//!   face gets a free edge of its own along the other: one more.
//!
//! An edge that closes to a point is one free edge fewer, and is let through. A move that closes
//! one and parts the free edges at another corner by as many keeps every count: its faces are
//! still joined along all they shared, and the longer one ends in a free edge along the other.
//!
//! The counts say nothing of a gap a join took into the tolerance of the vertex or edge it made, so
//! the largest of those tolerances is held too. Nor do they tell a free edge from the rest of the
//! closed curve it runs on, which has the same two ends: [`FreeEdges`] holds each to the edge it
//! was.

use std::collections::{BTreeMap, BTreeSet};

use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::attribute::{ids, Attribute, AttributeHandle, Behavior};
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::kernel::Kernel;
use crate::math::{Vec3, EFF_ZERO_SQRT};
use crate::query::edge::closest_point;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::Surface;
use crate::topology::brep::p1::{edges as brep_edges, faces as brep_faces, regions, vertices};
use crate::topology::edgeuse::p1::{edge_is_lamina, face, primary_edgeuse};
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::{edge, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

/// How many of the body's tolerances apart two ends may lie that a move joins as one: the offset
/// takes a corner it meets again within ten of its tolerances for the same corner.
const JOINED_WITHIN: f64 = 10.0;

const OP: &str = "offset::offset_faces::sheet_shape::FreeEdges";

/// How a surface body hangs together: counts of its topology, and how loosely it is joined.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SheetShape {
    /// Its faces.
    faces: usize,
    /// The pieces its faces are joined into across their shared edges.
    pieces: usize,
    /// The rims its free edges are joined into at their ends.
    rims: usize,
    /// Its free edges: those of one face, on one side.
    free_edges: usize,
    /// Its edges with no face, or with three faces or more.
    branches: usize,
    /// Whether some of its faces close round a region.
    closes: bool,
    /// The largest tolerance of its edges and vertices.
    loosest: f64,
    /// Its own tolerance.
    tolerance: f64,
}

impl SheetShape {
    /// The shape of `b`.
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    pub fn of(b: &Brep) -> Result<Self> {
        let faces = brep_faces(b, None)?;
        let mut beside: BTreeMap<FaceId, Vec<FaceId>> = BTreeMap::new();
        let mut on_rim: BTreeMap<VertexId, Vec<VertexId>> = BTreeMap::new();
        let (mut free_edges, mut branches, mut rings) = (0_usize, 0_usize, 0_usize);
        let mut loosest = 0.0_f64;
        for v in vertices(b, None)? {
            loosest = loosest.max(vertex::tolerance(b, v)?);
        }
        for e in brep_edges(b, None)? {
            loosest = loosest.max(edge::tolerance(b, e)?);
            if edge_is_lamina(b, e)? {
                free_edges += 1;
                match edge::start_end_vertices(b, e)? {
                    (Some(s), Some(t)) => {
                        on_rim.entry(s).or_default().push(t);
                        on_rim.entry(t).or_default().push(s);
                    }
                    // a ring with no vertex is a rim of its own
                    _ => rings += 1,
                }
            } else if edge::is_manifold(b, e)? {
                if let [f, g] = edge::faces(b, e, None)?.as_slice() {
                    beside.entry(*f).or_default().push(*g);
                    beside.entry(*g).or_default().push(*f);
                }
            } else {
                branches += 1;
            }
        }
        for &f in &faces {
            beside.entry(f).or_default();
        }
        Ok(Self {
            faces: faces.len(),
            pieces: joined(&beside),
            rims: joined(&on_rim) + rings,
            free_edges,
            branches,
            closes: regions(b, None)?.len() > 1,
            loosest,
            tolerance: b.tolerance(),
        })
    }

    /// Whether the body has a free edge: it is no closed one.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.free_edges > 0
    }

    /// Whether every edge bounds one face or joins two, and no faces close round a region: the
    /// surface bodies a face move takes.
    #[must_use]
    pub const fn is_plain(&self) -> bool {
        self.branches == 0 && !self.closes
    }

    /// Whether `after`, the body once its faces moved, hangs together as this one did (the
    /// module's docs), joined no more loosely than this one was or [`JOINED_WITHIN`] allows.
    #[must_use]
    pub const fn kept_by(&self, after: &Self) -> bool {
        after.is_plain()
            && (after.loosest <= self.loosest || after.loosest <= JOINED_WITHIN * self.tolerance)
            && after.faces == self.faces
            && after.pieces == self.pieces
            && after.rims == self.rims
            && after.free_edges <= self.free_edges
    }
}

/// The free edges of a surface body before some of its faces move, each to be held against what the
/// move makes of it.
///
/// **What is held.** A face lies on one side of its free edge. A move along the normals takes the
/// face and the edge along together, so wherever the edge and the edge it came from run over one
/// another, the face still lies on the same side. An edge that took the rest of its closed curve (a
/// circle, an ellipse, a closed spline) runs from the one end to the other the other way round, and
/// has the face on the other side at every point. One that took a whole turn more has the face on the
/// right side, but passes its own end again on the way ([`comes_round`]), which no edge of a face does.
///
/// **Where it is read.** At an end of either edge that lies over the other: on it, or straight above
/// it along the face's normal by no more than the faces moved. The two directions from the edge into
/// the face are the same there or opposite, exactly but for rounding, as an offset face has the normal
/// of the face it came from. So there is no limit to tune, and no length to compare: an edge may get longer
/// or shorter by any amount where the faces beside it lean.
///
/// - One that got longer at an end reaches over that end of the edge it was.
/// - One that got shorter at an end has that end over it.
/// - The rest of the curve meets the edge it was at an end, or runs over one where the edge got shorter.
///
/// **Where neither reaches over the other**, the edge got longer at both ends and took the rest of the
/// curve, or slid along by more than all its length. On a curve that bends one way, as a circle and an
/// ellipse do, the face must lie on the same side of the bend as before ([`Bend`]), also on what
/// continues it. Any other edge there tells nothing, and is let through: a closed spline of a higher
/// degree whose rest shares no point with the edge it was.
#[derive(Debug)]
pub struct FreeEdges {
    /// The body as it was.
    before: Brep,
    /// Its free edges, by the number each carries.
    edges: Vec<EdgeId>,
}

impl FreeEdges {
    /// The free edges of `b`, each marked with its number ([`ids::FREE_EDGE`]) so that what a move
    /// makes of it is known. [`Self::turned_in`] takes the marks off again.
    ///
    /// # Errors
    ///
    /// Those of the copy, the topology queries and the attribute store.
    pub fn marked(b: &mut Brep) -> Result<Self> {
        let before = b.clone_standing_for_self()?;
        let mut edges = Vec::new();
        let mut number = 0_i64;
        for e in brep_edges(b, None)? {
            if edge_is_lamina(b, e)? {
                let mark = Attribute::long(ids::FREE_EDGE, number, Behavior::Copy);
                b.add_attribute(EntityRef::Edge(e), mark)?;
                edges.push(e);
                number += 1;
            }
        }
        Ok(Self { before, edges })
    }

    /// Whether a free edge of `after`, the marked body once its faces moved `reach` along their
    /// normals, runs the other way round than the one it came from, or a whole turn more. The marks are taken off `after`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::turned`] and of the attribute store.
    pub fn turned_in(&mut self, k: &Kernel, after: &mut Brep, reach: f64) -> Result<bool> {
        let mut pairs = Vec::new();
        for e in brep_edges(after, None)? {
            let marks: Vec<(AttributeHandle, Option<i64>)> = after
                .entity_attributes(EntityRef::Edge(e))
                .into_iter()
                .filter(|(_, a)| a.attribute_id() == ids::FREE_EDGE)
                .map(|(h, a)| (h, a.long_value()))
                .collect();
            let free = edge_is_lamina(after, e)?;
            for (mark, number) in marks {
                after.remove_attribute(EntityRef::Edge(e), mark)?;
                let was = number.and_then(|n| self.edges.get(usize::try_from(n).ok()?));
                if let (true, Some(&was)) = (free, was) {
                    pairs.push([was, e]);
                }
            }
        }
        self.turned(k, after, &pairs, reach)
    }

    /// Whether one of `pairs`, a free edge of this body and what it became in `after`, moved no farther
    /// than `reach`, has its face on the other side, or runs round more than once.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and point solves.
    pub fn turned(
        &mut self,
        k: &Kernel,
        after: &mut Brep,
        pairs: &[[EdgeId; 2]],
        reach: f64,
    ) -> Result<bool> {
        let joined = JOINED_WITHIN * self.before.tolerance().max(after.tolerance());
        for &[was, is] in pairs {
            let within = joined
                .max(edge::tolerance(&self.before, was)?)
                .max(edge::tolerance(after, is)?);
            let (mut was, mut is) = (Free(&mut self.before, was), Free(after, is));
            if comes_round(k, is.curve()?, &edge::interval(is.0, is.1)?, within)? {
                return Ok(true);
            }
            let same = match was.over(k, &mut is, reach, within)? {
                None => is.over(k, &mut was, reach, within)?,
                read => read,
            };
            let same = match same {
                None => match (was.bend(k)?, is.bend(k)?) {
                    (Some(was), Some(is)) => was.as_in(&is),
                    _ => None,
                },
                read => read,
            };
            if same == Some(false) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// A free edge of a body.
struct Free<'a>(&'a mut Brep, EdgeId);

/// The side of its bend a free edge's face lies on, where the edge bends one way.
#[derive(Debug, Clone, Copy)]
enum Bend {
    /// Of an edge that bends in its flat face: whether the face lies on the side it bends to.
    Inside(bool),
    /// Of an edge across its face, such as the end of a tube: the unit normal of the plane it bends in,
    /// on the face's side. It turns over nowhere along a plane's section of a face, which the plane
    /// is nowhere tangent to.
    Across(Vec3),
}

impl Bend {
    /// Whether the face lies on the same side here as in `other`; `None` where the two can't be told.
    fn as_in(&self, other: &Self) -> Option<bool> {
        match (self, other) {
            (Self::Inside(a), Self::Inside(b)) => Some(a == b),
            // (of two planes that are not one and the same or side by side, neither side is the other's)
            (Self::Across(a), Self::Across(b)) if a.cross(*b).length() <= EFF_ZERO_SQRT => {
                Some(a.dot(*b) > 0.0)
            }
            _ => None,
        }
    }
}

impl Free<'_> {
    /// At the edge's parameter `t`: its point, its direction and the direction from it into its face,
    /// square to it.
    fn at(&mut self, k: &Kernel, t: f64) -> Result<[Vec3; 3]> {
        let u = self.edgeuse()?;
        let read = evaluate_binormal(k, self.0, u, t, true, &BinormalOptions::default())?;
        Ok([read.point, read.tangent.unitize()?, read.binormal])
    }

    /// Whether the face lies on the same side of this edge as `other`'s does of `other`, read at an end
    /// of `other` that lies over this edge ([`FreeEdges`]); `None` where neither end does.
    fn over(
        &mut self,
        k: &Kernel,
        other: &mut Free<'_>,
        reach: f64,
        within: f64,
    ) -> Result<Option<bool>> {
        let ends = edge::interval(other.0, other.1)?;
        for t in [ends.min(), ends.max()] {
            let [end, _, into_other] = other.at(k, t)?;
            let Some(foot) = closest_point(k, self.0, self.1, end)? else {
                continue;
            };
            let [point, along, into] = self.at(k, foot.parameter)?;
            let gap = end - point;
            // (square to the edge and to the way into the face: along the normal)
            let above = gap.dot(along).abs() <= within && gap.dot(into).abs() <= within;
            if above && gap.length() <= reach + within {
                return Ok(Some(into.dot(into_other) > 0.0));
            }
        }
        Ok(None)
    }

    /// The side of its bend the face lies on, where the edge bends one way all along; `None` for one
    /// that is straight, bends both ways or can't be told.
    ///
    /// Read on a spline of degree 2, rational or not, as a circle, an ellipse and every piece of
    /// them are: each of its spans is a piece of one conic, which bends one way, so one reading in
    /// each span the edge runs over is the whole of it.
    fn bend(&mut self, k: &Kernel) -> Result<Option<Bend>> {
        let over = edge::interval(self.0, self.1)?;
        let u = self.edgeuse()?;
        let flat = match face(self.0, u)? {
            Some(f) => matches!(
                self.0.face(f)?.surface.as_ref().map(Surface::kind),
                Some(SurfaceKind::Plane(_))
            ),
            None => false,
        };
        let curve = self.curve()?;
        let spline = matches!(curve.kind(), CurveKind::BSpline(_) | CurveKind::Ellipse(_));
        if !spline || curve.degree()? != 2 {
            return Ok(None);
        }
        let mut ends = vec![over.min()];
        let (knots, _) = curve.knots(k, None)?;
        ends.extend(
            knots
                .into_iter()
                .filter(|&t| over.min() < t && t < over.max()),
        );
        ends.push(over.max());
        let mut bends = Vec::new();
        for (&from, &to) in ends.iter().zip(ends.iter().skip(1)) {
            let t = 0.5 * (from + to);
            let d = curve.evaluate(k, t, 2, true, true)?;
            let (Some(&first), Some(&second)) = (d.get(1), d.get(2)) else {
                return Ok(None);
            };
            bends.push((t, first, second));
        }
        let mut all: Option<Bend> = None;
        for (t, first, second) in bends {
            let [_, _, into] = self.at(k, t)?;
            // (square to the plane the edge bends in; on a straight span only rounding is left of it)
            let axis = first.cross(second);
            if axis.length() <= EFF_ZERO_SQRT * first.length() * (first.length() + second.length())
            {
                return Ok(None);
            }
            let axis = axis.unitize()?;
            let here = if flat {
                Bend::Inside(axis.cross(first).dot(into) > 0.0)
            } else {
                Bend::Across(if axis.dot(into) > 0.0 { axis } else { -axis })
            };
            match all {
                None => all = Some(here),
                Some(before) if before.as_in(&here) == Some(true) => {}
                Some(_) => return Ok(None),
            }
        }
        Ok(all)
    }

    fn curve(&self) -> Result<&Curve> {
        edge::curve(self.0, self.1)?
            .ok_or_else(|| SolidError::invalid_input(OP, "a free edge without a curve"))
    }

    /// The use of the edge in its face's loop.
    fn edgeuse(&self) -> Result<EdgeuseId> {
        primary_edgeuse(self.0, self.1)?
            .ok_or_else(|| SolidError::invalid_input(OP, "a free edge without an edge use"))
    }
}

/// Whether `curve` passes one of its two ends over `over` again on the way to the other, within `within`:
/// an edge that is its own arc and a whole turn more. (Where the two ends are one, a closed curve comes
/// to it at its end, not on the way.)
fn comes_round(k: &Kernel, curve: &Curve, over: &Extent1d, within: f64) -> Result<bool> {
    let options = GlobalPointSolveOptions::<NoObject>::default();
    for end in [over.min(), over.max()] {
        let point = curve.evaluate_point(k, end)?;
        let feet = curve.global_point_solve(
            k,
            over,
            SolverOperation::Minimize,
            point,
            within,
            SolutionRequested::All,
            &options,
        )?;
        for foot in feet.as_slice() {
            let t = foot.start.param(0)?;
            // (a circle's solve can answer with the angle a turn on, which is not on the edge)
            if !(over.min() < t && t < over.max()) {
                continue;
            }
            let on_the_way = |piece: Extent1d| -> Result<bool> {
                Ok(!curve.is_degenerate(k, within, Some(&piece))?)
            };
            if curve.evaluate_point(k, t)?.distance(point) <= within
                && on_the_way(Extent1d::from_min_max(over.min(), t))?
                && on_the_way(Extent1d::from_min_max(t, over.max()))?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// How many pieces the links `links` (each written from both its ends) join their members into.
fn joined<T: Copy + Ord>(links: &BTreeMap<T, Vec<T>>) -> usize {
    let mut seen: BTreeSet<T> = BTreeSet::new();
    let mut pieces = 0;
    for &first in links.keys() {
        if !seen.insert(first) {
            continue;
        }
        pieces += 1;
        let mut open = vec![first];
        while let Some(at) = open.pop() {
            for &next in links.get(&at).into_iter().flatten() {
                if seen.insert(next) {
                    open.push(next);
                }
            }
        }
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::math::CPoint;

    /// Three strips in a row, each with its own two free ends and the outer two with a free side:
    /// 3 faces, 1 piece, 1 rim of 8 edges.
    const STRIPS: SheetShape = SheetShape {
        faces: 3,
        pieces: 1,
        rims: 1,
        free_edges: 8,
        branches: 0,
        closes: false,
        loosest: 1e-6,
        tolerance: 1e-6,
    };

    #[test]
    fn links_join_into_pieces() {
        let links = BTreeMap::from([(1, vec![2]), (2, vec![1, 3]), (3, vec![2]), (4, vec![])]);
        assert_eq!(joined(&links), 2);
        assert_eq!(joined(&BTreeMap::<u8, Vec<u8>>::new()), 0);
    }

    /// A circle of radius 18 run round five quarters, each a span of a rational spline of degree 2. The
    /// first quarter, the first three and a part of the fourth, and the whole circle, which ends where it
    /// starts, come by neither of their ends on the way. The whole five quarters come by the start again
    /// after four and by the end after one.
    #[test]
    fn an_arc_and_a_whole_turn_comes_round() {
        let k = Kernel::default();
        let half = std::f64::consts::FRAC_1_SQRT_2;
        // (the homogeneous point: its coordinates times its weight)
        let at = |quarters: f64, far: f64, w: f64| {
            let (sin, cos) = det::sin_cos(std::f64::consts::FRAC_PI_2 * quarters);
            CPoint::new(18.0 * far * w * cos, 18.0 * far * w * sin, 0.0, w)
        };
        let mut points = vec![at(0.0, 1.0, 1.0)];
        let mut knots = vec![0.0; 3];
        for quarter in 0..5_u8 {
            let from = f64::from(quarter);
            points.push(at(from + 0.5, 1.0 / half, half));
            points.push(at(from + 1.0, 1.0, 1.0));
            knots.extend([from + 1.0; 2]);
        }
        knots.push(5.0);
        let curve = Curve::from(BSplineCurve::from_data(3, 10, 13, 2, &points, &knots).unwrap());
        for (quarters, round) in [(1.0, false), (3.7, false), (4.0, false), (5.0, true)] {
            let over = Extent1d::from_min_max(0.0, quarters);
            let said = comes_round(&k, &curve, &over, 1e-5).unwrap();
            assert_eq!(said, round, "{quarters}");
        }
    }

    /// The same shape and one with an edge closed to a point are kept; a face come off (2 pieces,
    /// 2 rims, 10 free edges), a slit (10 free edges in one rim), a corner whose free edges no
    /// longer meet (9), a lost face and three faces at an edge are not; nor is a corner that holds
    /// a gap of 0.1 in its tolerance, unless the body held one before.
    #[test]
    fn a_shape_is_kept_only_whole() {
        assert!(STRIPS.is_open() && STRIPS.is_plain());
        assert!(STRIPS.kept_by(&STRIPS));
        let with = |change: &dyn Fn(&mut SheetShape)| {
            let mut after = STRIPS;
            change(&mut after);
            STRIPS.kept_by(&after)
        };
        assert!(with(&|s| s.free_edges = 7));
        assert!(!with(&|s| (s.pieces, s.rims, s.free_edges) = (2, 2, 10)));
        assert!(!with(&|s| s.free_edges = 10));
        assert!(!with(&|s| s.free_edges = 9));
        assert!(!with(&|s| s.rims = 2));
        assert!(!with(&|s| s.faces = 2));
        assert!(!with(&|s| s.branches = 1));
        assert!(!with(&|s| s.closes = true));
        assert!(with(&|s| s.loosest = 9e-6));
        assert!(!with(&|s| s.loosest = 0.1));
        let loose = SheetShape {
            loosest: 0.1,
            ..STRIPS
        };
        assert!(loose.kept_by(&loose));
    }
}

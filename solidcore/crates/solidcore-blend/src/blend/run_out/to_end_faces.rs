//! (not in the fork, tangency-labs/solidcraft#43998) A chamfer that goes on past the flat face its
//! edge ends on, to the faces behind it.
//!
//! The executives end a chamfer on the plane of the face at its edge's end, carried on as far as
//! the chamfer reaches. That is the chamfer where the face reaches as far. Where the face stops
//! short of it at an inside corner and leans back over the chamfer, its plane runs on into the
//! part there, and the wedge between that plane and the face past the corner stays behind.
//!
//! What a chamfer takes off a straight convex edge between two flat faces is the part's material
//! between its flat and the edge: the piece at the edge of the part within the chamfer's section
//! carried along the edge's line ([`ChamferToEndFaces::run`]). The application makes that piece with
//! one boolean, and [`ChamferToEndFaces::reads`] decides from its faces whether it is the chamfer's
//! alone. It is where
//! - every face of it is flat, and each that is not in one of the section's three planes closes
//!   it at one end: its outward normal has a part along the edge, back past the edge's start or on
//!   past its end. Then no wall or floor runs along the chamfer inside it;
//! - all that close it at the start lie before all that close it at the end. Then each line along
//!   the edge's direction enters the piece once and leaves it once, so it runs under no notch;
//! - at an end where it goes past the plane of a face the edge ends on, it goes no further than the
//!   edge does: a chamfer ends with its edge, and does not follow a wall that runs on beside it
//!   (solidcraft#33634);
//! - nothing of the part stands on it: no inside corner in the plane of either of the edge's faces
//!   touches it ([`ChamferToEndFaces::is_bare`]).
//!
//! An edge that ends at an inside corner of its own, on faces square to it, is chamfered as far as
//! that corner: the section stops there.

use super::{edge_hull, leaving_tangent, one, RunOut, RunOutKind, RunOutSection, Trough, TANGENT};
use crate::blend::carried_face::{face_normal_at, plane_normal};
use crate::blend::chamfer_section;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::straight_wedge::{flat_wedge, StraightWedge, CORNER};
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::math::det;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::surface::procedural_blend::chamfer::ChamferSize;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel, Point3, Result, Vec3};

const OP: &str = "blend::run_out::to_end_faces";

/// Which side of [`Trough::of`] a chamfer's flat is: the others are the edge's two faces.
const FLAT: usize = 1;

/// One end of a chamfered edge.
#[derive(Debug, Clone, Default)]
struct End {
    /// Whether the section stops square at it: another edge there is an inside corner.
    stopped: bool,
    /// The faces the edge ends on, but for its own two: a point and the outward unit normal of
    /// each. None where the section stops.
    planes: Vec<(Point3, Vec3)>,
}

/// One edge's chamfer, to be cut as the material between its flat and the edge
/// ([`plan_chamfers_to_end_faces`]).
#[derive(Debug, Clone)]
pub struct ChamferToEndFaces {
    /// The section and how far it is carried along the edge's line.
    pub run: RunOut,
    /// Whether what it takes is all its edge's chamfer takes, whatever the others picked are. Not
    /// where the section stops at a corner that another picked edge comes to: the chamfers are
    /// mitred there, past the stop.
    pub whole: bool,
    wedge: StraightWedge,
    ends: [End; 2],
}

/// What [`ChamferToEndFaces::reads`] finds of a piece that is the chamfer's alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChamferPiece {
    /// Whether it goes past the plane of a face its edge ends on: a chamfer ended on that plane
    /// leaves some of it behind.
    pub past_an_end: bool,
    /// From where to where along the edge it lies, from the edge's start.
    span: [f64; 2],
}

/// Whether `e` ends on a flat face that leans along it, neither square to the edge nor along it: a
/// cheap look, before a copy of the part is made for [`plan_chamfers_to_end_faces`].
///
/// # Errors
/// The kernel's errors from the topology walk.
pub fn ends_on_a_leaning_face(k: &Kernel, b: &Brep, e: EdgeId) -> Result<bool> {
    let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
        return Ok(false);
    };
    let span = vertex::point(b, t)? - vertex::point(b, s)?;
    let length = span.length();
    if !(length > 0.0 && length.is_finite()) {
        return Ok(false);
    }
    let along = span * (1.0 / length);
    let own = edge::faces(b, e, None)?;
    for v in [s, t] {
        for f in vertex::faces(b, v)? {
            if own.contains(&f) {
                continue;
            }
            // (the leanings that matter are far above the tolerance the face is flat within)
            let Some(n) = plane_normal(k, b, f, brep_zone_tol_3d(k, b, SmallTopoType::default()))?
            else {
                continue;
            };
            if n.cross(along).length() > CORNER && n.dot(along).abs() > CORNER {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether `left`, what a part still holds of the `piece` its chamfer takes, is more than two
/// volumes that are one may differ by ([`super::same_volume`]). Against the piece, not the part: how
/// large the rest of the part is says nothing about the chamfer.
#[must_use]
pub fn leaves_behind(piece: f64, left: f64) -> bool {
    left > 0.0 && !super::same_volume(piece, piece - left)
}

/// The chamfers of `edges`, `sizes` each, the first size along `firsts` (either face where there are
/// none: equal distances), as the material between each one's flat and its edge. For each edge
/// `None` where it is not a straight one between flat faces that ends on flat faces, or where it
/// goes on past an end into another edge. `None` for all where none can go past a face it ends on:
/// no such face has an inside corner within the chamfer; and where one of `edges` is itself an
/// inside corner, whose chamfer adds material that these could take off.
///
/// # Errors
/// The kernel's errors from the wedges, the topology walks and the bounding box; a cancel.
pub fn plan_chamfers_to_end_faces(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    firsts: Option<&[FaceId]>,
    sizes: &[ChamferSize],
) -> Result<Option<Vec<Option<ChamferToEndFaces>>>> {
    if edges.is_empty()
        || edges.len() != sizes.len()
        || firsts.is_some_and(|firsts| firsts.len() != edges.len())
    {
        return Ok(None);
    }
    let part = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(part > 0.0 && part.is_finite()) {
        return Ok(None);
    }
    for &e in edges {
        if is_concave_edge(k, b, e)? {
            return Ok(None);
        }
    }
    let mut cuts = Vec::new();
    let mut goes_past = false;
    for (i, (&e, &size)) in edges.iter().zip(sizes).enumerate() {
        k.check_cancelled(OP)?;
        let first = firsts.and_then(|firsts| firsts.get(i)).copied();
        let mut cut = planned(k, b, e, first, size, part)?;
        if let Some(cut) = &mut cut {
            for (end, v) in cut.ends.iter().zip(cut.wedge.vertices) {
                if end.stopped {
                    let others = vertex::edges(b, v, None)?;
                    cut.whole &= !others.iter().any(|o| *o != e && edges.contains(o));
                }
            }
            goes_past |= cut.may_go_past_an_end(k, b)?;
        }
        cuts.push(cut);
    }
    Ok(goes_past.then_some(cuts))
}

/// [`plan_chamfers_to_end_faces`] for one edge of a part `part` across.
fn planned(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    first: Option<FaceId>,
    size: ChamferSize,
    part: f64,
) -> Result<Option<ChamferToEndFaces>> {
    let tolerance = (part * 1e-9).max(1e-9);
    let Some(w) = flat_wedge(k, b, e, tolerance)? else {
        return Ok(None);
    };
    if w.concave {
        return Ok(None);
    }
    let Some(mut run) = sized(&w, first, size, part, tolerance) else {
        return Ok(None);
    };
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::default()).max(tolerance);
    let mut ends = [End::default(), End::default()];
    let places = w.vertices.into_iter().zip([w.start, w.end]);
    let ways_out = [w.along * -1.0, w.along];
    for ((end, (v, at)), way_out) in ends.iter_mut().zip(places).zip(ways_out) {
        for other in vertex::edges(b, v, None)? {
            if other == e {
                continue;
            }
            // an edge that goes on tangentially is chamfered with what it goes on into
            if leaving_tangent(k, b, other, v)?.is_some_and(|out| out.dot(way_out) >= TANGENT) {
                return Ok(None);
            }
            end.stopped |= is_concave_edge(k, b, other)?;
        }
        for f in vertex::faces(b, v)? {
            if w.faces.contains(&f) {
                continue;
            }
            let Some(n) = plane_normal(k, b, f, tolerance)? else {
                return Ok(None);
            };
            if end.stopped {
                if n.cross(w.along).length() * run.reach > tolerance {
                    return Ok(None);
                }
                continue;
            }
            // the plane's normal points either way, the face's out of the material
            let Some(out) = face_normal_at(k, b, f, at, zone)? else {
                return Ok(None);
            };
            end.planes.push((at, out));
        }
    }
    let [from_start, to_end] = &ends;
    if from_start.stopped {
        run.from = 0.0;
    }
    if to_end.stopped {
        run.to = (w.end - w.start).length();
    }
    Ok(Some(ChamferToEndFaces {
        run,
        whole: true,
        wedge: w,
        ends,
    }))
}

/// The run of a chamfer of `size` on `w`, the first size along `first`: [`one`]'s, with each of its
/// contact points as far in along its face as the size asks. `None` for a size with no chamfer
/// there, or a `first` that is no face of the edge.
fn sized(
    w: &StraightWedge,
    first: Option<FaceId>,
    size: ChamferSize,
    part: f64,
    tolerance: f64,
) -> Option<RunOut> {
    let turned = match first {
        Some(f) if f == w.faces[1] => true,
        Some(f) if f != w.faces[0] => return None,
        _ => false,
    };
    let [a, z] = match size {
        ChamferSize::Distances(each) => each,
        other => {
            let [i0, i1] = w.into;
            let wedge = det::atan2(i0.cross(i1).length(), i0.dot(i1));
            let [p, q] = chamfer_section::ends(wedge, [0.0; 2], other)?;
            [det::hypot(p[0], p[1]), det::hypot(q[0], q[1])]
        }
    };
    if !(a > 0.0 && z > 0.0 && a.is_finite() && z.is_finite()) {
        return None;
    }
    // by the edge's faces, as `w` lists them
    let set_back = if turned { [z, a] } else { [a, z] };
    let mut run = one(w, RunOutKind::Chamfer, a.max(z), part, tolerance)?;
    // the frame's x runs into one of the two faces ([`one`])
    let ([into_x, into_other], [on_x, on_other]) = if run.x == w.into[0] {
        (w.into, set_back)
    } else {
        ([w.into[1], w.into[0]], [set_back[1], set_back[0]])
    };
    let (p, q) = (into_x * on_x, into_other * on_other);
    let middle = (w.start + w.end) * 0.5;
    run.section = RunOutSection::Triangle([[0.0, 0.0], [on_x, 0.0], [q.dot(run.x), q.dot(run.y)]]);
    run.inside = middle + (p + q) * 0.25;
    run.face_point = middle + (p + q) * 0.5;
    run.bands = [Some(on_x), Some(on_other)];
    Some(run)
}

impl ChamferToEndFaces {
    /// How far along the edge from its start `q` is.
    fn along(&self, q: Point3) -> f64 {
        (q - self.wedge.start).dot(self.wedge.along)
    }

    /// Whether a face the edge ends on has an inside corner within the section: only there can the
    /// chamfer go on behind the face, past its plane.
    ///
    /// # Errors
    /// The kernel's errors from the topology walk.
    fn may_go_past_an_end(&self, k: &Kernel, b: &mut Brep) -> Result<bool> {
        let Some(trough) = Trough::of(&self.run) else {
            return Ok(false);
        };
        for (end, v) in self.ends.iter().zip(self.wedge.vertices) {
            if end.stopped {
                continue;
            }
            for f in vertex::faces(b, v)? {
                if self.wedge.faces.contains(&f) {
                    continue;
                }
                for e in face_edges(b, f)? {
                    let hull = edge_hull(k, b, e, self.run.tolerance)?;
                    if !trough.is_clear_of(&hull, self.run.tolerance) && is_concave_edge(k, b, e)? {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// What `piece`, the part's material within [`Self::run`] at the edge, is: `None` where it is
    /// not the chamfer's alone (the module's note).
    ///
    /// # Errors
    /// The kernel's errors from the topology walk; a cancel.
    pub fn reads(&self, k: &Kernel, piece: &mut Brep) -> Result<Option<ChamferPiece>> {
        let Some(trough) = Trough::of(&self.run) else {
            return Ok(None);
        };
        let near = brep_zone_tol_3d(k, piece, SmallTopoType::default()).max(self.run.tolerance);
        // how far the faces that close it at its start go, and where those at its end begin
        let (mut started, mut ended) = (f64::NEG_INFINITY, f64::INFINITY);
        let mut span = [f64::INFINITY, f64::NEG_INFINITY];
        let mut corners = Vec::new();
        for f in piece.face_list().to_vec() {
            k.check_cancelled(OP)?;
            if plane_normal(k, piece, f, near)?.is_none() {
                return Ok(None);
            }
            let mut hull = Vec::new();
            for e in face_edges(piece, f)? {
                hull.extend(edge_hull(k, piece, e, self.run.tolerance)?);
            }
            let Some(&at) = hull.first() else {
                return Ok(None);
            };
            let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
            for q in &hull {
                let t = self.along(*q);
                (low, high) = (low.min(t), high.max(t));
            }
            span = [span[0].min(low), span[1].max(high)];
            let on_a_side = trough
                .0
                .iter()
                .any(|(n, on)| hull.iter().all(|q| (*q - *on).dot(*n).abs() <= near));
            if !on_a_side {
                let Some(out) = face_normal_at(k, piece, f, at, near)? else {
                    return Ok(None);
                };
                let lean = out.dot(self.wedge.along);
                if lean > CORNER {
                    ended = ended.min(low);
                } else if lean < -CORNER {
                    started = started.max(high);
                } else {
                    return Ok(None);
                }
            }
            corners.extend(hull);
        }
        let closed = started.is_finite() && ended.is_finite();
        if !closed || started > ended + near {
            return Ok(None);
        }
        let length = (self.wedge.end - self.wedge.start).length();
        let within_the_edge = [span[0] >= -near, span[1] <= length + near];
        let mut past_an_end = false;
        for (end, within) in self.ends.iter().zip(within_the_edge) {
            let past = end
                .planes
                .iter()
                .any(|(at, out)| corners.iter().any(|q| (*q - *at).dot(*out) > near));
            if past && !within {
                return Ok(None);
            }
            past_an_end |= past;
        }
        Ok(Some(ChamferPiece { past_an_end, span }))
    }

    /// Whether nothing of the part `b` stands on `piece` ([`Self::reads`]): what stood there would
    /// be left loose, or hanging over the chamfer. Where something does, it meets the plane of one of
    /// the edge's faces in an inside corner that touches the piece.
    ///
    /// # Errors
    /// The kernel's errors from the topology walk; a cancel.
    pub fn is_bare(&self, k: &Kernel, b: &mut Brep, piece: &ChamferPiece) -> Result<bool> {
        let Some(trough) = Trough::of(&self.run) else {
            return Ok(false);
        };
        let near = brep_zone_tol_3d(k, b, SmallTopoType::default()).max(self.run.tolerance);
        for f in b.face_list().to_vec() {
            k.check_cancelled(OP)?;
            let Some(normal) = plane_normal(k, b, f, near)? else {
                continue;
            };
            let edges = face_edges(b, f)?;
            let Some(at) = first_corner(b, &edges)? else {
                continue;
            };
            let side = trough.0.iter().position(|(n, on)| {
                n.cross(normal).length() <= CORNER && (at - *on).dot(*n).abs() <= near
            });
            let Some(side) = side.filter(|&side| side != FLAT) else {
                continue;
            };
            for e in edges {
                let hull = edge_hull(k, b, e, self.run.tolerance)?;
                // clear of it in the face's own plane: past another side, or before or after it
                let clear = trough.0.iter().enumerate().any(|(i, (n, on))| {
                    i != side && hull.iter().all(|q| (*q - *on).dot(*n) >= -near)
                }) || hull.iter().all(|q| self.along(*q) <= piece.span[0] + near)
                    || hull.iter().all(|q| self.along(*q) >= piece.span[1] - near);
                if !clear && is_concave_edge(k, b, e)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

/// Where the first of `edges` that has a start is.
fn first_corner(b: &Brep, edges: &[EdgeId]) -> Result<Option<Point3>> {
    for &e in edges {
        let start: Option<VertexId> = edge::start_vertex(b, e)?;
        if let Some(v) = start {
            return Ok(Some(vertex::point(b, v)?));
        }
    }
    Ok(None)
}

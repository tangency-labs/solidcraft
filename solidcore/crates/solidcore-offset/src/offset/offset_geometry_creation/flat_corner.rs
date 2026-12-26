//! Where the edges at a corner of flat faces end once one of the faces has moved.
//!
//! Not upstream. A face `F` of a body moves along its normal while the other faces at a corner
//! `C` stay. The body then gains, or loses, the space between `F` and its new plane, and at the
//! corner that space is bounded by the planes of the two faces beside `F` that grow with the
//! move: the one across a convex edge as `F` moves out of the body, the one across a concave edge
//! as it moves in. Near `C` the body is the cone of its corner, so the end of every edge there
//! follows from the planes and the cone alone, however many faces meet:
//!
//! - an edge of `F` runs in the plane of the face beside it, from its other end to the first of
//!   the corner's faces it meets there, or to the plane of the other face beside `F` where that
//!   one grows;
//! - any other edge stays, but for one that starts into the space between: `F`'s new plane cuts it.
//!
//! With three faces, and with four where the edges are of one kind, the faces next to an edge's
//! ends are the ones that bound it (`first_cut_from_far_end`). With more, an edge can run up to a
//! face none of its own faces meets at the corner. A wall beside a fold that starts exactly in an
//! inside corner of the walls, leaving a thin strip of the slope beside it: moved in, the wall's
//! upright edge rises past the strip's plane and ends under the flat behind the fold. Ended at the
//! strip's plane, it left the flat hanging over the strip.

use super::{
    curve_of, dangling, distance, surface_of, ClassObject, Kernel, OffsetBrep, OffsetExecutive,
    OffsetGeometryCreation, Point3, Result, SolutionObject, SolutionRequested, SolverOperation,
    Vec3,
};

/// The sine below which two directions, or a direction and a plane, count as in line. The corner's
/// cuts are not found across a smaller angle.
const IN_LINE: f64 = 1e-6;

/// An edge at the corner: the direction it leaves in, whether it is convex, and its two faces, each
/// with the direction from the edge into it, square to the edge.
struct Spoke<O> {
    edge: O,
    along: Vec3,
    convex: bool,
    sides: [(O, Vec3); 2],
}

impl<O: Copy + PartialEq> Spoke<O> {
    /// The face across the edge from `face`; `None` where `face` is not beside it.
    fn across(&self, face: O) -> Option<O> {
        match self.sides {
            [(f, _), (g, _)] if f == face => Some(g),
            [(f, _), (g, _)] if g == face => Some(f),
            _ => None,
        }
    }
}

/// A face at the corner: its outward normal, and its two edges there, each with the direction it
/// leaves in and the direction from it into the face.
struct Leaf<O> {
    face: O,
    normal: Vec3,
    edges: [(Vec3, Vec3); 2],
}

impl<O> Leaf<O> {
    /// How far along `way` from `from`, both from the corner, the face's plane is crossed; `None`
    /// where they are in line.
    fn crossed(&self, from: Vec3, way: Vec3) -> Option<f64> {
        let slope = way.dot(self.normal);
        (slope.abs() > IN_LINE * way.length()).then(|| -from.dot(self.normal) / slope)
    }

    /// Whether the point `r` of the face's plane, from the corner, is in the face's sector there,
    /// to within `tol`.
    fn holds(&self, r: Vec3, tol: f64) -> bool {
        let [(_, a), (other, b)] = self.edges;
        let (in_a, in_b) = (r.dot(a) >= -tol, r.dot(b) >= -tol);
        // a sector of more than half a turn has its other edge behind the first
        if a.dot(other) < -IN_LINE {
            in_a || in_b
        } else {
            in_a && in_b
        }
    }
}

/// A corner of flat faces, one of which moves.
pub(super) struct FlatCorner<O> {
    at: Point3,
    spokes: Vec<Spoke<O>>,
    leaves: Vec<Leaf<O>>,
    moved: O,
    /// How far the moved face goes along its outward normal.
    by: f64,
}

impl<O: ClassObject + SolutionObject> FlatCorner<O> {
    /// The corner at `vertex`, on the shell `shell`, where five or more flat faces meet by straight
    /// edges of both kinds and one of them moves along its normal by more than `tol`, the flatness;
    /// `None` for any other.
    ///
    /// # Errors
    ///
    /// Those of the topology reads and of the edges' and surfaces' evaluations.
    pub(super) fn read(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        vertex: O,
        shell: Option<O>,
        tol: f64,
    ) -> Result<Option<Self>> {
        let edges = brep.vertex_edges(vertex)?;
        if edges.len() < 5 {
            return Ok(None);
        }
        let at = brep.vertex_point(vertex)?;
        let mut spokes = Vec::new();
        // the moved faces at the corner, each with its new surface
        let mut moves: Vec<(O, O)> = Vec::new();
        for edge in edges {
            let mut side = None;
            for eu in brep.edge_edgeuses(edge)? {
                let Some(fu) = brep.edgeuse_faceuse(eu)? else {
                    continue;
                };
                if side.is_none() && brep.faceuse_shell(fu)? == shell {
                    side = Some(eu);
                }
                let Some(face) = brep.edgeuse_face(eu)? else {
                    continue;
                };
                if !executive.moves_face_surface(face) || moves.iter().any(|&(f, _)| f == face) {
                    continue;
                }
                let new = match executive.offset_edgeuse(eu) {
                    Some(offset) => brep.edgeuse_face(offset)?,
                    None => None,
                };
                if let Some(new) = new {
                    if let Some(surface) = brep.face_surface(new)? {
                        moves.push((face, surface));
                    }
                }
            }
            let Some(side) = side else {
                return Ok(None);
            };
            let Some(other) = brep.edgeuse_radial(side)?.filter(|&other| other != side) else {
                return Ok(None);
            };
            let (Some(f), Some(g)) = (brep.edgeuse_face(side)?, brep.edgeuse_face(other)?) else {
                return Ok(None);
            };
            let Some(end) = brep
                .edge_other_vertex(edge, vertex)?
                .filter(|&v| v != vertex)
            else {
                return Ok(None);
            };
            // (the edge between two planes is straight)
            let Ok(along) = (brep.vertex_point(end)? - at).unitize() else {
                return Ok(None);
            };
            spokes.push(Spoke {
                edge,
                along,
                convex: brep.edgeuse_is_convex_radial_sector(k, side, 10)?,
                sides: [
                    (f, brep.edgeuse_middle_binormal(k, side)?),
                    (g, brep.edgeuse_middle_binormal(k, other)?),
                ],
            });
        }
        let convex = spokes.iter().filter(|s| s.convex).count();
        let &[(moved, new)] = moves.as_slice() else {
            return Ok(None);
        };
        if convex == 0 || convex == spokes.len() {
            return Ok(None);
        }
        let mut leaves: Vec<Leaf<O>> = Vec::new();
        for face in spokes.iter().flat_map(|s| s.sides.map(|(f, _)| f)) {
            if leaves.iter().any(|l| l.face == face) {
                continue;
            }
            let Some(leaf) = Self::leaf(k, brep, &spokes, face, tol)? else {
                return Ok(None);
            };
            leaves.push(leaf);
        }
        // one round of faces
        if leaves.len() != spokes.len() {
            return Ok(None);
        }
        let plane = surface_of(brep, new)?.is_planar(k, tol)?;
        let Some(leaf) = leaves.iter().find(|l| l.face == moved) else {
            return Ok(None);
        };
        let by = (plane.point - at).dot(leaf.normal);
        if !plane.is_planar || plane.normal.cross(leaf.normal).length() > IN_LINE || by.abs() <= tol
        {
            return Ok(None);
        }
        Ok(Some(Self {
            at,
            spokes,
            leaves,
            moved,
            by,
        }))
    }

    /// `face` at the corner of `spokes`: `None` where it is not flat within `tol`, or not between
    /// two of the edges, or they do not tell its outward side.
    ///
    /// # Errors
    ///
    /// Those of the surface's reads.
    fn leaf(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        spokes: &[Spoke<O>],
        face: O,
        tol: f64,
    ) -> Result<Option<Leaf<O>>> {
        let sur = brep
            .face_surface(face)?
            .ok_or(dangling("face without surface"))?;
        let plane = surface_of(brep, sur)?.is_planar(k, tol)?;
        let Some(normal) = plane.normal.unitize().ok().filter(|_| plane.is_planar) else {
            return Ok(None);
        };
        let mut edges = Vec::new();
        let mut outward: Option<bool> = None;
        for spoke in spokes {
            let (into, beside) = match spoke.sides {
                [(f, into), (_, beside)] | [(_, beside), (f, into)] if f == face => (into, beside),
                _ => continue,
            };
            // the face beside a convex edge falls away behind this one, by a concave one it rises
            let rises = beside.dot(normal);
            let out = (rises < 0.0) == spoke.convex;
            if rises.abs() <= IN_LINE || outward.is_some_and(|before| before != out) {
                return Ok(None);
            }
            outward = Some(out);
            edges.push((spoke.along, into));
        }
        let (&[a, b], Some(out)) = (edges.as_slice(), outward) else {
            return Ok(None);
        };
        Ok(Some(Leaf {
            face,
            normal: if out { normal } else { -normal },
            edges: [a, b],
        }))
    }

    fn leaf_of(&self, face: O) -> Option<&Leaf<O>> {
        self.leaves.iter().find(|l| l.face == face)
    }

    /// The outline of the space between the moved face's two planes on the new one, from the plane
    /// of one face beside the moved one to that of the other; `None` where it does not come round
    /// from the one to the other, which a corner of a sound body does not do.
    ///
    /// Along the plane of the first the outline runs in to the first of the corner's faces it
    /// meets, then along these from edge to edge, to the other face's plane.
    pub(super) fn outline(&self, tol: f64) -> Option<Outline<O>> {
        let moved = self.leaf_of(self.moved)?;
        let beside: Vec<(&Spoke<O>, &Leaf<O>, bool)> = self
            .spokes
            .iter()
            .filter_map(|s| Some((s, self.leaf_of(s.across(self.moved)?)?, self.grows(s))))
            .collect();
        let &[(first, from, from_grows), (last, to, to_grows)] = beside.as_slice() else {
            return None;
        };
        // the first edge's new line: in the plane of the face beside, at the move's height
        let across = first.along.cross(from.normal);
        let climb = across.dot(moved.normal);
        if climb.abs() <= IN_LINE {
            return None;
        }
        let start = across * (self.by / climb);
        let towards = -first.along;
        let mut met: Option<(f64, &Leaf<O>)> = None;
        for leaf in &self.leaves {
            if leaf.face == from.face || leaf.face == self.moved {
                continue;
            }
            let Some(t) = leaf.crossed(start, towards) else {
                continue;
            };
            let bounds = leaf.holds(start + towards * t, tol) || (to_grows && leaf.face == to.face);
            if bounds && met.is_none_or(|(before, _)| t < before) {
                met = Some((t, leaf));
            }
        }
        let (t, mut leaf) = met?;
        let mut at = start + towards * t;
        let mut points = vec![at];
        let mut cut: Vec<(O, Vec3)> = Vec::new();
        // a face that shrinks ends at an edge of its own, which the new plane cuts
        let mut came_by = None;
        if !from_grows {
            let edge = self
                .spokes
                .iter()
                .find(|s| s.edge != first.edge && s.across(from.face).is_some())?;
            leaf = self.leaf_of(edge.across(from.face)?)?;
            cut.push((edge.edge, at));
            came_by = Some(edge.edge);
        }
        for _ in 0..self.leaves.len() {
            // (a face in the plane of the one that grows is one with it here)
            let level = leaf.normal.cross(to.normal).length() <= IN_LINE;
            if leaf.face == to.face || (to_grows && level) {
                // a face that shrinks is left by an edge of its own, too
                let edge = self
                    .spokes
                    .iter()
                    .find(|s| !to_grows && s.edge != last.edge && s.across(to.face).is_some());
                if let Some(edge) = edge.filter(|s| cut.iter().all(|&(e, _)| e != s.edge)) {
                    let beside = at.cross(edge.along).length();
                    if beside <= tol && at.dot(edge.along) > tol {
                        cut.push((edge.edge, at));
                    }
                }
                return Some(Outline {
                    ends: [(first.edge, *points.first()?), (last.edge, at)],
                    cut,
                    points,
                    grown: [from_grows, to_grows],
                });
            }
            // along this face, into it from the edge it was reached by, or away from the plane
            // of the first face
            let line = leaf.normal.cross(moved.normal);
            let inward = match came_by {
                Some(edge) => {
                    let spoke = self.spokes.iter().find(|s| s.edge == edge)?;
                    let into = spoke.sides.iter().find(|&&(f, _)| f == leaf.face)?.1;
                    line.dot(into)
                }
                None => -self.by.signum() * line.dot(from.normal),
            };
            if inward.abs() <= IN_LINE {
                return None;
            }
            let along = line * inward.signum();
            let mut next: Option<(f64, Option<&Spoke<O>>)> = None;
            if to_grows {
                next = to
                    .crossed(at, along)
                    .filter(|&t| t * along.length() > tol)
                    .map(|t| (t, None));
            }
            for spoke in &self.spokes {
                let rise = spoke.along.dot(moved.normal);
                if came_by == Some(spoke.edge)
                    || spoke.across(leaf.face).is_none()
                    || rise * self.by <= 0.0
                    || rise.abs() <= IN_LINE
                {
                    continue;
                }
                let t = (spoke.along * (self.by / rise) - at).dot(along) / along.dot(along);
                if t * along.length() > -tol && next.is_none_or(|(before, _)| t < before) {
                    next = Some((t, Some(spoke)));
                }
            }
            let (t, by) = next?;
            at += along * t;
            points.push(at);
            match by {
                Some(spoke) => {
                    cut.push((spoke.edge, at));
                    came_by = Some(spoke.edge);
                    leaf = self.leaf_of(spoke.across(leaf.face)?)?;
                }
                None => leaf = to,
            }
        }
        None
    }

    /// Whether the face across `spoke` from the moved one grows with the move.
    fn grows(&self, spoke: &Spoke<O>) -> bool {
        spoke.convex == (self.by > 0.0)
    }
}

/// The space between the moved face's two planes at a corner, by its outline on the new one.
/// Points are from the corner.
pub(super) struct Outline<O> {
    /// The moved face's two edges, each with its new end.
    ends: [(O, Vec3); 2],
    /// The other edges the new plane cuts, each with its new end.
    cut: Vec<(O, Vec3)>,
    /// The corners of the outline from the first end to the second.
    points: Vec<Vec3>,
    /// Whether the face beside the moved one at each end grows with the move.
    grown: [bool; 2],
}

impl<O: Copy + PartialEq> Outline<O> {
    /// The new end of `edge`: the corner itself for an edge the new plane does not cut.
    fn end(&self, edge: O) -> Vec3 {
        self.ends
            .iter()
            .chain(&self.cut)
            .find(|&&(e, _)| e == edge)
            .map_or_else(Vec3::default, |&(_, end)| end)
    }

    /// The edges the corner comes apart into: the outline's, and one from the corner to each of
    /// its ends in the plane of a face that grows.
    fn sides(&self, at: Point3) -> Vec<[Point3; 2]> {
        let mut sides: Vec<[Point3; 2]> = Vec::new();
        let ends = [self.points.first(), self.points.last()];
        for (end, grown) in ends.into_iter().zip(self.grown) {
            if let Some(&end) = end.filter(|_| grown) {
                sides.push([at, at + end]);
            }
        }
        for (&a, &b) in self.points.iter().zip(self.points.iter().skip(1)) {
            sides.push([at + a, at + b]);
        }
        sides
    }
}

impl OffsetGeometryCreation {
    /// Not upstream: the parameter on `curve_3d`, the new curve of `base_edge`, of the edge's end at
    /// `base_vertex` where that is a corner of five or more flat faces ([`FlatCorner`]). `None` at
    /// any other vertex, and where the end is not on the curve.
    ///
    /// # Errors
    ///
    /// Those of [`FlatCorner::read`] and of the point solve.
    pub(super) fn end_at_flat_corner<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        [base_edgeuse, base_edge, base_vertex, curve_3d]: [O; 4],
    ) -> Result<Option<f64>> {
        let tol = 10.0 * self.this_approx_tol_3d;
        let Some(fu) = brep.edgeuse_faceuse(base_edgeuse)? else {
            return Ok(None);
        };
        let shell = brep.faceuse_shell(fu)?;
        let Some(corner) = FlatCorner::read(k, brep, &*executive, base_vertex, shell, tol)? else {
            return Ok(None);
        };
        let Some(outline) = corner.outline(tol) else {
            return Ok(None);
        };
        let end = corner.at + outline.end(base_edge);
        let feet = Self::point_solve(
            k,
            brep,
            curve_3d,
            SolverOperation::Minimize,
            end,
            tol,
            None,
            SolutionRequested::Single,
        )?;
        let Some(foot) = feet.get(0) else {
            return Ok(None);
        };
        let t = foot.start.param(0)?;
        let on = curve_of(brep, curve_3d)?.evaluate_point(k, t)?;
        if distance(on, end) > tol {
            return Ok(None);
        }
        executive.note_flat_corner(base_vertex, outline.sides(corner.at));
        Ok(Some(t))
    }
}

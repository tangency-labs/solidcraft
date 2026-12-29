//! Faces narrower than the tolerance (slivers) left out, their sides made one. Some writers leave a
//! face a fraction of a µm wide where two faces meet at a corner: a few µm of a fillet's torus
//! past the line its neighbour ends on, bounded by two long edges that lie within the tolerance of
//! each other and short edges that do too. Such a face has no area in its own parameters (its
//! pcurves meet), so no record holds it. It is the line its two long edges both are: the face is
//! left out, the short edges' vertices made one (each short edge with them), and its two long
//! edges made one, so the faces either side of it meet along it. A face narrower than a loose
//! tolerance may be one the part has (a chamfer a few µm wide on a tiny part), so the body is read
//! with its slivers first, and only the slivers that read names as refused are left out
//! ([`Assembly::finish`]).
//!
//! Two shapes beside that one are collapsed the same way, only where the read refuses the face
//! for enclosing no (u, v) area ("loop encloses no (u, v) area") and names it. A face of several
//! pairs of long edges, each pair running between the same two vertices (once the short edges'
//! are made one) and lying within the tolerance of each other, is the lines its pairs are: each
//! pair is made one edge. A face of short edges alone is a dot: its vertices are made one, within
//! the tolerance of each other, and its edges leave every loop they are in. In both the face's
//! neighbours meet where it was, and the body is read again: if that read is refused the first
//! refusal stands, so a body that does not close is refused as it was.
//!
//! One shape is collapsed whether the read refuses it or not ([`Assembly::collapse_coincident_pairs`]):
//! a face whose one loop is two edges between the same two vertices, proved within the
//! tolerance of each other everywhere, on a surface where such a loop bounds only what lies
//! between its two edges (a plane, a cylinder or a cone). Every point of that face lies within
//! the tolerance of either edge, so it is no face at the tolerance: kept, it fails SMLib's check
//! (`SmFace` tests #33 and #34, two coincident edges of one face) and every operation on the
//! body after it. It has no short edges, so it is no chamfer a few µm wide either (that has
//! four). The faces either side of it meet along the edge kept.

use crate::vec::Vec3Geom as _;
use std::collections::{HashMap, HashSet};

use crate::kernel::{self, CurveEval};
use solidcore::nurbs::math::gamma;
use solidcore_record::Vec3;
use solidcore_record::brep::Surface as BSurface;

use super::{Assembly, Bound, EdgePosition, EdgePositions, R, index};

/// The most pieces a certified length bound may halve an edge into, asked whether it is no
/// longer than the tolerance ([`Assembly::edge_length_within`]): a sliver's short edge is at most
/// the tolerance and the enclosure of the spans as written already settles that, or the enclosure
/// 64 halvings on does (the kernel sums it every 64). A curve that settles neither is not proved
/// short, and its face is kept, so the bound costs this many pieces at most. An edge whose chord
/// lies within its own rounding carries no upper end at all (a degenerate curve), and asking it
/// for a bracket narrowed to the tolerance would halve to the kernel's own cap of 65536 pieces
/// without ever settling, on every such edge of every such file.
const SHORT_EDGE_PIECES: usize = 64;

/// The pieces [`Assembly::edges_alongside`] cuts an edge into to match it in order with
/// another, and the most times it halves a piece whose proof fails.
const ORDER_PIECES: usize = 16;
const ORDER_HALVINGS: u32 = 4;

/// Union-find root of `v` in `parent` (a vertex not in it is its own).
fn root(parent: &HashMap<u32, u32>, mut v: u32) -> u32 {
    while let Some(&p) = parent.get(&v) {
        if p == v {
            break;
        }
        v = p;
    }
    v
}

/// Two long edges of a sliver made one.
#[derive(Clone)]
struct Pair {
    /// The long edge kept, the one made it, and whether that one runs against it.
    kept: u32,
    gone: u32,
    against: bool,
    /// A proved bound on how far apart the two lie (mm), at most `tol`: the kept one's
    /// tolerance covers it.
    apart: f64,
}

/// What collapsing one sliver face does.
#[derive(Clone)]
struct Collapse {
    face: usize,
    /// The short edges, left out wherever they are used.
    short: Vec<u32>,
    /// Each vertex merged into another, to its class's representative.
    merged: HashMap<u32, u32>,
    /// Not the shape the collapse was first made for (one pair of long edges): a dot, or several
    /// pairs.
    wide: bool,
    /// The long edges made one, by pairs (none for a dot).
    pairs: Vec<Pair>,
}

/// A pair of walls folded together, attached along one doubled edge.
struct Flap {
    neighbours: [usize; 4],
    excursions: [u32; 4],
    ends: [[u32; 2]; 2],
    base: Pair,
}

impl Assembly<'_> {
    /// Whether any face is a sliver ([`Self::sliver`]).
    pub(crate) fn has_slivers(&self) -> R<bool> {
        for fi in 0..self.faces.len() {
            if self.sliver(fi)?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Leave out each sliver face of `shells` (above) whose file face is in `named` (one a read
    /// refused), returning the shells with the faces renumbered and each face left out: its file
    /// face, and whether it was not of the first shape ([`Collapse::wide`]). A sliver not named
    /// reads as it is, and is kept. A face of the shapes beside the first ([`Collapse::wide`]) is
    /// only left out where the read refused it for enclosing no (u, v) area: its file face is in
    /// `empty` too.
    pub(crate) fn collapse_slivers(
        &mut self,
        shells: Vec<Vec<(u32, bool)>>,
        named: &[u64],
        empty: &[u64],
    ) -> R<(Vec<Vec<(u32, bool)>>, Vec<(u64, bool)>)> {
        let mut gone: HashSet<usize> = HashSet::new();
        let mut dropped: Vec<(u64, bool)> = Vec::new();
        for fi in 0..self.faces.len() {
            let Some(origin) = self.faces.get(fi).map(|f| f.origin).filter(|o| named.contains(o)) else { continue };
            if let Some(c) = self.sliver(fi)? {
                if c.wide && !empty.contains(&origin) {
                    continue;
                }
                self.apply(&c);
                gone.insert(c.face);
                dropped.push((origin, c.wide));
            }
        }
        let mut shells = shells;
        self.drop_faces(&gone, &mut shells)?;
        Ok((shells, dropped))
    }

    /// Faces `gone` out of the assembly, the rest renumbered in `shells`.
    fn drop_faces(&mut self, gone: &HashSet<usize>, shells: &mut [Vec<(u32, bool)>]) -> R<()> {
        if gone.is_empty() {
            return Ok(());
        }
        let mut renumber = vec![None; self.faces.len()];
        let mut next = 0usize;
        for (fi, slot) in renumber.iter_mut().enumerate() {
            if !gone.contains(&fi) {
                *slot = Some(index(next)?);
                next += 1;
            }
        }
        let mut at = 0usize;
        self.faces.retain(|_| {
            at += 1;
            !gone.contains(&(at - 1))
        });
        // Faces the read has marked by index, renumbered with them.
        self.reseamed = self.reseamed.iter().filter_map(|&f| renumber.get(f).copied().flatten().map(|n| n as usize)).collect();
        for shell in shells.iter_mut() {
            shell.retain_mut(|(f, _)| match renumber.get(*f as usize).copied().flatten() {
                Some(n) => {
                    *f = n;
                    true
                }
                None => false,
            });
        }
        Ok(())
    }

    /// An outline can double back on itself at both ends of a wall (#40244). Each wall
    /// face has area, but the two together enclose nothing. Folding just the hairpins
    /// leaves coincident faces and overlapping edges for the next boolean to join.
    ///
    /// Look across the fold edge of a pair of planar walls. From one end of the fold
    /// to the other, both rims must trace the same three segments: out on one cap,
    /// along the attachment, back on the other cap. Remove the two excursions and
    /// sew the neighbours at the attachment. Only disjoint edits are made together.
    pub(super) fn drop_folded_walls(&mut self, shells: &mut [Vec<(u32, bool)>], uses: &EdgePositions, notes: &mut Vec<String>) -> R<bool> {
        let mut sides = HashMap::new();
        for (si, shell) in shells.iter().enumerate() {
            for &(fi, forward) in shell {
                sides.insert(fi as usize, (si, forward));
            }
        }
        let mut gone = HashSet::new();
        let mut neighbours = HashSet::new();
        let mut joined = HashSet::new();
        let mut merged = HashMap::new();
        let mut excursions = Vec::new();
        let mut pairs = Vec::new();
        for e in 0..self.edges.len() {
            let fold = index(e)?;
            let Some(&[a, b]) = uses.get(&fold).map(Vec::as_slice) else { continue };
            if a.0 == b.0 || [a.0, b.0].iter().any(|f| gone.contains(f) || neighbours.contains(f)) {
                continue;
            }
            let Some(flap) = self.folded_wall(fold, a, b, uses, &sides) else { continue };
            if flap.neighbours.iter().any(|f| gone.contains(f)) || flap.ends.iter().flatten().any(|v| joined.contains(v)) {
                continue;
            }
            neighbours.extend(flap.neighbours);
            joined.extend(flap.ends.into_iter().flatten());
            gone.extend([a.0, b.0]);
            for [keep, drop] in flap.ends {
                if keep != drop {
                    merged.insert(drop, keep);
                }
            }
            excursions.extend(flap.excursions);
            pairs.push(flap.base);
            for fi in [a.0, b.0] {
                let face = self.faces.get(fi).ok_or("face reference")?;
                notes.push(format!("face #{} not imported: one side of a zero-thickness flap", face.origin));
            }
        }
        if gone.is_empty() {
            return Ok(false);
        }
        let before = self.faces.len();
        self.join_edges(&merged, &excursions, &pairs);
        self.drop_faces(&gone, shells)?;
        Ok(self.faces.len() < before)
    }

    fn folded_wall(&self, fold: u32, a: EdgePosition, b: EdgePosition, uses: &EdgePositions, sides: &HashMap<usize, (usize, bool)>) -> Option<Flap> {
        let &(shell, forward) = sides.get(&a.0)?;
        let &(other_shell, other_forward) = sides.get(&b.0)?;
        if shell != other_shell {
            return None;
        }
        let wall = |(fi, _, pos): EdgePosition, forward| {
            let face = self.faces.get(fi)?;
            let [Bound::Edges(es)] = face.loops.as_slice() else { return None };
            if es.len() != 4 {
                return None;
            }
            let (origin, normal) = super::plane_frame(&face.surface)?;
            let mut walk = es.iter().copied().cycle().skip(pos);
            let fold = walk.next()?;
            let mut rim = [walk.next()?, walk.next()?, walk.next()?];
            // Both walks start from the fold's end and return to its start.
            if !fold.1 {
                super::reverse(&mut rim);
            }
            Some((origin, if forward { normal } else { -normal }, fold.1 == forward, rim))
        };
        let (p, n, along, x) = wall(a, forward)?;
        let (q, m, other_along, y) = wall(b, other_forward)?;
        // Unit normals come from a cross product and normalisation on each
        // side. Allow their rounding and that of the point difference and
        // three-term dot product. Check both planes at the shared corners.
        let round = gamma(16);
        let on_plane = |point: Vec3, origin: Vec3, normal: Vec3| {
            let bound = round * (point.len() + origin.len());
            bound.is_finite() && (point - origin).dot(normal).abs() <= bound.min(self.tol)
        };
        if along == other_along || !((n + m).len() <= round && on_plane(q, p, n)) {
            return None;
        }
        // Require identical stored corners below. Only the evaluation of
        // each straight trim against its own vertices gets a rounding budget.
        let segment = |(e, along): (u32, bool)| {
            let edge = self.edges.get(e as usize)?;
            let super::BCurve::Line { start, end } = edge.curve else { return None };
            let curve = CurveEval::new(&edge.curve).ok()?;
            let (start, end) = (Vec3::from(start).len(), Vec3::from(end).len());
            let mut ends = edge.vertices;
            for (v, t) in ends.into_iter().zip(edge.interval) {
                let vertex = self.vertices.get(v as usize)?;
                let point = Vec3::from(vertex.point);
                // map_line projects onto a unit direction, then evaluates
                // start + t (end - start). Storing end = start + direction
                // contributes its own rounding |t| times. add_edge has already
                // covered the actual gap, so never go past that vertex's ball.
                let bound = round * (start + point.len()) + gamma(1) * t.abs() * end;
                if !(bound.is_finite()
                    && curve.point(t)?.dist(point) <= bound.min(vertex.tolerance)
                    && on_plane(point, p, n)
                    && on_plane(point, q, m))
                {
                    return None;
                }
            }
            if !along {
                ends.reverse();
            }
            Some(ends)
        };
        segment((fold, true))?;
        for (u, v) in x.into_iter().zip(y) {
            for (i, j) in segment(u)?.into_iter().zip(segment(v)?) {
                if self.vertex_point(i)? != self.vertex_point(j)? {
                    return None;
                }
            }
        }
        let [(lo, _), (kept, dx), (hi, _)] = x;
        let [(lo2, _), (gone, dy), (hi2, _)] = y;
        let other = |fi, e| {
            let &[u, v] = uses.get(&e)?.as_slice() else { return None };
            let at = if u.0 == fi { v } else { u };
            (at.0 != a.0 && at.0 != b.0 && sides.get(&at.0)?.0 == shell).then_some(at)
        };
        let cap = |e, f| {
            let (i, l, s) = other(a.0, e)?;
            let (j, k, t) = other(b.0, f)?;
            let Bound::Edges(es) = self.faces.get(i)?.loops.get(l)? else { return None };
            let d = s.abs_diff(t);
            (i == j && l == k && es.len() >= 5 && (d == 1 || d + 1 == es.len())).then_some(i)
        };
        let neighbours = [cap(lo, lo2)?, cap(hi, hi2)?, other(a.0, kept)?.0, other(b.0, gone)?.0];
        if neighbours.into_iter().collect::<HashSet<_>>().len() != 4 {
            return None;
        }
        let [s, t] = segment((kept, dx))?;
        let [u, v] = segment((gone, dy))?;
        Some(Flap { neighbours, excursions: [lo, lo2, hi, hi2], ends: [[s, u], [t, v]], base: Pair { kept, gone, against: dx != dy, apart: 0.0 } })
    }

    /// Leaves out each face that is two coincident edges (module docs), whether or not the read
    /// would refuse it, its two edges made one, and renumbers the rest in `shells`. Returns how
    /// many faces were left out. Run once every edge has its label and form, just before the
    /// pcurves ([`Self::finish_as_given`]).
    ///
    /// A face is a candidate where: one loop of exactly two uses of two different edges between
    /// the same two vertices, both longer than the tolerance; each edge used by one other face,
    /// not the same one for both; no other edge run from a vertex to itself and no other loop
    /// left empty (all [`Self::sliver`]'s); the two proved within the tolerance of each other
    /// ([`Self::edges_together`]) and, piece by piece in order, running alongside each other
    /// ([`Self::edges_alongside`]: two halves of one small circle lie within the tolerance of each
    /// other as sets, and are no sliver); and the face on a plane, a cylinder or a cone, where its
    /// loop bounds only what lies between its edges, never the rest of a closed surface round
    /// them (a sphere's or a torus's outside, which [`Self::complete_outsides`] reads).
    ///
    /// The collapse is then decided on the read's own construction, before it is made, not by
    /// reading the body twice: for each of the two edges as the one kept, the collapse is made on
    /// a copy, and the copy's pcurves are made with [`Self::face_pcurves`], the read's own step
    /// (each edge's gap to the face's surface measured and covered as the read covers it, then
    /// its pcurves made), face by face in the read's order up to the last face that uses the
    /// edge kept. The faces up to there are in the copy exactly what they are in the read after
    /// the collapse, and made in the same order from the same state, so they get the same
    /// pcurves, or the same refusal. Where neither choice makes them all, the face stays as
    /// written and the body reads as it did. Of two that do, the edge kept is the one the read
    /// holds to the smaller tolerance once it has covered its gaps (the one that lies nearer the
    /// faces it bounds), then the earlier edge: the geometry's choice, not the loop's order.
    /// The faces after that one use neither edge; the collapse leaves them as they were, but for
    /// the tolerances of the vertices at the two edges' ends, which only grow (each covers the
    /// edges at it), and a face's pcurves are made within its vertices' tolerances.
    ///
    /// What the record's checks read and the collapse changes, past the pcurves: each edge kept
    /// is used twice, once by each of the two faces across (a manifold edge, as the gone edge
    /// was), and the gone edge by none, so it leaves the record ([`Self::finish_as_given`] walks
    /// the faces for the edges it writes); the two loops that take the kept edge over stay
    /// closed, its ends being the gone edge's (the same two vertices, run the way the gone one
    /// ran there: [`Self::apply`] turns the use where the two run opposite ways); no vertex is
    /// moved, merged or added, and a vertex's tolerance only grows; the face left out goes from
    /// its shell and every face after it is renumbered with the shells ([`Self::drop_faces`]), so
    /// no face, edge or vertex id in a shell or loop names a face, edge or vertex that is gone.
    pub(crate) fn collapse_coincident_pairs(&mut self, shells: &mut [Vec<(u32, bool)>]) -> R<usize> {
        let mut left_out = 0;
        let mut fi = 0;
        let mut tol_log: Option<BaselineTolLog> = None;
        while fi < self.faces.len() {
            if let Some(chosen) = self.coincident_pair(fi, &mut tol_log)? {
                self.apply(&chosen);
                self.drop_faces(&HashSet::from([fi]), shells)?;
                tol_log = None;
                left_out += 1;
                continue;
            }
            fi += 1;
        }
        Ok(left_out)
    }

    /// The collapse of face `fi`, where it is a face of two coincident edges that the read's own
    /// pcurves take collapsed ([`Self::collapse_coincident_pairs`]), with the edge kept chosen.
    fn coincident_pair(&self, fi: usize, tol_log: &mut Option<BaselineTolLog>) -> R<Option<Collapse>> {
        let Some(face) = self.faces.get(fi) else { return Ok(None) };
        let [Bound::Edges(es)] = face.loops.as_slice() else { return Ok(None) };
        if es.len() != 2
            || !matches!(face.surface, BSurface::Plane { .. } | BSurface::PlaneThrough { .. } | BSurface::Cylinder { .. } | BSurface::Cone { .. })
        {
            return Ok(None);
        }
        let Some(c) = self.sliver(fi)? else { return Ok(None) };
        let ([pair], true, true) = (c.pairs.as_slice(), c.short.is_empty(), c.merged.is_empty()) else { return Ok(None) };
        if !self.edges_alongside(pair.kept, pair.gone, pair.against, self.tol)? {
            return Ok(None);
        }
        // Build the baseline tolerance log once on demand so `read_takes` can replay only the
        // faces affected by the collapse while preserving exact earlier-face tolerance writes.
        let log = match tol_log {
            Some(log) => log,
            None => tol_log.insert(BaselineTolLog::build(self)?),
        };
        // Each edge as the one kept, on a copy: the tolerance the read holds it to, where the
        // read's pcurves take the collapse.
        let mut best: Option<(f64, u32, Collapse)> = None;
        for (kept, gone) in [(pair.kept, pair.gone), (pair.gone, pair.kept)] {
            let mut choice = c.clone();
            if let Some(p) = choice.pairs.first_mut() {
                (p.kept, p.gone) = (kept, gone);
            }
            let Some(tolerance) = self.read_takes(fi, &choice, log)? else { continue };
            if best.as_ref().is_none_or(|(t, k, _)| (tolerance, kept) < (*t, *k)) {
                best = Some((tolerance, kept, choice));
            }
        }
        Ok(best.map(|(_, _, chosen)| chosen))
    }

    /// Whether the read's pcurves take face `fi` collapsed as `c` says, and if so the tolerance
    /// the read then holds the edge kept to: the collapse made on a copy, and the copy's faces'
    /// pcurves made by the read's own step ([`Self::face_pcurves`]) in the read's order, up to
    /// the last face that uses the edge kept. `None` where any of them is refused.
    fn read_takes(&self, fi: usize, c: &Collapse, log: &BaselineTolLog) -> R<Option<f64>> {
        let Some(kept) = c.pairs.first().map(|p| p.kept) else { return Ok(None) };
        let mut copy = self.clone();
        copy.apply(c);
        copy.drop_faces(&HashSet::from([fi]), &mut [])?;
        let uses_kept = |f: &super::FaceB| f.loops.iter().any(|l| matches!(l, Bound::Edges(es) if es.iter().any(|u| u.0 == kept)));
        let Some(last) = copy.faces.iter().rposition(uses_kept) else { return Ok(None) };
        let kept_verts = copy.edges.get(kept as usize).map(|e| e.vertices);
        // Any face in `0..=last` that uses `kept` or touches its endpoints is replayed directly
        // on `copy`; every other face in `0..=last` is unaffected by collapsing `fi`, so we apply
        // its recorded vertex/edge tolerance writes from `log` in exact original face order.
        let mut replay_mask = vec![false; last + 1];
        for (idx, slot) in replay_mask.iter_mut().enumerate() {
            *slot = copy.faces.get(idx).is_some_and(|f| {
                f.loops.iter().any(|l| match l {
                    Bound::Edges(es) => es.iter().any(|&(e, _)| {
                        e == kept
                            || kept_verts.is_some_and(|[va, vb]| {
                                copy.edges
                                    .get(e as usize)
                                    .is_some_and(|ed| ed.vertices[0] == va || ed.vertices[0] == vb || ed.vertices[1] == va || ed.vertices[1] == vb)
                            })
                    }),
                    Bound::Vertex(v) => kept_verts.is_some_and(|[va, vb]| *v == va || *v == vb),
                })
            });
        }
        // Map `copy`'s face index back to `self`'s face index (dropping `fi` shifted `>= fi` down by 1).
        for (copy_idx, &must_replay) in replay_mask.iter().enumerate() {
            if must_replay {
                if copy.face_pcurves(copy_idx).is_err() {
                    return Ok(None);
                }
            } else {
                let orig_idx = if copy_idx >= fi { copy_idx + 1 } else { copy_idx };
                if log.failed.contains(&orig_idx) {
                    return Ok(None);
                }
                if let Some((v_raises, e_raises)) = log.raises.get(orig_idx) {
                    for &(v, tol) in v_raises {
                        if let Some(vert) = copy.vertices.get_mut(v as usize) {
                            vert.tolerance = vert.tolerance.max(tol);
                        }
                    }
                    for &(e, tol) in e_raises {
                        if let Some(edge) = copy.edges.get_mut(e as usize) {
                            edge.tolerance = edge.tolerance.max(tol);
                        }
                    }
                }
            }
        }
        Ok(copy.edges.get(kept as usize).map(|e| e.tolerance))
    }

    /// Whether edges `a` and `b`, between the same two vertices (`b` running from `a`'s end
    /// where `against`), run alongside each other within `tol`: not only does each lie within
    /// `tol` of the other as a set (two halves of one small circle do), but the two are matched
    /// in order. `a` is cut into [`ORDER_PIECES`] equal pieces of its parameter; each cut's
    /// nearest point on `b` (the kernel's drop of the cut onto `b`, [`kernel::CurveNearest`])
    /// must lie within `tol` of it, strictly inside `b`, and strictly
    /// further along `b` than the cut before's, and each piece of `a` must be proved within `tol`
    /// of the piece of `b` between its ends' nearest points, both ways ([`kernel::curves_within`],
    /// the kernel's enclosure). A piece whose proof fails is halved, at most
    /// [`ORDER_HALVINGS`] times, its middle matched the same way; any piece out of order or
    /// still not proved keeps the face. The nearest points only choose the matching; what
    /// decides is the order of the matched points and the proofs of the pieces between them.
    pub(crate) fn edges_alongside(&self, a: u32, b: u32, against: bool, tol: f64) -> R<bool> {
        let (ea, eb) = (self.edges.get(a as usize).ok_or("edge reference")?, self.edges.get(b as usize).ok_or("edge reference")?);
        let Ok(ca) = CurveEval::new(&ea.curve) else { return Ok(false) };
        let ([a0, a1], [b0, b1]) = (ea.interval, eb.interval);
        if !(a0 < a1 && b0 < b1) {
            return Ok(false);
        }
        let Some(nb) = kernel::CurveNearest::new(&eb.curve, eb.interval) else { return Ok(false) };
        // Where along `b` (0 at the vertex `a` starts at, 1 at its end) parameter `s` is.
        let along = |s: f64| if against { (b1 - s) / (b1 - b0) } else { (s - b0) / (b1 - b0) };
        let at = |u: f64| if against { b1 - u * (b1 - b0) } else { b0 + u * (b1 - b0) };
        let ta = |k: f64| a0 + (a1 - a0) * k;
        // The cut at `k` (of `a`'s parameter, 0 to 1) matched to `b`: where along `b`, where
        // its nearest point lies within `tol` of it, strictly inside `b`.
        let matched = |k: f64| -> Option<f64> {
            let p = ca.point(ta(k))?;
            let (s, d) = nb.nearest(p, tol)?;
            let u = along(s);
            (d <= tol && 0.0 < u && u < 1.0).then_some(u)
        };
        let mut cuts: Vec<(f64, f64)> = vec![(0.0, 0.0)];
        for i in 1..ORDER_PIECES {
            let k = i as f64 / ORDER_PIECES as f64;
            let Some(u) = matched(k) else { return Ok(false) };
            cuts.push((k, u));
        }
        cuts.push((1.0, 1.0));
        if !cuts.windows(2).all(|w| matches!(w, [(_, u), (_, v)] if u < v)) {
            return Ok(false);
        }
        // Each piece, `a` from k to l matched to `b` from u to v, proved or halved.
        let mut pieces: Vec<(f64, f64, f64, f64, u32)> = cuts
            .windows(2)
            .filter_map(|w| match w {
                [(k, u), (l, v)] => Some((*k, *u, *l, *v, 0)),
                _ => None,
            })
            .collect();
        while let Some((k, u, l, v, halvings)) = pieces.pop() {
            let (s, t) = (at(u), at(v));
            let on_b = [s.min(t), s.max(t)];
            if matches!(kernel::curves_within(&ea.curve, [ta(k), ta(l)], &eb.curve, on_b, tol), Ok(Some(true))) {
                continue;
            }
            if halvings >= ORDER_HALVINGS {
                return Ok(false);
            }
            let m = 0.5 * (k + l);
            match matched(m) {
                Some(w) if u < w && w < v => {
                    pieces.push((k, u, m, w, halvings + 1));
                    pieces.push((m, w, l, v, halvings + 1));
                }
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    /// How face `fi` collapses, where it is a sliver: one loop of edges, the long ones in pairs
    /// (usually the one pair), each edge used by one other face (not the same one for the two of
    /// a pair), the two of a pair lying within the tolerance of each other, and the rest no
    /// longer than the tolerance, their vertices made one leaving each pair between the same
    /// two vertices; or a loop of edges no longer than the tolerance alone (a dot), their
    /// vertices within the tolerance of each other; and where that leaves every other loop with
    /// an edge and no other edge running from a vertex to itself.
    fn sliver(&self, fi: usize) -> R<Option<Collapse>> {
        let Some(face) = self.faces.get(fi) else { return Ok(None) };
        let [Bound::Edges(es)] = face.loops.as_slice() else { return Ok(None) };
        if es.len() < 2 {
            return Ok(None);
        }
        let tol = self.tol;
        let mut short = Vec::new();
        let mut long = Vec::new();
        for &(e, forward) in es {
            if self.edge_length_within(e, tol)? {
                short.push(e);
            } else {
                long.push((e, forward));
            }
        }
        // The short edges' vertices, one class each.
        let mut parent: HashMap<u32, u32> = HashMap::new();
        for &e in &short {
            let [p, q] = self.edges.get(e as usize).ok_or("edge reference")?.vertices;
            let (rp, rq) = (root(&parent, p), root(&parent, q));
            if rp != rq {
                let (lo, hi) = (rp.min(rq), rp.max(rq));
                parent.insert(hi, lo);
                parent.entry(lo).or_insert(lo);
            }
        }
        let merged: HashMap<u32, u32> = parent.keys().map(|&v| (v, root(&parent, v))).filter(|(v, r)| v != r).collect();
        let class = |v: u32| merged.get(&v).copied().unwrap_or(v);
        // The long edges run in pairs between the same two vertices, once those are made one,
        // and not round to where they start: two edges to each pair of vertices, no more.
        let mut ends: Vec<([u32; 2], u32)> = Vec::new();
        for &(e, _) in &long {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            let (p, q) = (class(edge.vertices[0]), class(edge.vertices[1]));
            if p == q {
                return Ok(None);
            }
            ends.push(([p.min(q), p.max(q)], e));
        }
        ends.sort_unstable();
        let mut matched: Vec<(u32, u32)> = Vec::new();
        let mut at = 0;
        while at < ends.len() {
            match (ends.get(at), ends.get(at + 1), ends.get(at + 2)) {
                (Some((ka, a)), Some((kb, b)), after) if ka == kb && a != b && after.is_none_or(|(kc, _)| kc != ka) => {
                    // The two of a pair run opposite ways round the loop: from different vertices.
                    let from = |e: u32| {
                        let (_, forward) = long.iter().find(|(x, _)| *x == e)?;
                        let edge = self.edges.get(e as usize)?;
                        Some(class(if *forward { edge.vertices[0] } else { edge.vertices[1] }))
                    };
                    match (from(*a), from(*b)) {
                        (Some(x), Some(y)) if x != y => {}
                        _ => return Ok(None),
                    }
                    // The one the loop meets first is the one kept.
                    let first = |e: u32| long.iter().position(|(x, _)| *x == e);
                    matched.push(if first(*a) <= first(*b) { (*a, *b) } else { (*b, *a) });
                    at += 2;
                }
                _ => return Ok(None),
            }
        }
        // A face of short edges alone is a dot: its vertices lie within the tolerance of the one
        // each is made one with, and some are (a closed short edge has nothing to merge).
        if matched.is_empty() {
            if merged.is_empty() {
                return Ok(None);
            }
            for (&v, &r) in &merged {
                let (Some(x), Some(y)) = (self.vertices.get(v as usize), self.vertices.get(r as usize)) else { return Ok(None) };
                if Vec3::from(x.point).dist(Vec3::from(y.point)) > tol {
                    return Ok(None);
                }
            }
        }
        // Each long edge bounds one other face (and the face's edges, no other: each is used
        // twice) ...
        let mut uses: HashMap<u32, usize> = HashMap::new();
        for f in &self.faces {
            for l in &f.loops {
                if let Bound::Edges(es) = l {
                    for (e, _) in es {
                        *uses.entry(*e).or_default() += 1;
                    }
                }
            }
        }
        // ... and not the same one for the two of a pair, which would then run along one edge
        // twice.
        let bounding = |e: u32| {
            self.faces
                .iter()
                .enumerate()
                .position(|(gi, g)| gi != fi && g.loops.iter().any(|l| matches!(l, Bound::Edges(es) if es.iter().any(|u| u.0 == e))))
        };
        for &(a, b) in &matched {
            if uses.get(&a) != Some(&2) || uses.get(&b) != Some(&2) || bounding(a) == bounding(b) {
                return Ok(None);
            }
        }
        // A dot's edges each join it to one other face, none more: the shell is manifold there.
        if matched.is_empty() && short.iter().any(|e| uses.get(e) != Some(&2)) {
            return Ok(None);
        }
        // No other edge is made to run from a vertex to itself, and no other loop is left
        // without an edge.
        let short_set: HashSet<u32> = short.iter().copied().collect();
        for (e, x) in self.edges.iter().enumerate() {
            let e = index(e)?;
            if !short_set.contains(&e) && x.vertices[0] != x.vertices[1] && class(x.vertices[0]) == class(x.vertices[1]) && uses.contains_key(&e) {
                return Ok(None);
            }
        }
        for (gi, g) in self.faces.iter().enumerate() {
            if gi == fi {
                continue;
            }
            for l in &g.loops {
                if let Bound::Edges(es) = l
                    && es.iter().all(|(e, _)| short_set.contains(e))
                {
                    return Ok(None);
                }
            }
        }
        // The two long edges of a pair lie within the tolerance of each other, both ways: the
        // kernel encloses every point of each over its whole span. Where it cannot prove that,
        // the face is kept.
        let mut pairs = Vec::new();
        for &(a, b) in &matched {
            let Some(apart) = self.edges_together(a, b, tol)? else { return Ok(None) };
            let (ea, eb) = (self.edges.get(a as usize).ok_or("edge reference")?, self.edges.get(b as usize).ok_or("edge reference")?);
            let against = class(ea.vertices[0]) != class(eb.vertices[0]);
            pairs.push(Pair { kept: a, gone: b, against, apart });
        }
        Ok(Some(Collapse { face: fi, short, merged, wide: pairs.len() != 1, pairs }))
    }

    /// Whether edge `e` is no longer than `tol`: its ends' gap, and a certified upper bound on
    /// its length over its whole span ([`kernel::curve_length_at_most`], never a sampled path),
    /// settled rather than narrowed to `tol`, and within [`SHORT_EDGE_PIECES`] pieces: an edge
    /// far longer than the tolerance is proved more instead of being halved towards a width it
    /// can never reach, and a degenerate one is not proved short rather than halved to the cap.
    pub(crate) fn edge_length_within(&self, e: u32, tol: f64) -> R<bool> {
        let edge = self.edges.get(e as usize).ok_or("edge reference")?;
        let [p, q] = edge.vertices;
        let (vp, vq) = (self.vertices.get(p as usize).ok_or("vertex reference")?, self.vertices.get(q as usize).ok_or("vertex reference")?);
        if Vec3::from(vp.point).dist(Vec3::from(vq.point)) > tol {
            return Ok(false);
        }
        // An edge the kernel cannot settle is not proved short, and the face is kept.
        Ok(kernel::curve_length_at_most(&edge.curve, edge.interval, tol, SHORT_EDGE_PIECES)?.unwrap_or(false))
    }

    /// Whether the two long edges lie within `tol` of each other, both ways, and so how far
    /// apart they are at most: the kernel's whole-span enclosure ([`kernel::curves_within`]),
    /// never samples. `None` where it cannot prove that, and the face is not collapsed.
    pub(crate) fn edges_together(&self, a: u32, b: u32, tol: f64) -> R<Option<f64>> {
        let (x, y) = (self.edges.get(a as usize).ok_or("edge reference")?, self.edges.get(b as usize).ok_or("edge reference")?);
        Ok(match kernel::curves_within(&x.curve, x.interval, &y.curve, y.interval, tol)? {
            Some(true) => Some(tol),
            _ => None,
        })
    }

    /// Collapse a sliver ([`Self::sliver`]): its vertices made one, its short edges left out of
    /// every loop, its long edges made one, and its loop left empty (the face is taken out by
    /// the caller).
    fn apply(&mut self, c: &Collapse) {
        self.join_edges(&c.merged, &c.short, &c.pairs);
        if let Some(face) = self.faces.get_mut(c.face) {
            face.loops.clear();
        }
    }

    /// Remove excursions and identify paired edges and vertices throughout the assembly.
    fn join_edges(&mut self, merged: &HashMap<u32, u32>, short: &[u32], pairs: &[Pair]) {
        // Each merged vertex's tolerance covers its representative's, and how far apart they lie.
        for (&v, &r) in merged {
            let (Some(x), Some(y)) = (self.vertices.get(v as usize), self.vertices.get(r as usize)) else { continue };
            let apart = Vec3::from(x.point).dist(Vec3::from(y.point));
            // The room over the gap stops at the largest tolerance a vertex may have.
            let reach = (x.tolerance + apart).min(super::MAX_TOLERANCE.max(apart));
            if let Some(y) = self.vertices.get_mut(r as usize) {
                y.tolerance = y.tolerance.max(reach);
            }
        }
        let class = |v: u32| merged.get(&v).copied().unwrap_or(v);
        for edge in &mut self.edges {
            edge.vertices = [class(edge.vertices[0]), class(edge.vertices[1])];
        }
        let short: HashSet<u32> = short.iter().copied().collect();
        // Each edge made one: the edge it becomes, and whether it runs against it.
        let made_one: HashMap<u32, (u32, bool)> = pairs.iter().map(|p| (p.gone, (p.kept, p.against))).collect();
        for face in &mut self.faces {
            for l in &mut face.loops {
                match l {
                    Bound::Edges(es) => {
                        es.retain(|(e, _)| !short.contains(e));
                        for u in es.iter_mut() {
                            if let Some(&(kept, against)) = made_one.get(&u.0) {
                                *u = (kept, u.1 != against);
                            }
                        }
                    }
                    Bound::Vertex(v) => *v = class(*v),
                }
            }
        }
        for p in pairs {
            let gone_tolerance = self.edges.get(p.gone as usize).map_or(0.0, |e| e.tolerance);
            if let Some(kept) = self.edges.get_mut(p.kept as usize) {
                kept.tolerance = kept.tolerance.max(gone_tolerance).max(p.apart);
            }
        }
    }
}

/// Per-face vertex/edge tolerance raises recorded by running `face_pcurves` once on an unmodified
/// copy of the assembly, so `read_takes` can replay only faces touching the collapsed pair while
/// preserving exact earlier-face tolerance writes in face order.
struct BaselineTolLog {
    raises: Vec<(Vec<(u32, f64)>, Vec<(u32, f64)>)>,
    failed: HashSet<usize>,
}

impl BaselineTolLog {
    fn build(asm: &Assembly<'_>) -> R<Self> {
        let mut copy = asm.clone();
        let mut raises = Vec::new();
        let mut failed = HashSet::new();
        for fi in 0..copy.faces.len() {
            super::go_on()?;
            let mut touched_edges = Vec::new();
            let mut touched_verts = Vec::new();
            if let Some(f) = copy.faces.get(fi) {
                for l in &f.loops {
                    match l {
                        Bound::Edges(es) => {
                            for &(e, _) in es {
                                if !touched_edges.contains(&e) {
                                    touched_edges.push(e);
                                    if let Some(ed) = copy.edges.get(e as usize) {
                                        for v in ed.vertices {
                                            if !touched_verts.contains(&v) {
                                                touched_verts.push(v);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        Bound::Vertex(v) => {
                            if !touched_verts.contains(v) {
                                touched_verts.push(*v);
                            }
                        }
                    }
                }
            }
            let prev_v: Vec<(u32, f64)> = touched_verts.iter().filter_map(|&v| copy.vertices.get(v as usize).map(|x| (v, x.tolerance))).collect();
            let prev_e: Vec<(u32, f64)> = touched_edges.iter().filter_map(|&e| copy.edges.get(e as usize).map(|x| (e, x.tolerance))).collect();
            if copy.face_pcurves(fi).is_err() {
                failed.insert(fi);
                raises.push((Vec::new(), Vec::new()));
                continue;
            }
            let mut v_raises = Vec::new();
            for (v, before) in prev_v {
                if let Some(after) = copy.vertices.get(v as usize).map(|x| x.tolerance)
                    && after > before
                {
                    v_raises.push((v, after));
                }
            }
            let mut e_raises = Vec::new();
            for (e, before) in prev_e {
                if let Some(after) = copy.edges.get(e as usize).map(|x| x.tolerance)
                    && after > before
                {
                    e_raises.push((e, after));
                }
            }
            raises.push((v_raises, e_raises));
        }
        Ok(Self { raises, failed })
    }
}

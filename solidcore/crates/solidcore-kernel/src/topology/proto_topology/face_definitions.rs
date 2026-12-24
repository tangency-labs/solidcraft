//! Not upstream (tangency-labs/solidcraft#35333): the definitions a face split can move.
//!
//! `SmProtoTopologyManager::UpdateFaces` runs after every imprinted edge that splits a face
//! and locates every definition of the Boolean on both children. A plate cut by n separate
//! holes has its face split n times, so it located n - 1 other holes' definitions n times
//! over, each to find that it stays where it is.
//!
//! A definition stays on the old child without any classification when its UV point is in
//! the old child's domain and not in the new one's (`classify_param_on_faces`). Those are
//! the definitions left out here: each face's definitions are kept in search trees over
//! their UV points, and a split asks for the ones in the new child's domain or outside the
//! old one's. The caller still locates and decides each of those as it did.
//!
//! A UV point here only says which definitions to leave out, so it must never be out of
//! date. A definition changes only through [`ProtoTopologyManager::vertex_def_mut`],
//! [`ProtoTopologyManager::edge_def_mut`] and the two like them that leave the manager's own
//! index alone (`vd_meta_mut`, `ed_meta_mut`). All four note it, and listing a proto vertex or edge
//! made before notes the definitions it holds; a noted definition is located again
//! before the next split asks. An older entry it leaves behind can only make a split look at
//! it once more. A definition that cannot be located is given to every split of its face.
use std::collections::{BTreeMap, BTreeSet};

use super::p1::{EdgeDefId, EdgeDefinition, ProtoTopologyManager, VertexDefId, VertexDefinition};
use super::p2::ProtoBrep;
use crate::error::{EntityRef, Result};
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::intersect::point_class::{ClassObject, PointClassType};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, EFF_ZERO};
use crate::topology::brep::validation::spatial::SpatialIndex;

/// A vertex or an edge definition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Definition {
    /// A vertex definition.
    Vertex(VertexDefId),
    /// An edge definition.
    Edge(EdgeDefId),
}

/// Definitions located together, and the search tree over their UV points.
struct Located {
    /// Each definition and its UV point (`None`: it could not be located).
    points: Vec<(Definition, Option<Point2>)>,
    index: SpatialIndex,
}

impl Located {
    fn new(points: Vec<(Definition, Option<Point2>)>) -> Self {
        // (u, v, u): the tree splits the three axes in turn, and a constant third one would
        // split nothing. Only the first two are asked for.
        let index = SpatialIndex::new(
            points
                .iter()
                .map(|(_, uv)| uv.map(|p| Extent3d::from_point(Point3::new(p.x, p.y, p.x)))),
        );
        Self { points, index }
    }
}

/// The definitions on one face of one B-rep.
#[derive(Default)]
struct OnFace {
    /// Not located yet.
    pending: Vec<Definition>,
    /// Located, in batches whose sizes at least halve from one to the next: a definition is
    /// put in a new tree a logarithmic number of times, and a split asks as many trees.
    batches: Vec<Located>,
}

/// The definitions of a manager by the face they lie on. Empty, and noting nothing, until
/// the first face is split.
#[derive(Default)]
pub(super) struct FaceDefinitions {
    started: bool,
    /// Definitions made or changed since the last split.
    noted: Vec<Definition>,
    /// By B-rep (1 or 2) and face index.
    faces: BTreeMap<(i32, u32), OnFace>,
}

impl core::fmt::Debug for FaceDefinitions {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FaceDefinitions")
            .field("faces", &self.faces.len())
            .field("noted", &self.noted.len())
            .finish_non_exhaustive()
    }
}

/// A copied manager sorts its definitions again at its next split.
impl Clone for FaceDefinitions {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// What is kept here follows from the definitions, which a manager compares itself.
impl PartialEq for FaceDefinitions {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl FaceDefinitions {
    /// Notes that `definition` was made or may have changed.
    pub(super) fn note(&mut self, definition: Definition) {
        if self.started && self.noted.last() != Some(&definition) {
            self.noted.push(definition);
        }
    }
}

/// Whether a split into children with the UV domains `old` and `new` can move a definition
/// whose UV point lies in `b`: not when all of `b` is in `old` and none of it in `new`, by
/// the comparisons of [`Extent2d::contains_point`].
fn may_move(b: &Extent3d, old: &Extent2d, new: &Extent2d) -> bool {
    let (low, high) = (
        Point2::new(b.min_at(0), b.min_at(1)),
        Point2::new(b.max_at(0), b.max_at(1)),
    );
    let in_old = old.contains_point(low, EFF_ZERO) && old.contains_point(high, EFF_ZERO);
    let (new_low, new_high) = (new.min(), new.max());
    let off_new = high.x + EFF_ZERO < new_low.x
        || low.x - EFF_ZERO > new_high.x
        || high.y + EFF_ZERO < new_low.y
        || low.y - EFF_ZERO > new_high.y;
    !(in_old && off_new)
}

impl<O: ClassObject> ProtoTopologyManager<O> {
    /// The listed vertex and edge definitions that a split of the face `old_face` of B-rep
    /// `which` into itself (`old_domain`) and a new face (`new_domain`) can move (module
    /// docs). Definitions on other faces may be among them. All of the listed ones when the
    /// handle names no face of a B-rep.
    ///
    /// # Errors
    ///
    /// [`crate::error::SolidError::InvalidInput`] for a deleted listed proto vertex or edge.
    pub(super) fn definitions_a_split_can_move(
        &mut self,
        k: &Kernel,
        brep: &impl ProtoBrep<O>,
        which: i32,
        old_face: O,
        old_domain: &Extent2d,
        new_domain: &Extent2d,
    ) -> Result<(Vec<VertexDefId>, Vec<EdgeDefId>)> {
        let Some(key) = face_key(brep, which, old_face) else {
            return Ok((self.all_vertex_definitions()?, self.all_edge_definitions()?));
        };
        self.sort_noted_definitions(brep)?;

        // (taken out while its definitions are located)
        let mut on_face = self.face_definitions.faces.remove(&key).unwrap_or_default();
        if !on_face.pending.is_empty() {
            let pending: BTreeSet<Definition> =
                std::mem::take(&mut on_face.pending).into_iter().collect();
            let points = pending
                .into_iter()
                .filter(|&d| self.definition_face(d, which) == Some(old_face))
                .map(|d| (d, self.locate_definition(k, brep, which, old_face, d)))
                .collect();
            on_face.batches.push(Located::new(points));
        }
        while let Some(newer) = on_face.batches.pop() {
            match on_face.batches.pop() {
                Some(older) if older.points.len() < newer.points.len().saturating_mul(2) => {
                    // a definition in both was located last in the newer one
                    let points: BTreeMap<Definition, Option<Point2>> = older
                        .points
                        .into_iter()
                        .chain(newer.points)
                        .filter(|&(d, _)| self.definition_face(d, which) == Some(old_face))
                        .collect();
                    on_face
                        .batches
                        .push(Located::new(points.into_iter().collect()));
                }
                older => {
                    on_face.batches.extend(older);
                    on_face.batches.push(newer);
                    break;
                }
            }
        }

        let mut found = BTreeSet::new();
        for batch in &on_face.batches {
            let hits = batch.index.select(|b| may_move(b, old_domain, new_domain));
            found.extend(
                hits.into_iter()
                    .filter_map(|i| batch.points.get(i).map(|&(d, _)| d)),
            );
        }
        self.face_definitions.faces.insert(key, on_face);

        let (mut vds, mut eds) = (Vec::new(), Vec::new());
        for d in found {
            if !self.is_listed_definition(d) {
                continue;
            }
            match d {
                Definition::Vertex(vd) => vds.push(vd),
                Definition::Edge(ed) => eds.push(ed),
            }
        }
        #[cfg(test)]
        self.assert_the_rest_stays(
            k,
            brep,
            which,
            old_face,
            [old_domain, new_domain],
            &vds,
            &eds,
        );
        Ok((vds, eds))
    }

    /// Puts each noted definition (at the first split, each listed one) with those to be
    /// located on the faces it is on now.
    fn sort_noted_definitions(&mut self, brep: &impl ProtoBrep<O>) -> Result<()> {
        if !self.face_definitions.started {
            let vds = self.all_vertex_definitions()?;
            let eds = self.all_edge_definitions()?;
            self.face_definitions.started = true;
            self.face_definitions.noted = vds
                .into_iter()
                .map(Definition::Vertex)
                .chain(eds.into_iter().map(Definition::Edge))
                .collect();
        }
        for d in std::mem::take(&mut self.face_definitions.noted) {
            for which in [1, 2] {
                let key = self
                    .definition_face(d, which)
                    .and_then(|face| face_key(brep, which, face));
                if let Some(key) = key {
                    self.face_definitions
                        .faces
                        .entry(key)
                        .or_default()
                        .pending
                        .push(d);
                }
            }
        }
        Ok(())
    }

    /// The face of B-rep `which` the definition `d` lies on, if it lies on a face.
    fn definition_face(&self, d: Definition, which: i32) -> Option<O> {
        let (kind, face) = match d {
            Definition::Vertex(vd) => {
                let v = self.vertex_def(vd)?;
                (v.src_topo_type(which), v.src_topo(which))
            }
            Definition::Edge(ed) => {
                let e = self.edge_def(ed)?;
                (e.src_topo_type(which), e.src_topo(which))
            }
        };
        face.filter(|_| kind == PointClassType::Face)
    }

    /// The UV point `update_faces` classifies for `d`, or `None` where it finds none or fails.
    fn locate_definition(
        &self,
        k: &Kernel,
        brep: &impl ProtoBrep<O>,
        which: i32,
        face: O,
        d: Definition,
    ) -> Option<Point2> {
        match d {
            Definition::Vertex(vd) => self.vertex_def(vd).map(|v| v.brep_uv_param(which)),
            Definition::Edge(ed) => self
                .edge_def_face_uv(k, brep, which, face, ed)
                .ok()
                .flatten(),
        }
    }

    /// Whether the definition's proto vertex or edge holds it.
    fn is_listed_definition(&self, d: Definition) -> bool {
        match d {
            Definition::Vertex(vd) => self
                .vertex_def(vd)
                .and_then(VertexDefinition::proto_vertex)
                .and_then(|pv| self.proto_vertex(pv))
                .is_some_and(|pv| pv.vertex_definitions().contains(&vd)),
            Definition::Edge(ed) => self
                .edge_def(ed)
                .and_then(EdgeDefinition::proto_edge)
                .and_then(|pe| self.proto_edge(pe))
                .is_some_and(|pe| pe.edge_definitions().contains(&ed)),
        }
    }

    /// Every listed definition on the face that was left out is one the split does not move,
    /// located afresh.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn assert_the_rest_stays(
        &self,
        k: &Kernel,
        brep: &impl ProtoBrep<O>,
        which: i32,
        old_face: O,
        [old_domain, new_domain]: [&Extent2d; 2],
        vds: &[VertexDefId],
        eds: &[EdgeDefId],
    ) {
        let all_vds = self.all_vertex_definitions().unwrap_or_default();
        let all_eds = self.all_edge_definitions().unwrap_or_default();
        assert!(vds.iter().all(|vd| all_vds.contains(vd)));
        assert!(eds.iter().all(|ed| all_eds.contains(ed)));
        let left_out = all_vds
            .into_iter()
            .filter(|vd| !vds.contains(vd))
            .map(Definition::Vertex)
            .chain(
                all_eds
                    .into_iter()
                    .filter(|ed| !eds.contains(ed))
                    .map(Definition::Edge),
            );
        for d in left_out.filter(|&d| self.definition_face(d, which) == Some(old_face)) {
            let uv = self.locate_definition(k, brep, which, old_face, d);
            assert!(
                uv.is_some_and(|p| old_domain.contains_point(p, EFF_ZERO)
                    && !new_domain.contains_point(p, EFF_ZERO)),
                "{d:?} at {uv:?} was left out of a split it can move in"
            );
        }
    }
}

/// The face `face` of B-rep `which` as a key, when the handle names one.
fn face_key<O: ClassObject>(brep: &impl ProtoBrep<O>, which: i32, face: O) -> Option<(i32, u32)> {
    match brep.topology_entity(face) {
        Some((_, EntityRef::Face(f))) => Some((which, f.index())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `may_move` over a box is false only when it is false at every point of the box, and at
    /// one point it is the domain test `classify_param_on_faces` answers "stays" by.
    #[test]
    fn a_box_is_left_out_only_when_each_of_its_points_stays() {
        let domain = |a: [f64; 2], b: [f64; 2]| {
            let mut d = Extent2d::from_point(Point2::new(a[0], a[1]));
            d = d.union(&Extent2d::from_point(Point2::new(b[0], b[1])));
            d
        };
        let old = domain([0.0, 0.0], [10.0, 10.0]);
        let new = domain([4.0, 4.0], [5.0, 5.0]);
        let at = [
            -1.0,
            -EFF_ZERO,
            0.0,
            3.0,
            4.0 - 2.0 * EFF_ZERO,
            4.0,
            4.5,
            5.0,
            5.0 + 2.0 * EFF_ZERO,
            7.0,
            10.0,
            11.0,
        ];
        let point = |x: f64, y: f64| Extent3d::from_point(Point3::new(x, y, x));
        let stays = |x: f64, y: f64| {
            let p = Point2::new(x, y);
            old.contains_point(p, EFF_ZERO) && !new.contains_point(p, EFF_ZERO)
        };
        let mut left_out = 0;
        for &x in &at {
            for &y in &at {
                assert_eq!(!may_move(&point(x, y), &old, &new), stays(x, y), "{x} {y}");
                for (&x2, &y2) in at.iter().flat_map(|a| at.iter().map(move |b| (a, b))) {
                    if may_move(&point(x, y).union(&point(x2, y2)), &old, &new) {
                        continue;
                    }
                    left_out += 1;
                    let inside = |v: f64, a: f64, b: f64| a.min(b) <= v && v <= a.max(b);
                    for (&u, &v) in at.iter().flat_map(|a| at.iter().map(move |b| (a, b))) {
                        if inside(u, x, x2) && inside(v, y, y2) {
                            assert!(stays(u, v), "{u} {v} in {x} {y} to {x2} {y2}");
                        }
                    }
                }
            }
        }
        assert!(left_out > 0);
    }
}

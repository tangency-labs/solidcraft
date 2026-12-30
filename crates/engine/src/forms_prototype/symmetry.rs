//! Mirror selection is resolved through stable controls and logical face identities.
use super::*;
use cad_geom::symmetry::{CircularAxis, MAX_SECTORS, MirrorPlane, SymmetryMap};
use solidcraft_feature_forms::make_symmetric::{self, CircularKeep, MirrorKeep, Report};
use solidcraft_feature_forms::{hierarchy::Hierarchy, symmetry::Symmetry};
use std::collections::{BTreeMap, BTreeSet};

impl Form {
    pub(super) fn validate_logical_symmetry(&self, symmetry: &Symmetry) -> Result<()> {
        validate_layout(&self.logical, self.hierarchy.as_ref(), symmetry)
    }
}
pub(super) fn validate_layout(logical: &Cage, hierarchy: Option<&Hierarchy>, symmetry: &Symmetry) -> Result<()> {
    let faces: BTreeSet<BTreeSet<usize>> = logical.faces.iter().filter(|f| !f.is_empty()).map(|f| f.iter().copied().collect()).collect();
    for face in &faces {
        let mirrored = face
            .iter()
            .map(|&v| symmetry.partners.get(v).copied().ok_or_else(|| error("invalid mirrored logical control")))
            .collect::<Result<BTreeSet<_>>>()?;
        if !faces.contains(&mirrored) {
            return Err(error("the local face layout must have the symmetry too"));
        }
    }
    if let Some(h) = hierarchy {
        for (&id, &level) in &h.controls {
            let partner = symmetry.partners.get(id).ok_or_else(|| error("invalid mirrored control"))?;
            if h.controls.get(partner) != Some(&level) {
                return Err(error("symmetric controls must share their hierarchical level"));
            }
        }
    }
    Ok(())
}
impl Form {
    /// The mirror plane as shown: its point nearest the Form's origin and its unit normal.
    pub fn symmetry_plane(&self) -> Option<(Vec3, Vec3)> {
        let SymmetryMap::Mirror(plane) = self.symmetry.as_ref()?.map().ok()? else { return None };
        Some((self.placement.point(plane.normal() * plane.offset()), self.placement.vector(plane.normal())))
    }
    /// The axis the Form repeats around as shown: its point nearest the Form's origin, its unit
    /// direction and the number of sectors.
    pub fn symmetry_axis(&self) -> Option<(Vec3, Vec3, usize)> {
        let SymmetryMap::Circular(axis) = self.symmetry.as_ref()?.map().ok()? else { return None };
        Some((self.placement.point(axis.point()), self.placement.vector(axis.direction()), axis.sectors()))
    }
    /// One of the Form's own axes through its origin as shown: 0 X, 1 Y, 2 Z.
    pub fn own_axis(&self, axis: usize) -> Result<(Vec3, Vec3)> {
        let local = [Vec3::X, Vec3::Y, Vec3::Z].get(axis).copied().ok_or_else(|| error("axis must be 0, 1 or 2"))?;
        Ok((self.placement.point(Vec3::ZERO), self.placement.vector(local)))
    }
    /// Mirror the Form about a plane given as shown and keep it mirrored.
    pub fn make_symmetric(&mut self, origin: Vec3, normal: Vec3, keep: MirrorKeep, tolerance: f64) -> Result<Report> {
        self.check_symmetry_tool("Make Symmetric", tolerance)?;
        let plane = MirrorPlane::through(self.placement.local_point(origin), self.placement.local_vector(normal))
            .ok_or_else(|| error("the mirror plane needs a finite origin and a normal"))?;
        let made = make_symmetric::mirror(&self.cage, plane, keep, tolerance).map_err(error)?;
        self.install_base(made.cage, Some(made.symmetry), None)?;
        Ok(made.report)
    }
    /// Repeat the Form around an axis given as shown and keep it repeated.
    pub fn make_circular(&mut self, origin: Vec3, direction: Vec3, sectors: usize, keep: CircularKeep, tolerance: f64) -> Result<Report> {
        self.check_symmetry_tool("Make Circular", tolerance)?;
        let axis = CircularAxis::new(self.placement.local_point(origin), self.placement.local_vector(direction), sectors)
            .ok_or_else(|| error(format!("the axis needs a finite origin, a direction and 2 to {MAX_SECTORS} sectors")))?;
        let made = make_symmetric::repeat(&self.cage, axis, keep, tolerance).map_err(error)?;
        self.install_base(made.cage, Some(made.symmetry), None)?;
        Ok(made.report)
    }
    fn check_symmetry_tool(&self, tool: &str, tolerance: f64) -> Result<()> {
        if self.hierarchy.is_some() {
            return Err(error(format!("{tool} works on an unrefined Form; use it before refining")));
        }
        if self.profile.is_some() {
            return Err(error("Form Surface keeps its fixed source boundary"));
        }
        if self.matching.is_some() {
            return Err(error(format!("detach Match before {tool}")));
        }
        if !(0.0..=10.0).contains(&tolerance) {
            return Err(error(format!("{tool} tolerance must be 0..10 mm")));
        }
        Ok(())
    }
    pub fn mirror_face_selection(&self, selected: &[usize]) -> Result<Vec<usize>> {
        let Some(symmetry) = &self.symmetry else { return Ok(selected.to_vec()) };
        symmetry.mirror_face_selection(&self.logical.faces, selected).map_err(error)
    }
    /// Where the Form's symmetry lets `places` be that belong to the controls `ids`, each to
    /// the one at its place in the list: as an edit of those controls would leave them. One
    /// that belongs to a control on the plane or axis goes onto it, and those of partners
    /// become images of each other, meeting at their mean, or following the one at `lead`.
    /// Without symmetry they stay as given.
    pub fn symmetric_places(&self, ids: &[usize], places: &[Vec3], lead: Option<usize>) -> Result<Vec<Vec3>> {
        let Some(symmetry) = &self.symmetry else { return Ok(places.to_vec()) };
        let mut targets: BTreeMap<usize, Vec3> = ids.iter().copied().zip(places.iter().map(|&place| self.placement.local_point(place))).collect();
        if let Some(&lead) = lead.and_then(|lead| ids.get(lead)) {
            for copy in symmetry.orbit(lead).map_err(error)? {
                if copy != lead {
                    targets.remove(&copy);
                }
            }
        }
        symmetry.constrain(&self.cage, &mut targets).map_err(error)?;
        ids.iter()
            .map(|id| targets.get(id).map(|&place| self.placement.point(place)).ok_or_else(|| error("a place has no control of the Form")))
            .collect()
    }
    pub(super) fn refine_symmetric(&mut self, selected: &[usize], counts: [usize; 2]) -> Result<()> {
        let mut h = self.hierarchy.clone().map_or_else(|| Hierarchy::new(self.cage.clone()), Ok).map_err(error)?;
        if selected.is_empty() || selected.len() > 10_000 {
            return Err(error("select logical faces to refine"));
        }
        let mut plan: BTreeMap<usize, [usize; 2]> = selected.iter().map(|&id| (id, counts)).collect();
        if plan.len() != selected.len() {
            return Err(error("select distinct logical faces"));
        }
        if let Some(symmetry) = &self.symmetry {
            let corners = h.leaf_corners().map_err(error)?;
            for &id in selected {
                let copies = self.mirror_face_selection(&[id])?;
                let mut source = corners.get(id).copied().flatten().ok_or_else(|| error("missing source leaf corners"))?;
                for _ in 1..symmetry.order() {
                    for v in &mut source {
                        *v = symmetry.image(*v).map_err(error)?;
                    }
                    let lands = |&&copy: &&usize| corners.get(copy).copied().flatten().is_some_and(|other| source.iter().all(|v| other.contains(v)));
                    let &mirror = copies.iter().find(lands).ok_or_else(|| error("missing mirrored leaf corners"))?;
                    let other = corners.get(mirror).copied().flatten().ok_or_else(|| error("missing mirrored leaf corners"))?;
                    let [a, b, ..] = source;
                    let horizontal = [(other[0], other[1]), (other[2], other[3])].iter().any(|&(x, y)| (x == a && y == b) || (x == b && y == a));
                    let requested = if horizontal { counts } else { [counts[1], counts[0]] };
                    plan.entry(mirror)
                        .and_modify(|n| {
                            n[0] = n[0].max(requested[0]);
                            n[1] = n[1].max(requested[1]);
                        })
                        .or_insert(requested);
                }
            }
        }
        let mut groups: BTreeMap<[usize; 2], Vec<usize>> = BTreeMap::new();
        for (id, counts) in plan {
            groups.entry(counts).or_default().push(id);
        }
        for (counts, ids) in groups {
            h = h.subdivide(&ids, counts).map_err(error)?;
        }
        self.adopt_hierarchy(h, true)
    }
    pub fn hierarchical_creases(&mut self, edges: &[[usize; 2]], vertices: &[usize], sharpness: f64) -> Result<()> {
        if !sharpness.is_finite() || !(0.0..=10.0).contains(&sharpness) || (edges.is_empty() && vertices.is_empty()) {
            return Err(error("select crease elements and sharpness 0..10"));
        }
        let original = self.hierarchy.as_ref().ok_or_else(|| error("missing local topology"))?;
        if self.matching.is_some() {
            return Err(error("detach Match before changing a hierarchical crease"));
        }
        if original.has_trim_wall() {
            return Err(error("remove the derived trim wall before changing a hierarchical crease"));
        }
        let mut h = original.clone();
        let base_edges: BTreeSet<_> = h.base.edges().map_err(error)?.into_iter().collect();
        let (coarse_edges, local_edges): (Vec<_>, Vec<_>) =
            edges.iter().map(|&[a, b]| [a.min(b), a.max(b)]).partition(|edge| base_edges.contains(edge));
        let (coarse_vertices, local_vertices): (Vec<_>, Vec<_>) = vertices.iter().copied().partition(|&v| v < h.base.points.len());
        if !coarse_edges.is_empty() || !coarse_vertices.is_empty() {
            h.base = h.base.with_creases(&coarse_edges, &coarse_vertices, sharpness).map_err(error)?;
        }
        if !local_edges.is_empty() || !local_vertices.is_empty() {
            let layout = original.layout().map_err(error)?;
            let paths: BTreeMap<_, _> = layout.paths.into_iter().collect();
            let active: BTreeSet<_> = layout.faces.into_iter().flatten().collect();
            let mut segments = BTreeSet::new();
            for edge in local_edges {
                let path = paths
                    .get(&edge)
                    .filter(|path| path.len() >= 2 && path.first() == Some(&edge[0]) && path.last() == Some(&edge[1]))
                    .ok_or_else(|| error("select an active logical edge to change its crease"))?;
                for pair in path.windows(2) {
                    segments.insert([pair[0].min(pair[1]), pair[0].max(pair[1])]);
                }
            }
            if local_vertices.iter().any(|v| !active.contains(v)) {
                return Err(error("select an active logical point to change its crease"));
            }
            let cage = h.evaluate().map_err(error)?;
            let edited = cage.with_creases(&segments.into_iter().collect::<Vec<_>>(), &local_vertices, sharpness).map_err(error)?;
            if edited != cage {
                if let Some(symmetry) = &self.symmetry {
                    symmetry.validate_reflection(&edited).map_err(error)?;
                }
                h = h.with_evaluator(&edited).map_err(error)?;
            }
        }
        if h == *original {
            return Ok(());
        }
        self.adopt_hierarchy(h, true)
    }
}

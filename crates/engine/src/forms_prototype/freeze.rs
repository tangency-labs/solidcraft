//! Frozen points keep their place through every shape edit. Moving, turning or scaling the whole
//! Form moves them with it, and so does a support that Match or a Form Surface follows.
//!
//! An edit is compared with the source it replaces, not with where a point was frozen. That is
//! enough: an edit of a base cage copies frozen points unchanged, and the refined solve that holds
//! them leaves only rounding, far below [`MOVED`]. A Match rebound inside an edit solves towards the
//! support, so it does not add up either.
use super::*;
use crate::doc::forms::{editable_control, frozen_closure};
use solidcraft_feature_forms::{hierarchy::Hierarchy, symmetry::Symmetry};
use std::borrow::Cow;

/// Whether two stations of a Form agree within `tolerance` (scx's `scx_forms::curves`, through
/// the kernel's `form_curves`; main's router `form_maths::stations_agree`).
fn stations_agree(a: Vec3, b: Vec3, tolerance: f64) -> bool {
    use solidcraft_kernel::scx_values::point3;
    solidcraft_kernel::form_curves::stations_agree(point3(a), point3(b), tolerance)
}

/// How far, in mm, an edit may move a frozen control.
const MOVED: f64 = 1e-6;
/// How many point IDs a refusal names before it counts the rest.
const NAMED: usize = 8;
/// How many points one refined solve moves or holds at most.
pub(super) const SOLVED: usize = 256;

/// Point IDs for a message: the first [`NAMED`], then how many more.
fn named(ids: &[usize]) -> String {
    let mut named: Vec<String> = ids.iter().take(NAMED).map(usize::to_string).collect();
    if ids.len() > NAMED {
        named.push(format!("{} more", ids.len() - NAMED));
    }
    named.join(", ")
}

/// Refuse an edit that removes or moves the frozen points named.
fn refuse(mut removed: Vec<usize>, mut moved: Vec<usize>) -> Result<()> {
    removed.dedup();
    moved.dedup();
    if !removed.is_empty() {
        return Err(error(format!("this edit would remove frozen points {}; unfreeze them first", named(&removed))));
    }
    if !moved.is_empty() {
        return Err(error(format!("this edit would move frozen points {}; unfreeze them first", named(&moved))));
    }
    Ok(())
}

impl Form {
    /// A drag's targets without the frozen points. A drag of frozen points only is refused.
    pub(crate) fn without_frozen<'a>(&self, indices: &'a [usize], positions: &'a [[f64; 3]]) -> Result<(Cow<'a, [usize]>, Cow<'a, [[f64; 3]]>)> {
        if indices.len() != positions.len() || !indices.iter().any(|id| self.frozen.contains(id)) {
            return Ok((Cow::Borrowed(indices), Cow::Borrowed(positions)));
        }
        let (kept, targets): (Vec<usize>, Vec<[f64; 3]>) = indices.iter().zip(positions).filter(|(id, _)| !self.frozen.contains(id)).unzip();
        if kept.is_empty() {
            return Err(error("the selected points are frozen"));
        }
        Ok((Cow::Owned(kept), Cow::Owned(targets)))
    }

    /// Refuse an edit that would remove or move a frozen point when `cage` (with `hierarchy`)
    /// replaces the source. `renumbered` maps each kept point to its new number when the edit
    /// renumbers them; otherwise the numbers stay, and a Form refined further is compared at the
    /// coarser of both levels, where its points stay put.
    pub(super) fn check_frozen(&self, cage: &Cage, hierarchy: Option<&Hierarchy>, renumbered: Option<&BTreeMap<usize, usize>>) -> Result<()> {
        if self.frozen.is_empty() {
            return Ok(());
        }
        let depth = |h: Option<&Hierarchy>| h.map_or(0, |h| h.depth);
        let (old, new) = (depth(self.hierarchy.as_ref()), depth(hierarchy));
        let before = match &self.hierarchy {
            Some(h) if new < old && renumbered.is_none() => Cow::Owned(h.evaluate_at_depth(new).map_err(error)?),
            _ => Cow::Borrowed(&self.cage),
        };
        let after = match hierarchy {
            Some(h) if old < new && renumbered.is_none() => Cow::Owned(h.evaluate_at_depth(old).map_err(error)?),
            _ => Cow::Borrowed(cage),
        };
        let (mut removed, mut moved) = (Vec::new(), Vec::new());
        for &id in &self.frozen {
            let next = renumbered.map_or(Some(id), |map| map.get(&id).copied()).filter(|&n| n < cage.points.len() && editable_control(hierarchy, n));
            match next {
                None => removed.push(id),
                Some(n) if before.points.get(id).zip(after.points.get(n)).is_none_or(|(a, b)| !stations_agree(*a, *b, MOVED)) => moved.push(id),
                Some(_) => {}
            }
        }
        refuse(removed, moved)
    }

    /// Unweld: the frozen points of each part. Each part comes with its cage, its hierarchy and where
    /// the source points it keeps went; a seam point is in both parts and stays frozen in both. A
    /// frozen point must land in a part, where it was.
    pub(super) fn split_frozen(&self, parts: [(&Cage, Option<&Hierarchy>, &BTreeMap<usize, usize>); 2]) -> Result<[BTreeSet<usize>; 2]> {
        let mut kept = [BTreeSet::new(), BTreeSet::new()];
        let (mut removed, mut moved) = (Vec::new(), Vec::new());
        for &id in &self.frozen {
            let mut landed = false;
            for ((cage, hierarchy, map), set) in parts.iter().zip(&mut kept) {
                let Some(n) = map.get(&id).copied().filter(|&n| n < cage.points.len() && editable_control(*hierarchy, n)) else { continue };
                landed = true;
                if self.cage.points.get(id).zip(cage.points.get(n)).is_none_or(|(a, b)| !stations_agree(*a, *b, MOVED)) {
                    moved.push(id);
                }
                set.insert(n);
            }
            if !landed {
                removed.push(id);
            }
        }
        refuse(removed, moved)?;
        Ok(kept)
    }

    /// The frozen points after [`Form::check_frozen`] lets the edit through: renumbered, and closed
    /// under `symmetry`.
    pub(super) fn kept_frozen(
        &self,
        cage: &Cage,
        hierarchy: Option<&Hierarchy>,
        symmetry: Option<&Symmetry>,
        renumbered: Option<&BTreeMap<usize, usize>>,
    ) -> Result<BTreeSet<usize>> {
        self.check_frozen(cage, hierarchy, renumbered)?;
        let kept = self.frozen.iter().filter_map(|&id| renumbered.map_or(Some(id), |map| map.get(&id).copied())).collect();
        Ok(frozen_closure(kept, symmetry))
    }

    /// The frozen points of a new source: checked against where `definition` puts them, or as
    /// `definition` gives them (a new Form, the whole Form placed, or a support followed).
    pub(super) fn frozen_for(&self, definition: &crate::doc::forms::Definition, check: bool) -> Result<BTreeSet<usize>> {
        if !check {
            return Ok(definition.frozen.clone());
        }
        self.kept_frozen(&definition.cage, definition.hierarchy.as_ref(), definition.symmetry.as_ref(), None)
    }

    /// The response of a refined solve. Its columns are the `requested` controls, then every frozen
    /// control one of them would carry along; the rows of the frozen ones hold them in place. With
    /// nothing frozen it is the plain response of the requested controls. Interpolate's
    /// (`HierarchicalThrough`) is the surface's answer with every other control put back where it
    /// shows, as [`Form::put_back`] then does. The frozen ones are among those, so there none is
    /// reached and none gets a column.
    pub(super) fn held_response(&self, h: &Hierarchy, requested: &[usize], space: ResponseSpace) -> Result<ResponseCache> {
        let (order, back) = match space {
            ResponseSpace::HierarchicalSurface(order) => (Some(order), Vec::new()),
            ResponseSpace::HierarchicalThrough(order) => (Some(order), interpolate::left_in_place(h, requested)),
            _ => (None, Vec::new()),
        };
        // The caller keeps the requested controls within both budgets; held ones count too.
        let limit = SOLVED.min(4_000_000 / self.surface_solve_cost(1).max(1));
        let mut columns = requested.to_vec();
        let mut held = BTreeMap::new();
        // Per column, its answer at the requested points and at the frozen points it reaches.
        let mut answers = Vec::with_capacity(columns.len());
        while let Some(&vertex) = columns.get(answers.len()) {
            // Columns grow only inside this loop, so checking here covers them all before they are solved.
            if columns.len() > limit {
                return Err(error(format!(
                    "this edit would hold more than {limit} moved and frozen points at once; unfreeze some of the frozen points near it"
                )));
            }
            let mut basis = h.basis(vertex).map_err(error)?;
            for &id in &back {
                *basis.points.get_mut(id).ok_or_else(|| error("invalid hierarchical control"))? = Vec3::ZERO;
            }
            let evaluated =
                order.map(|order| solidcraft_feature_forms::matching::evaluated_vertices(&basis, order, self.levels)).transpose().map_err(error)?;
            let at = evaluated.as_ref().unwrap_or(&basis.points);
            let rows = requested
                .iter()
                .map(|&id| at.get(id).map(|p| p.x).ok_or_else(|| error("invalid hierarchical target")))
                .collect::<Result<Vec<_>>>()?;
            let reached: Vec<_> = self.frozen.iter().filter_map(|&id| basis.points.get(id).map(|p| (id, p.x))).filter(|&(_, x)| x != 0.0).collect();
            for &(id, _) in &reached {
                if !requested.contains(&id) && !held.contains_key(&id) {
                    held.insert(id, columns.len());
                    columns.push(id);
                }
            }
            answers.push((rows, reached));
        }
        let mut matrix = vec![vec![0.0; columns.len()]; columns.len()];
        for (column, (rows, reached)) in answers.into_iter().enumerate() {
            for (row, value) in rows.into_iter().enumerate() {
                matrix[row][column] = value;
            }
            for (id, value) in reached {
                if let Some(&row) = held.get(&id) {
                    matrix[row][column] = value;
                }
            }
        }
        Ok(ResponseCache { vertices: columns, requested: requested.len(), levels: self.levels, space, matrix })
    }

    /// Freeze or unfreeze the points of the given vertices, edges and logical faces, or all of
    /// them. With symmetry on, the mirror partners or turned copies follow. One undo step when the
    /// set changes.
    pub fn freeze_points(&mut self, vertices: &[usize], edges: &[[usize; 2]], faces: &[usize], freeze: bool, all: bool) -> Result<()> {
        let picked = !vertices.is_empty() || !edges.is_empty() || !faces.is_empty();
        if all && picked {
            return Err(error("give points, edges and faces, or all, not both"));
        }
        if !all && !picked {
            return Err(error("select points, edges or faces"));
        }
        let points = self.logical.points.len();
        if vertices.len() > points {
            return Err(error("more points than the Form has"));
        }
        if edges.len() > points.saturating_mul(4) {
            return Err(error("more edges than the Form has"));
        }
        if faces.len() > self.logical.faces.len() {
            return Err(error("more faces than the Form has"));
        }
        let mut requested = BTreeSet::new();
        for &id in vertices.iter().chain(edges.iter().flatten()) {
            if id >= points || !self.selectable_control(id) {
                return Err(error(format!("point {id} is not an editable point of this Form")));
            }
            requested.insert(id);
        }
        for &id in faces {
            let face =
                self.logical.faces.get(id).filter(|face| !face.is_empty()).ok_or_else(|| error(format!("face {id} is not a face of this Form")))?;
            requested.extend(face.iter().copied());
        }
        if all {
            requested = self.logical.faces.iter().flatten().copied().collect();
        }
        // The rim of a Form Surface stays fixed anyway, and a trim wall's rim moves with the wall.
        let rim = self.profile.as_ref().map(|profile| profile.boundary()).unwrap_or_default();
        let fixed = |id: usize| id >= self.cage.points.len() || rim.contains(&id);
        let hierarchy = self.hierarchy.as_ref();
        let chosen: BTreeSet<_> = requested.iter().copied().filter(|&id| !fixed(id) && editable_control(hierarchy, id)).collect();
        let next = if freeze {
            if chosen.is_empty() && requested.iter().any(|&id| fixed(id)) {
                return Err(error("the rim points of a Form Surface or a trim wall stay fixed and cannot be frozen"));
            }
            if chosen.is_empty() {
                return Err(error("the selected points are no longer controls of this Form and cannot be frozen"));
            }
            frozen_closure(self.frozen.union(&chosen).copied().collect(), self.symmetry.as_ref())
        } else if all {
            BTreeSet::new()
        } else {
            let thawed = frozen_closure(chosen, self.symmetry.as_ref());
            self.frozen.difference(&thawed).copied().collect()
        };
        if next == self.frozen {
            return Ok(());
        }
        self.checkpoint();
        self.freeze_pipe();
        self.frozen = next;
        self.response = None;
        self.redo.clear();
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }
}

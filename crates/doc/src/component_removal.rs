//! Removing a component tree: its components, the features made in them, their placements, and
//! every assembly record that refers to them.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_geom::prelude::*;

use crate::motion::ContactSide;
use crate::{DocError, Document, FeatureKind, Mat, ModelBody, Result};

/// What [`Document::remove_component_tree`] removed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemovedTree {
    /// The removed components: the root and everything inside it.
    pub components: Vec<u64>,
    /// The features that were inside them, in timeline order.
    pub features: Vec<u64>,
    /// Every deleted feature: `features` and the Patterns of components left with nothing to
    /// place, then features elsewhere built on their sketches.
    pub deleted: Vec<u64>,
    /// The removed occurrences: placements of the components and placements inside them.
    pub occurrences: Vec<u64>,
    /// The removed joints: those with either side on a removed occurrence.
    pub joints: Vec<u64>,
}

/// Two bodies of `doc` of the same shape, to compare what is recorded for them: `moved` lays `b` on
/// `a`, and points within `near` are the same place.
struct Pair<'a> {
    doc: &'a Document,
    a: &'a ModelBody,
    b: &'a ModelBody,
    moved: &'a Mat,
    near: f64,
}

impl Pair<'_> {
    /// Whether `other`, a point of `b`, is where `own` is on `a`.
    fn same_place(&self, own: Vec3, other: Vec3) -> bool {
        own.dist(crate::apply_point(self.moved, other)) <= self.near
    }

    /// The faces of `a` that are face `face` of `b`: the one with its name, else those at its place.
    fn faces_on_a(&self, face: usize) -> Vec<usize> {
        let (own, other) = (crate::naming::face_names(self.a), crate::naming::face_names(self.b));
        if let Some(named) = other.get(face).filter(|name| !name.is_empty()).and_then(|name| own.iter().position(|n| n == name)) {
            return vec![named];
        }
        let Ok(inside) = self.b.body.point_inside_face(face) else { return Vec::new() };
        crate::appearance::faces_within(self.a, crate::apply_point(self.moved, inside), self.near)
    }
}

/// A record the design keeps for a body.
trait Kept: PartialEq {
    /// Whether `other`, kept for another body, says the same of it.
    fn alike(&self, other: &Self, _pair: &Pair<'_>) -> bool {
        self == other
    }
}

impl Kept for String {}
impl Kept for f64 {}
impl Kept for crate::appearance::Look {}
impl Kept for crate::CollisionShape {}
impl Kept for crate::BodyVisualStyle {}
impl Kept for crate::component_color::Tint {}
impl Kept for crate::config::ConfigFaceTarget {
    fn alike(&self, other: &Self, pair: &Pair<'_>) -> bool {
        self.name == other.name || pair.same_place(self.point, other.point)
    }
}

/// Records the design keeps by body name.
trait ByBody {
    fn forget(&mut self, gone: &BTreeSet<String>);
    /// Whether the two bodies of `pair` have the same records.
    fn alike(&self, pair: &Pair<'_>) -> bool;
}

impl<V: Kept> ByBody for BTreeMap<String, V> {
    fn forget(&mut self, gone: &BTreeSet<String>) {
        self.retain(|name, _| !gone.contains(name));
    }
    fn alike(&self, pair: &Pair<'_>) -> bool {
        match (self.get(&pair.a.name), self.get(&pair.b.name)) {
            (Some(a), Some(b)) => a.alike(b, pair),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}

impl ByBody for BTreeSet<String> {
    fn forget(&mut self, gone: &BTreeSet<String>) {
        self.retain(|name| !gone.contains(name));
    }
    fn alike(&self, pair: &Pair<'_>) -> bool {
        self.contains(&pair.a.name) == self.contains(&pair.b.name)
    }
}

impl ByBody for Vec<crate::appearance::FaceLook> {
    fn forget(&mut self, gone: &BTreeSet<String>) {
        self.retain(|face| !gone.contains(&face.body));
    }
    /// Compared by what each face shows: the last look given to it, wherever on it that was picked.
    fn alike(&self, pair: &Pair<'_>) -> bool {
        if !self.iter().any(|f| f.body == pair.a.name || f.body == pair.b.name) {
            return true;
        }
        let (own, other) = (pair.doc.authored_face_colors(pair.a), pair.doc.authored_face_colors(pair.b));
        let on_a = |face: usize, look: &crate::appearance::Look| pair.faces_on_a(face).iter().any(|at| own.iter().any(|(i, l)| i == at && l == look));
        own.len() == other.len() && other.iter().all(|(face, look)| on_a(*face, look))
    }
}

/// One of the [`BODY_RECORDS`]: what a message calls it, and where the design keeps it.
struct BodyRecord {
    what: &'static str,
    get: fn(&Document) -> &dyn ByBody,
    get_mut: fn(&mut Document) -> &mut dyn ByBody,
}

/// Everything about a body that goes with it when it is deleted, besides its place (offset, folder
/// and order) and the configuration columns. One list for [`Document::forget_bodies`] and
/// [`Document::body_records_unlike`], so that nothing is dropped that the other doesn't compare.
const BODY_RECORDS: &[BodyRecord] = &[
    BodyRecord { what: "material", get: |d| &d.materials, get_mut: |d| &mut d.materials },
    BodyRecord { what: "material from its file", get: |d| &d.file_materials, get_mut: |d| &mut d.file_materials },
    BodyRecord { what: "appearance", get: |d| &d.appearances.bodies, get_mut: |d| &mut d.appearances.bodies },
    BodyRecord { what: "identification colour", get: |d| &d.identification.bodies, get_mut: |d| &mut d.identification.bodies },
    BodyRecord { what: "face appearances", get: |d| &d.appearances.faces, get_mut: |d| &mut d.appearances.faces },
    BodyRecord { what: "collision shape", get: |d| &d.collision_shapes, get_mut: |d| &mut d.collision_shapes },
    BodyRecord { what: "visual style", get: |d| &d.body_visual_styles, get_mut: |d| &mut d.body_visual_styles },
    BodyRecord { what: "edge lines", get: |d| &d.edgeless_bodies, get_mut: |d| &mut d.edgeless_bodies },
    BodyRecord { what: "triangle edges", get: |d| &d.triangle_edge_bodies, get_mut: |d| &mut d.triangle_edge_bodies },
    BodyRecord { what: "left out of the mass", get: |d| &d.massless_bodies, get_mut: |d| &mut d.massless_bodies },
    BodyRecord { what: "given mass", get: |d| &d.body_masses, get_mut: |d| &mut d.body_masses },
    BodyRecord { what: "print face", get: |d| &d.print_faces, get_mut: |d| &mut d.print_faces },
    BodyRecord { what: "plastic rule", get: |d| &d.plastic.assigned, get_mut: |d| &mut d.plastic.assigned },
];

impl Document {
    /// The assembly built at the current history position. A copy when necessary leaves the
    /// original occurrence and assembly records intact for later reactivation.
    /// A joint held from a marker that is rolled back (`Joint::starts_at`) waits for it: it is
    /// left out, so the parts stand where they did before it (#26617).
    pub fn active_assembly(&self) -> Cow<'_, Document> {
        let inactive = self.inactive_pattern_occurrences();
        let waiting = self.joints_waiting_for_marker();
        if inactive.is_empty() && waiting.is_empty() {
            return Cow::Borrowed(self);
        }
        let mut active = self.clone();
        if !inactive.is_empty() {
            // A temporary copy used only to read the pose. Do not write follower values here:
            // that read calls back into this function.
            active.remove_occurrences_now(&inactive, false);
        }
        for j in active.assembly.joints.iter_mut().filter(|j| waiting.contains(&j.id)) {
            j.suppressed = true;
        }
        Cow::Owned(active)
    }

    /// The joints held from a Capture Position marker at or after the history marker.
    pub fn joints_waiting_for_marker(&self) -> Vec<u64> {
        let Some(marker) = self.marker else { return Vec::new() };
        self.assembly
            .joints
            .iter()
            .filter(|j| !j.suppressed)
            .filter(|j| {
                j.starts_at.and_then(|m| self.feature_index(m)).is_some_and(|at| {
                    at >= marker && self.features.get(at).is_some_and(|f| !f.suppressed && matches!(f.kind, FeatureKind::CapturePosition { .. }))
                })
            })
            .map(|j| j.id)
            .collect()
    }

    /// Did feature `f` make the component tree it sits at the top of: an inserted file that made
    /// this very component (`Feature::made_component`), or a linked design's bodies? Deleting it
    /// then removes that tree. An import moved into another component owns nothing there.
    pub fn feature_owns_component(&self, f: &crate::Feature) -> bool {
        f.component != 0
            && matches!(f.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. })
            && (f.made_component == Some(f.component) || self.links.get(&f.component).is_some_and(|link| link.feature == f.id))
    }

    /// Drop everything the design records by body name for the deleted bodies `gone`: materials,
    /// appearances, offsets, print faces, plastic rules, collision shapes, edge display and the
    /// configuration columns, and its place in a body folder or the browser's order. A later body may take one of those names and must start without
    /// them. The caller leaves out the names a remaining body still holds.
    pub fn forget_bodies(&mut self, gone: &BTreeSet<String>) {
        self.body_offsets.retain(|name, _| !gone.contains(name));
        self.drop_body_records(gone);
        self.remove_configuration_bodies(gone);
        let gone_item = |e: &crate::BrowserEntry| e.as_item().is_some_and(|k| gone.contains(k));
        for g in self.browser_groups.iter_mut().filter(|g| g.folder == "bodies") {
            g.items.retain(|e| !gone_item(e));
        }
        for list in self.browser_order.iter_mut().filter(|(k, _)| k.ends_with("/bodies")).map(|(_, v)| v) {
            list.retain(|e| !gone_item(e));
        }
        self.browser_order.retain(|key, list| !key.ends_with("/bodies") || !list.is_empty());
    }

    /// The names of the bodies the design records something for that a later body of that name would
    /// take over: what [`Self::forget_bodies`] drops, but for the body's place in the browser, and
    /// also the component a body was moved to and the configuration columns of its painted faces.
    pub fn recorded_body_names(&self) -> BTreeSet<&str> {
        use crate::config::Column;
        let columns = self.configs.columns.iter().filter_map(|column| match column {
            Column::Material(body) | Column::Appearance(body) => Some(body.as_str()),
            Column::FaceAppearance(target) => Some(target.body.as_str()),
            _ => None,
        });
        columns
            .chain(self.body_offsets.keys().map(String::as_str))
            .chain(self.body_components.keys().map(String::as_str))
            .chain(self.materials.keys().map(String::as_str))
            .chain(self.file_materials.keys().map(String::as_str))
            .chain(self.appearances.bodies.keys().map(String::as_str))
            .chain(self.appearances.faces.iter().map(|face| face.body.as_str()))
            .chain(self.identification.bodies.keys().map(String::as_str))
            .chain(self.collision_shapes.keys().map(String::as_str))
            .chain(self.edgeless_bodies.iter().map(String::as_str))
            .chain(self.triangle_edge_bodies.iter().map(String::as_str))
            .chain(self.massless_bodies.iter().map(String::as_str))
            .chain(self.body_masses.keys().map(String::as_str))
            .chain(self.print_faces.keys().map(String::as_str))
            .chain(self.plastic.assigned.keys().map(String::as_str))
            .collect()
    }

    fn drop_body_records(&mut self, gone: &BTreeSet<String>) {
        for record in BODY_RECORDS {
            (record.get_mut)(self).forget(gone);
        }
    }

    /// What [`Self::forget_bodies`] drops for a body that the design records otherwise for `a` than
    /// for `b`, a body of the same shape: `moved` takes `b`'s geometry onto `a`'s, and points on
    /// them within `near` are the same place.
    pub fn body_records_unlike(&self, a: &ModelBody, b: &ModelBody, moved: &Mat, near: f64) -> Vec<&'static str> {
        let pair = Pair { doc: self, a, b, moved, near };
        let mut unlike: Vec<&'static str> = BODY_RECORDS.iter().filter(|r| !(r.get)(self).alike(&pair)).map(|r| r.what).collect();
        if self.configuration_cells(&a.name) != self.configuration_cells(&b.name) {
            unlike.push("configuration columns");
        }
        unlike
    }

    /// Remove component `root` with every component inside it, the features made in them, their
    /// occurrences, the joints, motion links, joint origins, contact sets, motion keys and
    /// exploded moves that refer to those occurrences, the bodies' component assignments, materials
    /// and appearances, and the components' standard-part, link, appearance and configuration
    /// records.
    ///
    /// Refused (nothing changes) for the design itself, an unknown component, or a tree that
    /// supplies a body transfer recorded outside it.
    pub fn remove_component_tree(&mut self, root: u64) -> Result<RemovedTree> {
        self.remove_tree(root, false)
    }

    /// Remove everything inside component `root` as [`Self::remove_component_tree`] does, but keep
    /// `root` itself, its placements, its link and its place in the design: the components and
    /// features made in it, their occurrences, and the records that refer to them go. A linked
    /// board that is read again is rebuilt in the component it had.
    pub fn remove_component_contents(&mut self, root: u64) -> Result<RemovedTree> {
        self.remove_tree(root, true)
    }

    fn remove_tree(&mut self, root: u64, keep_root: bool) -> Result<RemovedTree> {
        if root == 0 {
            return Err(DocError::Invalid("the design itself can't be deleted".into()));
        }
        if !self.components.iter().any(|c| c.id == root) {
            return Err(DocError::Unknown(format!("component {root}")));
        }
        self.remove_trees(&BTreeSet::from([root]), keep_root)
    }

    /// The components inside any of `roots`, those included: found in one walk down from them,
    /// where asking each component of the design whether it is inside would search the design
    /// for each.
    pub fn components_within(&self, roots: &BTreeSet<u64>) -> BTreeSet<u64> {
        let mut children: std::collections::BTreeMap<u64, Vec<u64>> = std::collections::BTreeMap::new();
        for c in &self.components {
            children.entry(c.parent).or_default().push(c.id);
        }
        let mut inside: BTreeSet<u64> = BTreeSet::new();
        let mut todo: Vec<u64> = roots.iter().copied().filter(|root| *root != 0 && self.components.iter().any(|c| c.id == *root)).collect();
        while let Some(id) = todo.pop() {
            if inside.insert(id) {
                todo.extend(children.get(&id).into_iter().flatten().copied());
            }
        }
        inside
    }

    /// [`Self::remove_component_tree`] for every one of `roots` at once: one pass over the
    /// design, however many they are. The design itself and unknown components among them are
    /// passed over.
    pub fn remove_component_trees(&mut self, roots: &BTreeSet<u64>) -> Result<RemovedTree> {
        self.remove_trees(roots, false)
    }

    /// The removal behind [`Self::remove_component_trees`], one root at a time or several at
    /// once. `keep_root` keeps the one root of [`Self::remove_component_contents`] and its
    /// placements, and takes everything inside it.
    fn remove_trees(&mut self, roots: &BTreeSet<u64>, keep_root: bool) -> Result<RemovedTree> {
        let tree = self.components_within(roots);
        let mut kept: BTreeSet<u64> = BTreeSet::new();
        for root in roots {
            kept.extend(self.components_kept_by_outside_placements(*root, &tree));
        }
        let components: Vec<u64> =
            self.components.iter().map(|c| c.id).filter(|c| tree.contains(c) && !kept.contains(c) && !(keep_root && roots.contains(c))).collect();
        let removed_components: BTreeSet<u64> = components.iter().copied().collect();
        // What the removal reaches into: the components that go and, when they stay, the roots.
        let mut inside: BTreeSet<u64> = removed_components.clone();
        if keep_root {
            inside.extend(roots.iter().copied());
        }
        if self.features.iter().any(|feature| {
            !inside.contains(&feature.component)
                && matches!(&feature.kind, FeatureKind::BodyTransfer { from, to, .. } if inside.contains(from) || inside.contains(to))
        }) {
            return Err(DocError::Invalid(
                "component supplies a recorded body transfer outside this subtree; remove that transfer history before deleting its source".into(),
            ));
        }
        let features: Vec<u64> = self.features.iter().filter(|f| inside.contains(&f.component)).map(|f| f.id).collect();
        let feature_bodies: Vec<(u64, Vec<String>)> =
            self.features.iter().map(|f| (f.id, f.stored_body_names().cloned().collect::<Vec<_>>())).filter(|(_, names)| !names.is_empty()).collect();
        // A Pattern of components outside the tree that places only removed components has nothing
        // left to place: it goes with them rather than stay in the timeline placing nothing.
        let emptied_patterns = self.features.iter().filter(|f| !inside.contains(&f.component)).filter(|f| {
            matches!(&f.kind, FeatureKind::Pattern { components, .. } if !components.is_empty() && components.iter().all(|c| removed_components.contains(c)))
        });
        let doomed: Vec<u64> = features.iter().copied().chain(emptied_patterns.map(|f| f.id)).collect();
        let deleted = if doomed.is_empty() { Vec::new() } else { self.delete_features(&doomed)? };

        let occurrences: BTreeSet<u64> =
            self.occurrences.iter().filter(|o| removed_components.contains(&o.component) || inside.contains(&o.parent)).map(|o| o.id).collect();
        // Linked parts this removal leaves without a placement: they go too.
        let orphans: Vec<u64> = self
            .links
            .keys()
            .copied()
            .filter(|c| !inside.contains(c))
            .filter(|c| {
                let mut placed = self.occurrences.iter().filter(|o| o.component == *c).peekable();
                placed.peek().is_some() && placed.all(|o| occurrences.contains(&o.id))
            })
            .collect();
        let joints = self.remove_occurrences(&occurrences);
        // One that places other components too keeps placing those.
        for f in &mut self.features {
            if let FeatureKind::Pattern { components, occurrences: copies, seeds, .. } = &mut f.kind
                && components.iter().any(|c| removed_components.contains(c))
            {
                components.retain(|c| !removed_components.contains(c));
                copies.retain(|o| !occurrences.contains(o));
                seeds.retain(|o| !occurrences.contains(o));
            }
        }

        let mut bodies: BTreeSet<String> = self.body_components.iter().filter(|(_, c)| inside.contains(*c)).map(|(name, _)| name.clone()).collect();
        self.body_components.retain(|_, c| !inside.contains(c));
        // A part's images and decals go with it: with the component gone they have no place to show.
        self.canvases.retain(|c| !removed_components.contains(&c.component));
        // So do its annotation planes and the notes written on the part or on one of those planes.
        let gone_planes: BTreeSet<u64> = self.annotations.planes.iter().filter(|p| removed_components.contains(&p.component)).map(|p| p.id).collect();
        self.annotations.planes.retain(|p| !gone_planes.contains(&p.id));
        self.annotations.standards.retain(|c, _| !removed_components.contains(c));
        self.notes.retain(|n| !removed_components.contains(&n.component) && !n.plane.is_some_and(|p| gone_planes.contains(&p)));
        let surviving: BTreeSet<String> =
            self.features.iter().flat_map(|f| f.stored_body_names().cloned()).chain(self.body_components.keys().cloned()).collect();
        {
            let deleted_ids: BTreeSet<u64> = deleted.iter().copied().collect();
            for (id, names) in feature_bodies {
                if deleted_ids.contains(&id) {
                    for name in names {
                        if !name.is_empty() && !surviving.contains(&name) {
                            bodies.insert(name);
                        }
                    }
                }
            }
        }
        self.body_offsets.retain(|name, _| !bodies.contains(name));
        bodies.retain(|name| !surviving.contains(name));
        self.drop_body_records(&bodies);
        // A kept component sat under the tree it was made in: it moves up to the component the
        // removed root sat in, which is left (read before the root goes) — or into the root
        // itself when that one stays.
        let ups: std::collections::BTreeMap<u64, u64> = roots
            .iter()
            .map(|root| (*root, if keep_root { *root } else { self.components.iter().find(|c| c.id == *root).map_or(0, |c| c.parent) }))
            .collect();
        let mut kept_up: std::collections::BTreeMap<u64, u64> = std::collections::BTreeMap::new();
        for c in self.components.iter().filter(|c| kept.contains(&c.id) && inside.contains(&c.parent)) {
            if let Some(up) = ups.iter().find(|(root, _)| self.component_within(c.id, **root)).map(|(_, up)| *up) {
                kept_up.insert(c.id, up);
            }
        }
        self.components.retain(|c| !removed_components.contains(&c.id));
        self.identification.assemblies.retain(|id, _| !removed_components.contains(id));
        for c in self.components.iter_mut() {
            if let Some(up) = kept_up.get(&c.id) {
                c.parent = *up;
            }
        }
        self.assembly.rigid_groups.retain(|g| !inside.contains(&g.component));
        self.parts.retain(|c, _| !removed_components.contains(c));
        self.gears.retain(|c, _| !removed_components.contains(c));
        self.links.retain(|c, _| !removed_components.contains(c));
        // A weld-on part's weld is round its feet alone: it goes with the part.
        let welds: Vec<u64> = removed_components.iter().filter_map(|c| self.weld_parts.remove(c)?.weld).collect();
        self.remove_welds(&welds);
        self.remove_configuration_components(&components);
        let mut removed =
            RemovedTree { components, features, deleted, occurrences: occurrences.into_iter().collect(), joints: joints.into_iter().collect() };
        for orphan in orphans {
            if !self.components.iter().any(|x| x.id == orphan) {
                continue;
            }
            let more = self.remove_component_tree(orphan)?;
            removed.components.extend(more.components);
            removed.features.extend(more.features);
            removed.deleted.extend(more.deleted);
            removed.occurrences.extend(more.occurrences);
            removed.joints.extend(more.joints);
        }
        Ok(removed)
    }

    /// The components of `tree` (the tree under `root`) that stay when it is removed: a part
    /// that was made inside it (a linked design's component) but that a component outside it
    /// still places, with everything inside such a part. They go with the last placement.
    fn components_kept_by_outside_placements(&self, root: u64, tree: &BTreeSet<u64>) -> BTreeSet<u64> {
        let mut kept: BTreeSet<u64> = BTreeSet::new();
        loop {
            let before = kept.len();
            let removed = |c: u64| tree.contains(&c) && !kept.contains(&c);
            let placed: Vec<u64> = self
                .occurrences
                .iter()
                .filter(|o| o.component != root && tree.contains(&o.component) && !removed(o.parent))
                .map(|o| o.component)
                .collect();
            kept.extend(placed);
            let inner: Vec<u64> = tree.iter().copied().filter(|c| kept.iter().any(|k| self.component_within(*c, *k))).collect();
            kept.extend(inner);
            if kept.len() == before {
                return kept;
            }
        }
    }

    /// Before placements `occurrences` are removed while their components stay placed: a Pattern of
    /// components that copies one of its components from one of them (its `seeds`) loses that
    /// component, as when the component itself is deleted. It is deleted when that leaves it
    /// nothing to place; otherwise the component leaves its `components` with its seed and its
    /// copies, which are removed, and the pattern keeps placing the others. Returns the deleted
    /// features and the joints removed with the copies.
    pub fn remove_pattern_seeds(&mut self, occurrences: &BTreeSet<u64>) -> Result<(Vec<u64>, BTreeSet<u64>)> {
        if !self.features.iter().any(|f| matches!(&f.kind, FeatureKind::Pattern { seeds, .. } if seeds.iter().any(|s| occurrences.contains(s)))) {
            return Ok((Vec::new(), BTreeSet::new()));
        }
        let joints_before: BTreeSet<u64> = self.assembly.joints.iter().map(|j| j.id).collect();
        // Which listings of each pattern's `components` copy from a removed seed, read before any
        // is changed: a component listed twice (#34451) loses only the listing of the one removed.
        // A seed that is one of the pattern's own copies stands for one that is gone already.
        let owners = self.pattern_copy_owners();
        let lost_listings: std::collections::HashMap<u64, Vec<bool>> = self
            .features
            .iter()
            .filter_map(|f| match &f.kind {
                FeatureKind::Pattern { components, seeds, .. } if seeds.iter().any(|s| occurrences.contains(s)) => {
                    let gone_before = self.pattern_seeds_lost(f, &owners);
                    let lost = (0..components.len())
                        .map(|l| {
                            gone_before.get(l) != Some(&true)
                                && self.pattern_seed_at(components, seeds, l).is_some_and(|o| occurrences.contains(&o.id) && seeds.contains(&o.id))
                        })
                        .collect();
                    Some((f.id, lost))
                }
                _ => None,
            })
            .collect();
        let mut doomed = Vec::new();
        let mut copies_gone = BTreeSet::new();
        for f in &mut self.features {
            let FeatureKind::Pattern { components, occurrences: copies, seeds, .. } = &mut f.kind else { continue };
            let Some(lost) = lost_listings.get(&f.id) else { continue };
            if !lost.iter().any(|l| *l) {
                continue;
            }
            if lost.iter().all(|l| *l) {
                doomed.push(f.id);
                continue;
            }
            // Each listing's copies are a block of the same length, in the order of `components`;
            // a copy in no block is not kept, as `reconcile_component_patterns` drops it.
            let per = copies.len().checked_div(components.len()).unwrap_or(0);
            let mut kept_copies = Vec::new();
            for (i, copy) in copies.iter().enumerate() {
                match i.checked_div(per).and_then(|listing| lost.get(listing)) {
                    Some(false) => kept_copies.push(*copy),
                    _ => {
                        copies_gone.insert(*copy);
                    }
                }
            }
            *copies = kept_copies;
            let mut listing = lost.iter();
            components.retain(|_| listing.next().is_some_and(|l| !*l));
            seeds.retain(|seed| !occurrences.contains(seed));
        }
        let deleted = if doomed.is_empty() { Vec::new() } else { self.delete_features(&doomed)? };
        if !copies_gone.is_empty() {
            self.remove_occurrences(&copies_gone);
        }
        // The copies of a deleted pattern go with it, and their joints with them.
        let joints_left: BTreeSet<u64> = self.assembly.joints.iter().map(|j| j.id).collect();
        Ok((deleted, joints_before.difference(&joints_left).copied().collect()))
    }

    /// Before `gone` are removed: a Pattern of components whose copies of a component outlive the
    /// placement they were copied from names one of those copies in its `seeds`, which says that it
    /// has nothing to copy ([`Document::pattern_seeds_lost`]), also when the component has another
    /// placement, which the copies would jump to (#41887). [`Document::remove_pattern_seeds`], called
    /// first where a placement is deleted, decides which patterns go instead.
    fn mark_lost_pattern_seeds(&mut self, gone: &BTreeSet<u64>) {
        let owners = self.pattern_copy_owners();
        if owners.is_empty() {
            return;
        }
        let placed: std::collections::HashSet<u64> = self.occurrences.iter().map(|o| o.id).filter(|id| !gone.contains(id)).collect();
        let marked: Vec<(u64, Vec<u64>)> = self
            .features
            .iter()
            .filter_map(|f| {
                let FeatureKind::Pattern { components, occurrences: copies, seeds, .. } = &f.kind else { return None };
                let per = copies.len().checked_div(components.len()).filter(|per| *per > 0)?;
                let gone_before = self.pattern_seeds_lost(f, &owners);
                let sources: Vec<Option<u64>> = (0..components.len()).map(|l| self.pattern_seed_at(components, seeds, l).map(|o| o.id)).collect();
                let lost: Vec<bool> =
                    sources.iter().zip(&gone_before).map(|(source, before)| *before || source.is_some_and(|o| gone.contains(&o))).collect();
                if !lost.contains(&true) {
                    return None;
                }
                let mut next = Vec::new();
                for (listing, component) in components.iter().enumerate() {
                    if lost.get(listing) == Some(&true) {
                        next.extend(copies.iter().skip(listing.saturating_mul(per)).take(per).find(|id| placed.contains(*id)));
                        continue;
                    }
                    // Named before, or one of two placements of the component: named still.
                    let twice = components.iter().filter(|c| *c == component).count() > 1;
                    next.extend(sources.get(listing).copied().flatten().filter(|o| twice || seeds.contains(o)));
                }
                (next != *seeds).then_some((f.id, next))
            })
            .collect();
        for (id, next) in marked {
            if let Some(FeatureKind::Pattern { seeds, .. }) = self.feature_mut(id).map(|f| &mut f.kind) {
                *seeds = next;
            }
        }
    }

    /// Remove these occurrences and every assembly record that refers to them: the joints with
    /// either side on one (with those joints' motion links and motion keys), the joint origins
    /// on them, their places in contact sets and their exploded moves. Returns the joints removed.
    /// A Pattern of components that copied one of them keeps its copies where they stand.
    pub fn remove_occurrences(&mut self, occurrences: &BTreeSet<u64>) -> BTreeSet<u64> {
        self.remove_occurrences_now(occurrences, true)
    }

    /// [`Self::remove_occurrences`]. `keep_followers` stores the value a link was showing on a
    /// joint that stays. The temporary assembly used to read the current pose leaves that off,
    /// because reading the pose removes inactive occurrences on a copy.
    fn remove_occurrences_now(&mut self, occurrences: &BTreeSet<u64>, keep_followers: bool) -> BTreeSet<u64> {
        self.mark_lost_pattern_seeds(occurrences);
        let joints: BTreeSet<u64> = self.assembly.joints.iter().filter(|j| j.uses_any_occurrence(occurrences)).map(|j| j.id).collect();
        // A joint that stays keeps the value a link was showing when the joint that drove it goes (#41613).
        if keep_followers {
            self.keep_shown_link_values(|link| (joints.contains(&link.a) || joints.contains(&link.b)) && !joints.contains(&link.b));
        }
        for group in &mut self.timeline_groups {
            group.joints.retain(|id| !joints.contains(id));
        }
        let assembly = &mut self.assembly;
        assembly.joints.retain(|j| !joints.contains(&j.id));
        assembly.links.retain(|l| !joints.contains(&l.a) && !joints.contains(&l.b));
        assembly.origins.retain(|o| !o.origin.occurrences().any(|o| occurrences.contains(&o)));
        for set in &mut assembly.contact_sets {
            set.occurrences.retain(|o| !occurrences.contains(o));
        }
        for study in &mut assembly.studies {
            study.keys.retain(|k| !joints.contains(&k.joint));
        }
        for view in &mut assembly.exploded {
            view.moves.retain(|(o, _)| !occurrences.contains(o));
        }
        for group in &mut assembly.rigid_groups {
            group.members.retain(|o| !occurrences.contains(o));
        }
        let gone = |p: &crate::joints::PlacedPose| {
            occurrences.contains(&p.occurrence) || occurrences.contains(&p.inner) || p.through.iter().any(|under| occurrences.contains(under))
        };
        assembly.poses.retain(|p| !gone(p));
        for tree in self.links.values_mut().filter_map(|link| link.tree.as_mut()) {
            tree.flexible.retain(|occurrence, _| !occurrences.contains(occurrence));
            tree.nested.retain(|occurrence| !occurrences.contains(occurrence));
        }
        self.remove_configuration_occurrences(occurrences);
        self.occurrences.retain(|o| !occurrences.contains(&o.id));
        if !joints.is_empty() {
            let removed: Vec<u64> = joints.iter().copied().collect();
            self.remove_configuration_joints(&removed);
        }
        joints
    }

    /// Contacts, clash reviews and named selections keep a body by the name its placement shows it
    /// under. After placements are deleted, those on a body that went (`gone`) are marked gone, so
    /// a placement given the same name later is not taken for it, and those on a body that now has
    /// another name (`moved`, old name to new) follow it.
    pub fn follow_placed_bodies(&mut self, gone: &BTreeSet<String>, moved: &BTreeMap<String, String>) {
        let contacts = self.assembly.intended_contacts.iter_mut().flat_map(|c| [&mut c.a, &mut c.b]);
        let review = &mut self.assembly.clash_review;
        for side in contacts.chain(review.decisions.iter_mut().flat_map(|d| [&mut d.a, &mut d.b])) {
            let ContactSide::Body(name) = side else { continue };
            if let Some(new) = moved.get(name.as_str()) {
                name.clone_from(new);
            } else if gone.contains(name.as_str()) {
                *side = ContactSide::GoneBody(std::mem::take(name));
            }
        }
        // A saved finding must use the same side as its decision, even when the next
        // placement takes the deleted one's name. Never move an already missing body.
        for seen in review.findings.iter_mut().flat_map(|f| [&mut f.a, &mut f.b]).filter(|seen| !seen.gone) {
            if let Some(new) = moved.get(&seen.body) {
                let source = seen.source.take().unwrap_or_else(|| seen.body.clone());
                seen.source = (source != *new).then_some(source);
                seen.body.clone_from(new);
            } else if gone.contains(&seen.body) {
                seen.gone = true;
            }
        }
        for item in self.named_selections.iter_mut().flat_map(|x| x.items.iter_mut()) {
            let key = match item.get("type").and_then(Value::as_str) {
                Some("body") => "name",
                Some("face" | "edge") => "body",
                _ => continue,
            };
            // An item already gone keeps the name it had, whichever body has it now.
            if item.get("gone").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let Some(item) = item.as_object_mut() else { continue };
            let Some(name) = item.get(key).and_then(Value::as_str) else { continue };
            if let Some(new) = moved.get(name) {
                item.insert(key.into(), Value::from(new.as_str()));
            } else if gone.contains(name) {
                item.insert("gone".into(), Value::Bool(true));
            }
        }
    }
}

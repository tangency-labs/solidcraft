//! Component ties: a part inside a component goes with it when the component moves, though no joint
//! says so. The solver places occurrences by the joints between them alone, so a part outside the
//! component that is joined, welded or rigidly grouped to one inside it was cut off from the
//! component: the part inside followed the component, and the one outside stayed (#44377).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::{Joint, JointKind, rigid_groups::rigid_joint};
use crate::{Document, Mat, Occurrence, mat_mul};

/// Which occurrences joints lead to from each, over the ones that can move.
type Joined = BTreeMap<u64, Vec<u64>>;

impl Document {
    /// The rigid joints that hold parts in the components they sit in, for the solver, given the
    /// design's joints and `held`, those its rigid groups and welds stand for. A part gets one, to
    /// the component around it, when all of these hold:
    ///
    /// - a joint (or a weld or a rigid group) ties it, or a part of the same component joined to it
    ///   inside there, to something outside the component;
    /// - a joint names the component too, so the solve can move it. Of several around the part it is
    ///   the innermost one named: those between the two stay as they are in it. A part that is
    ///   grounded, or inside a component that is, gets none;
    /// - neither it nor a part joined to it inside there has a joint to the component, to a grounded
    ///   part inside it, or to something rigid joints hold to the component: such a joint says how the
    ///   part moves in it. A chain that leads to the component any other way does not, so a hinge or
    ///   slider further along it is held where the whole can not move;
    /// - neither it nor a part joined to it inside there has a joint that is not rigid straight to
    ///   something outside the component that stands still: the design's origin, a grounded part or one
    ///   that rigid joints hold to those. Such a joint says how the part moves, whatever its component does;
    /// - nothing in its chain is a component-pattern copy or a mirror image, which its source places.
    ///
    /// Parts joined to each other inside the component get one between them, on the first a joint
    /// names, so that they still move against each other. Ids count down from `u64::MAX` past the
    /// design's joints and `held`'s. Empty in a design without such a part.
    pub fn component_ties(&self, held: &[Joint]) -> Vec<Joint> {
        let joints: Vec<&Joint> = self.assembly.joints.iter().chain(held).filter(|j| !j.suppressed).collect();
        let named: BTreeSet<u64> = joints.iter().flat_map(|j| [j.a.occurrence, j.b.occurrence]).collect();
        if !self.occurrences.iter().any(|o| o.parent != 0 && !o.grounded && named.contains(&o.id)) {
            return Vec::new();
        }
        let around = Around::of(self);
        let nested: BTreeMap<u64, (u64, Mat)> = named.iter().filter_map(|&occ| Some((occ, around.innermost(occ, &named)?))).collect();
        if nested.is_empty() {
            return Vec::new();
        }
        // The things that stand still are one: 0 in `rigid`, and apart from the chains in `fixed`.
        let (mut joined, mut rigid, mut fixed) = (Joined::new(), Joined::new(), Joined::new());
        // What the joints that are not rigid lead to from each, still or not.
        let mut moving = Joined::new();
        let mut order: Vec<u64> = Vec::new();
        for j in &joints {
            let (a, b) = (j.a.occurrence, j.b.occurrence);
            order.extend([a, b].into_iter().filter(|occ| nested.contains_key(occ)));
            for (occ, other) in [(a, b), (b, a)] {
                if j.kind == JointKind::Rigid {
                    let one = |o| if around.still(o) { 0 } else { o };
                    rigid.entry(one(occ)).or_default().push(one(other));
                } else {
                    moving.entry(occ).or_default().push(other);
                }
                if !around.still(occ) {
                    let to = if around.still(other) { &mut fixed } else { &mut joined };
                    to.entry(occ).or_default().push(other);
                }
            }
        }
        let mut listed = BTreeSet::new();
        order.retain(|occ| listed.insert(*occ));
        let mut taken: BTreeSet<u64> = self.assembly.joints.iter().chain(held).map(|j| j.id).collect();
        let mut next = u64::MAX;
        let mut sources: Option<BTreeMap<u64, u64>> = None;
        let mut out = Vec::new();
        // A tie joins two chains, which can then lead out of a component further out. Each pass walks the
        // two graphs once, and the parts joined inside a component once: what is asked of one of them has
        // the same answer for all.
        loop {
            let (chain, one) = (chains(&joined), chains(&rigid));
            let mut copied: Option<BTreeSet<u64>> = None;
            let mut seen: BTreeSet<(u64, u64)> = BTreeSet::new();
            let mut ties: Vec<(u64, u64)> = Vec::new();
            for &occ in &order {
                let Some(&(component, m)) = nested.get(&occ) else { continue };
                if seen.contains(&(component, occ)) {
                    continue;
                }
                let within = reached(&joined, occ, |o| around.inside(o, component));
                seen.extend(within.iter().map(|&o| (component, o)));
                let to: Vec<u64> = within.iter().flat_map(|o| joined.get(o).into_iter().chain(fixed.get(o)).flatten().copied()).collect();
                if to.iter().all(|&o| around.inside(o, component)) {
                    continue;
                }
                let held_to = |o: u64| one.get(&component).is_some_and(|c| one.get(&o) == Some(c));
                let on_component = |o: u64| if around.still(o) { around.inside(o, component) || held_to(0) } else { o == component || held_to(o) };
                if to.iter().any(|&o| on_component(o)) {
                    continue;
                }
                let stands = |o: u64| around.still(o) || one.get(&0).is_some_and(|c| one.get(&o) == Some(c));
                if within.iter().filter_map(|o| moving.get(o)).flatten().any(|&o| stands(o) && !around.inside(o, component)) {
                    continue;
                }
                let sources = sources.get_or_insert_with(|| super::driven_seeds(self));
                let chain_of = |o: u64| chain.get(&o).copied().unwrap_or(o);
                if copied.get_or_insert_with(|| sources.keys().map(|&o| chain_of(o)).collect()).contains(&chain_of(occ)) {
                    continue;
                }
                while !taken.insert(next) {
                    next = next.saturating_sub(1);
                }
                out.push(rigid_joint(next, format!("{} in {}", around.name(occ), around.name(component)), component, &m, occ));
                ties.push((component, occ));
            }
            if ties.is_empty() {
                return out;
            }
            for (a, b) in ties {
                for graph in [&mut joined, &mut rigid] {
                    graph.entry(a).or_default().push(b);
                    graph.entry(b).or_default().push(a);
                }
            }
        }
    }
}

/// The occurrences the joints lead to from `from` (itself first), through those `through` lets by.
fn reached(joined: &Joined, from: u64, through: impl Fn(u64) -> bool) -> Vec<u64> {
    let mut seen = BTreeSet::from([from]);
    let mut out = vec![from];
    let mut at = 0;
    while let Some(&occ) = out.get(at) {
        at += 1;
        #[cfg(test)]
        tests::walked(1 + joined.get(&occ).map_or(0, Vec::len));
        out.extend(joined.get(&occ).into_iter().flatten().copied().filter(|&o| through(o) && seen.insert(o)));
    }
    out
}

/// The chain each occurrence of `joined` is on, named by the lowest id on it.
fn chains(joined: &Joined) -> HashMap<u64, u64> {
    let mut chain = HashMap::new();
    for &first in joined.keys() {
        if !chain.contains_key(&first) {
            chain.extend(reached(joined, first, |_| true).into_iter().map(|o| (o, first)));
        }
    }
    chain
}

/// A design's occurrences and what each sits in: the first placement of the component it is made in,
/// as [`super::occurrence_world`] places it.
struct Around<'a> {
    at: HashMap<u64, &'a Occurrence>,
    first: HashMap<u64, &'a Occurrence>,
}

impl<'a> Around<'a> {
    fn of(doc: &'a Document) -> Self {
        let (mut at, mut first) = (HashMap::new(), HashMap::new());
        for o in &doc.occurrences {
            at.entry(o.id).or_insert(o);
            first.entry(o.component).or_insert(o);
        }
        Around { at, first }
    }

    /// The occurrences around `occ`, from the inside out.
    fn outward(&self, occ: u64) -> impl Iterator<Item = &'a Occurrence> {
        let up = |o: &&'a Occurrence| self.first.get(&o.parent).copied().filter(|_| o.parent != 0);
        std::iter::successors(self.at.get(&occ).and_then(up), up).take(crate::assembly::MAX_PLACEMENT_DEPTH)
    }

    fn inside(&self, occ: u64, component: u64) -> bool {
        self.outward(occ).any(|o| o.id == component)
    }

    /// Whether the solve keeps `occ` where it is: the design's origin or a grounded part.
    fn still(&self, occ: u64) -> bool {
        occ == 0 || self.at.get(&occ).is_some_and(|o| o.grounded)
    }

    /// The innermost occurrence around `occ` that `named` has, with where `occ` is in it. None where
    /// there is none, or where `occ` or one around it is grounded.
    fn innermost(&self, occ: u64, named: &BTreeSet<u64>) -> Option<(u64, Mat)> {
        let own = self.at.get(&occ).filter(|o| !o.grounded)?;
        if self.outward(occ).any(|o| o.grounded) {
            return None;
        }
        let mut m = own.transform;
        for o in self.outward(occ) {
            if named.contains(&o.id) {
                return Some((o.id, m));
            }
            m = mat_mul(&o.transform, &m);
        }
        None
    }

    fn name(&self, occ: u64) -> &'a str {
        self.at.get(&occ).map_or("", |o| o.name.as_str())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::{Component, IDENTITY, joints::RigidGroup};

    thread_local!(static WALKED: Cell<usize> = const { Cell::new(0) });

    /// Counts the occurrences and joint sides the walks look at.
    pub(super) fn walked(n: usize) {
        WALKED.with(|w| w.set(w.get() + n));
    }

    /// A design of components 1.. with one occurrence each, of the same id: `parents` says what each sits in.
    fn design(parents: &[u64], joints: &[(u64, u64, JointKind)]) -> Document {
        let mut doc = Document::default();
        for (id, &parent) in (1..).zip(parents) {
            doc.components.push(Component { id, name: format!("C{id}"), parent, ..Default::default() });
            doc.occurrences.push(Occurrence {
                id,
                component: id,
                parent,
                name: format!("O{id}"),
                transform: IDENTITY,
                base_transform: None,
                grounded: false,
                bom_type: None,
                expressed_moves: Vec::new(),
            });
        }
        for (id, &(a, b, kind)) in (100_000..).zip(joints) {
            doc.assembly.joints.push(Joint { kind, ..rigid_joint(id, format!("J{id}"), a, &IDENTITY, b) });
        }
        doc
    }

    /// The walks grow with the number of joined parts, not with its square, whether or not they end in a tie.
    #[test]
    fn the_walks_grow_with_the_parts_joined() {
        use JointKind::{Revolute, Rigid};
        // What `n` parts are, how many ties they get, and the design.
        type Row = (&'static str, fn(usize) -> usize, fn(u64) -> Document);
        let rows: [Row; 5] = [
            (
                "in a rigid group of a hinged component",
                |_| 0,
                |n| {
                    let mut doc = design(&[&[0][..], &vec![1; n as usize]].concat(), &[(0, 1, Revolute)]);
                    let members = (2..n + 2).collect();
                    doc.assembly.rigid_groups.push(RigidGroup { id: 1, name: "Group".into(), component: 1, members });
                    doc
                },
            ),
            (
                "hinged in a row inside a hinged component",
                |_| 0,
                |n| {
                    let row = (2..n + 1).map(|o| (o, o + 1, Revolute));
                    design(&[&[0][..], &vec![1; n as usize]].concat(), &[(0, 1, Revolute)].into_iter().chain(row).collect::<Vec<_>>())
                },
            ),
            (
                "in such a row that is hinged to the component and to a part outside",
                |_| 0,
                |n| {
                    let row = (2..n + 1).map(|o| (o, o + 1, Revolute));
                    let ends = [(0, 1, Revolute), (n + 1, n + 2, Rigid), (1, 2, Revolute)];
                    design(&[&[0][..], &vec![1; n as usize], &[0]].concat(), &ends.into_iter().chain(row).collect::<Vec<_>>())
                },
            ),
            (
                "in such a row that is fixed to a part outside alone",
                |_| 1,
                |n| {
                    let row = (2..n + 1).map(|o| (o, o + 1, Revolute));
                    let ends = [(0, 1, Revolute), (n + 1, n + 2, Rigid)];
                    design(&[&[0][..], &vec![1; n as usize], &[0]].concat(), &ends.into_iter().chain(row).collect::<Vec<_>>())
                },
            ),
            (
                "each in a hinged component of its own, all fixed to one part",
                |n| n,
                |n| {
                    let parents: Vec<u64> = std::iter::once(0).chain((1..=n).flat_map(|k| [0, 2 * k])).collect();
                    let joints: Vec<_> = (1..=n).flat_map(|k| [(0, 2 * k, Revolute), (1, 2 * k + 1, Rigid)]).collect();
                    design(&parents, &joints)
                },
            ),
        ];
        for (what, ties, make) in rows {
            for n in [200, 800] {
                let doc = make(n as u64);
                let held = doc.rigid_group_joints();
                WALKED.with(|w| w.set(0));
                assert_eq!(doc.component_ties(&held).len(), ties(n), "{n} parts {what}");
                let walked = WALKED.with(Cell::get);
                assert!(walked <= 30 * n, "{walked} looked at for {n} parts {what}");
            }
        }
    }
}

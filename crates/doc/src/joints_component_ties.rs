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
        let mut order: Vec<u64> = Vec::new();
        for j in &joints {
            let (a, b) = (j.a.occurrence, j.b.occurrence);
            order.extend([a, b].into_iter().filter(|occ| nested.contains_key(occ)));
            for (occ, other) in [(a, b), (b, a)] {
                if j.kind == JointKind::Rigid {
                    let one = |o| if around.still(o) { 0 } else { o };
                    rigid.entry(one(occ)).or_default().push(one(other));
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
        // A tie joins two chains, which can then lead out of a component further out.
        loop {
            let mut seen: BTreeSet<(u64, u64)> = BTreeSet::new();
            let mut ties: Vec<(u64, u64)> = Vec::new();
            for &occ in &order {
                let Some(&(component, m)) = nested.get(&occ) else { continue };
                if seen.contains(&(component, occ)) {
                    continue;
                }
                let within = reached(&joined, occ, |o| around.inside(o, component));
                let to: Vec<u64> = within.iter().flat_map(|o| joined.get(o).into_iter().chain(fixed.get(o)).flatten().copied()).collect();
                if to.iter().all(|&o| around.inside(o, component)) {
                    continue;
                }
                let one = reached(&rigid, component, |_| true);
                let on_component = |o: u64| if around.still(o) { around.inside(o, component) || one.contains(&0) } else { one.contains(&o) };
                if to.iter().any(|&o| on_component(o)) {
                    continue;
                }
                let sources = sources.get_or_insert_with(|| super::driven_seeds(self));
                if reached(&joined, occ, |_| true).iter().any(|o| sources.contains_key(o)) {
                    continue;
                }
                seen.extend(within.iter().map(|&o| (component, o)));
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
        out.extend(joined.get(&occ).into_iter().flatten().copied().filter(|&o| through(o) && seen.insert(o)));
    }
    out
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

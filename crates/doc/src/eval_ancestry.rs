//! What a state stored in the evaluation cache keeps alive of the states before it.
//!
//! A body whose names could not be detached for the cache ([`super::detach_state_for_cache`])
//! still reaches the state its feature started from (`NamingOrigin::before`), and through that
//! state's bodies every state before it; a moved copy reaches the body it copies. The cache
//! charges a stored state for the bodies it pins that way, each solid once and none of its own.
//! Walking that chain again for every feature stored made a long timeline quadratic: on a design
//! of 5,484 features the walk was over half of opening it.
//!
//! Here each state (and each copied body) reached is worked out once: the set of solids it
//! reaches, its own included, with their bytes summed. A state's set is the union of the sets
//! of what its bodies reach plus its own solids. Solids are numbered in the order they are first
//! met, so a later state's set is an earlier one's with a few new numbers: the sets are kept in
//! blocks shared between states, and a union only touches the blocks that differ.
//!
//! The sets are kept by the address of the state (or body), next to a `Weak` to it: while the
//! `Weak` lives the address is not given to another value, and a state with a `Weak` to it is
//! never changed in place (`Arc::get_mut` refuses, `Arc::make_mut` moves it out), so the set kept
//! for an address is always that state's.

use super::{Addresses, ByAddress, ModelBody, ModelState};
use std::sync::{Arc, Weak};

/// Solids in one block of a set.
const BLOCK: usize = 4096;
const WORDS: usize = BLOCK / 64;

/// Solids numbered `k * BLOCK ..` of a set, with the bytes of those in it.
#[derive(Clone)]
struct Block {
    bits: [u64; WORDS],
    bytes: usize,
}

/// A set of solids (by number) and the bytes they hold together.
#[derive(Clone, Default)]
struct Solids {
    blocks: Vec<Option<Arc<Block>>>,
    bytes: usize,
}

impl Solids {
    fn contains(&self, n: usize) -> bool {
        self.blocks.get(n / BLOCK).and_then(Option::as_ref).is_some_and(|b| b.bits[(n % BLOCK) / 64] & (1 << (n % 64)) != 0)
    }

    fn insert(&mut self, n: usize, bytes: usize) {
        let k = n / BLOCK;
        if self.blocks.len() <= k {
            self.blocks.resize(k + 1, None);
        }
        let block = self.blocks[k].get_or_insert_with(|| Arc::new(Block { bits: [0; WORDS], bytes: 0 }));
        let (word, bit) = ((n % BLOCK) / 64, 1u64 << (n % 64));
        if block.bits[word] & bit == 0 {
            let block = Arc::make_mut(block);
            block.bits[word] |= bit;
            block.bytes = block.bytes.saturating_add(bytes);
            self.bytes = self.bytes.saturating_add(bytes);
        }
    }

    /// Adds the solids of `other`; `weights` gives each solid's bytes by its number.
    fn union(&mut self, other: &Solids, weights: &[usize]) {
        if self.blocks.len() < other.blocks.len() {
            self.blocks.resize(other.blocks.len(), None);
        }
        for (k, theirs) in other.blocks.iter().enumerate() {
            let Some(theirs) = theirs else { continue };
            if self.blocks[k].is_none() {
                self.blocks[k] = Some(theirs.clone());
                self.bytes = self.bytes.saturating_add(theirs.bytes);
                continue;
            }
            let Some(ours) = &mut self.blocks[k] else { continue };
            if Arc::ptr_eq(ours, theirs) {
                continue;
            }
            let fresh: [u64; WORDS] = std::array::from_fn(|w| theirs.bits[w] & !ours.bits[w]);
            if fresh.iter().all(|&w| w == 0) {
                continue;
            }
            let ours = Arc::make_mut(ours);
            let mut added = 0usize;
            for (w, (mine, mut new)) in ours.bits.iter_mut().zip(fresh).enumerate() {
                *mine |= new;
                while new != 0 {
                    let n = k * BLOCK + w * 64 + new.trailing_zeros() as usize;
                    added = added.saturating_add(weights.get(n).copied().unwrap_or(0));
                    new &= new - 1;
                }
            }
            ours.bytes = ours.bytes.saturating_add(added);
            self.bytes = self.bytes.saturating_add(added);
        }
    }
}

/// What a body reaches besides itself: the state its names were traced from, the body it copies.
#[derive(Clone)]
enum Reached {
    State(Arc<ModelState>),
    Copy(Arc<ModelBody>),
}

impl Reached {
    /// Keep the first occurrence of each link in body order. Many bodies can
    /// share a source, so only take a strong reference on its first visit.
    fn unique<'a>(bodies: impl Iterator<Item = &'a ModelBody>) -> Vec<Self> {
        let mut states = Addresses::default();
        let mut copies = Addresses::default();
        let mut reached = Vec::new();
        for b in bodies {
            if let Some(o) = &b.names.origin
                && states.insert(Arc::as_ptr(&o.before) as usize)
            {
                reached.push(Self::State(o.before.clone()));
            }
            if let Some(c) = b.names.copy_source()
                && copies.insert(Arc::as_ptr(c) as usize)
            {
                reached.push(Self::Copy(c.clone()));
            }
        }
        reached
    }
}

/// The solids each state and copied body reaches, worked out once (see the module comment).
#[derive(Default)]
pub(super) struct Ancestry {
    /// Each solid's number, by [`kernel::Body::solid_id`](solidcraft_kernel::Body::solid_id).
    numbers: ByAddress<usize>,
    /// Each numbered solid's bytes.
    weights: Vec<usize>,
    states: ByAddress<(Weak<ModelState>, Arc<Solids>)>,
    copies: ByAddress<(Weak<ModelBody>, Arc<Solids>)>,
    /// Sets kept after the last time those of values gone were dropped.
    kept_after_prune: usize,
}

impl std::fmt::Debug for Ancestry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ancestry")
            .field("solids", &self.weights.len())
            .field("states", &self.states.len())
            .field("copies", &self.copies.len())
            .finish()
    }
}

/// Solids numbered before the sets are all dropped and numbered again from the start, so a long
/// session does not keep the numbers of every solid it ever made.
const MOST_SOLIDS: usize = 1 << 18;

/// The bytes a body is charged: measured when made, or measured now.
fn bytes_of(b: &ModelBody) -> usize {
    if b.bytes > 0 { b.bytes } else { b.body.retained_bytes() }
}

impl Ancestry {
    /// The bytes of the solids `state` reaches through its bodies' names and copies that are
    /// not its own bodies' solids: what storing `state` keeps alive besides itself. The same
    /// number as walking the chain (`pinned_ancestor_bytes` in the tests).
    #[cfg(test)]
    pub(super) fn pinned(&mut self, state: &ModelState) -> usize {
        self.pinned_after(state, &[])
    }

    /// The cache detaches only visible bodies. Joint stock follows them in
    /// [`ModelState::retained_bodies`] and always keeps its naming links. Every
    /// solid still counts as the state's own, including the ones detached.
    pub(super) fn pinned_after(&mut self, state: &ModelState, detach: &[bool]) -> usize {
        let linked =
            state.retained_bodies().enumerate().filter_map(|(i, b)| (b.names.retains_ancestors() && detach.get(i) != Some(&true)).then_some(b));
        let reached = Reached::unique(linked);
        if reached.is_empty() {
            return 0;
        }
        let reach = self.union_of(&reached);
        // With at most two solids a repeat must match the previous one.
        // Joint stock can add a third record even with two visible bodies.
        let pair = state.bodies.len() <= 2 && !state.keeps_stock();
        let mut previous = None;
        // Only mark numbers in reach. Earlier walks can have numbered many
        // more solids than the blocks kept by this state.
        let words = self.weights.len().div_ceil(64).min(reach.blocks.len() * WORDS);
        let mut counted = if pair { Vec::new() } else { vec![0u64; words] };
        let mut bytes = reach.bytes;
        for b in state.retained_bodies() {
            if let Some(&n) = self.numbers.get(&b.body.solid_id())
                && reach.contains(n)
            {
                if pair {
                    if previous.replace(n) != Some(n) {
                        bytes = bytes.saturating_sub(self.weights[n]);
                    }
                    continue;
                }
                let bit = 1u64 << (n % 64);
                let word = &mut counted[n / 64];
                if *word & bit == 0 {
                    *word |= bit;
                    bytes = bytes.saturating_sub(self.weights[n]);
                }
            }
        }
        self.prune();
        bytes
    }

    /// The number of a solid, given one of its bodies.
    fn number(&mut self, b: &ModelBody) -> usize {
        let id = b.body.solid_id();
        let bytes = bytes_of(b);
        match self.numbers.get(&id) {
            // An address freed and given to a new solid of another size: a new number. The old
            // one is in no kept set any live state reaches (a live set's solids live).
            Some(&n) if self.weights[n] == bytes => n,
            _ => {
                let n = self.weights.len();
                self.weights.push(bytes);
                self.numbers.insert(id, n);
                n
            }
        }
    }

    fn kept(&self, r: &Reached) -> Option<&Arc<Solids>> {
        match r {
            Reached::State(s) => self.states.get(&(Arc::as_ptr(s) as usize)).map(|(_, set)| set),
            Reached::Copy(b) => self.copies.get(&(Arc::as_ptr(b) as usize)).map(|(_, set)| set),
        }
    }

    /// The union of the sets of `reached`, each worked out if not kept yet.
    fn union_of(&mut self, reached: &[Reached]) -> Solids {
        let mut sets: Vec<Arc<Solids>> = reached.iter().map(|r| self.set_of(r)).collect();
        // Start from the largest: the others mostly share its blocks.
        let Some(largest) = (0..sets.len()).max_by_key(|&k| sets[k].bytes) else { return Solids::default() };
        let mut out = (*sets.swap_remove(largest)).clone();
        for set in &sets {
            out.union(set, &self.weights);
        }
        out
    }

    /// The set of solids `root` reaches, its own included, worked out (with every set it needs)
    /// without recursion: a timeline thousands of features long is that deep.
    fn set_of(&mut self, root: &Reached) -> Arc<Solids> {
        if let Some(set) = self.kept(root) {
            return set.clone();
        }
        let mut stack: Vec<(Reached, bool)> = vec![(root.clone(), false)];
        while let Some((r, ready)) = stack.pop() {
            if self.kept(&r).is_some() {
                continue;
            }
            let bodies: Vec<&ModelBody> = match &r {
                Reached::State(s) => s.retained_bodies().collect(),
                Reached::Copy(b) => vec![&**b],
            };
            let needs = Reached::unique(bodies.iter().copied());
            // With predecessors already in the cache (the usual forward walk),
            // use these lists immediately instead of rebuilding them on a revisit.
            if !ready && needs.iter().any(|n| self.kept(n).is_none()) {
                stack.push((r.clone(), true));
                stack.extend(needs.into_iter().filter(|n| self.kept(n).is_none()).map(|n| (n, false)));
                continue;
            }
            let mut set = self.union_of(&needs);
            for b in bodies {
                let n = self.number(b);
                set.insert(n, self.weights[n]);
            }
            let set = Arc::new(set);
            match &r {
                Reached::State(s) => {
                    self.states.insert(Arc::as_ptr(s) as usize, (Arc::downgrade(s), set));
                }
                Reached::Copy(b) => {
                    self.copies.insert(Arc::as_ptr(b) as usize, (Arc::downgrade(b), set));
                }
            }
        }
        self.kept(root).cloned().unwrap_or_default()
    }

    /// Drops the sets of states and bodies gone, once there are twice as many as last time; and
    /// everything, once too many solids were numbered.
    fn prune(&mut self) {
        if self.weights.len() > MOST_SOLIDS {
            *self = Ancestry::default();
            return;
        }
        if self.states.len() + self.copies.len() > 2 * self.kept_after_prune + 1024 {
            self.states.retain(|_, (s, _)| s.strong_count() > 0);
            self.copies.retain(|_, (b, _)| b.strong_count() > 0);
            self.kept_after_prune = self.states.len() + self.copies.len();
        }
    }
}

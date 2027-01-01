//! Disjoint sets over the indices of a list ("union-find"): which things belong together when
//! they are joined pair by pair, such as faces across edges. `parent[i]` is another member of
//! `i`'s set, or `i` itself for the one that names the set, its root. A list of `n` things apart
//! is `(0..n).collect()`.
//!
//! Which root a join keeps names the set, and so can decide the order of a caller's results.
//! [`join_least`] keeps the smaller one. A caller that needs another rule looks up both roots
//! with [`root`] and writes one of them into the other's place.

/// The root of `i`'s set. Every other index on the way is pointed at the one after its next
/// (path halving), so a long chain is walked in full once and not at every call; the roots stay
/// the same. An index outside the list is its own root.
///
/// It ends for any list: where the entries make a ring, which joins never do, the halving takes
/// an index out of the ring at each step, until one is left and is the root.
pub fn root(parent: &mut [usize], mut i: usize) -> usize {
    while let Some(&up) = parent.get(i) {
        if up == i {
            break;
        }
        let above = parent.get(up).copied().unwrap_or(up);
        if let Some(slot) = parent.get_mut(i) {
            *slot = above;
        }
        i = above;
    }
    i
}

/// Joins the sets of `a` and `b` under the smaller of their roots. In a list joined only this
/// way each root is the least index of its set. Nothing is joined when the larger root is
/// outside the list.
pub fn join_least(parent: &mut [usize], a: usize, b: usize) {
    let (a, b) = (root(parent, a), root(parent, b));
    if let Some(slot) = parent.get_mut(a.max(b)) {
        *slot = a.min(b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apart(n: usize) -> Vec<usize> {
        (0..n).collect()
    }

    fn roots(parent: &mut [usize]) -> Vec<usize> {
        (0..parent.len()).map(|i| root(parent, i)).collect()
    }

    #[test]
    fn joined_sets_are_named_by_their_least_index() {
        let mut parent = apart(7);
        for (a, b) in [(5, 6), (6, 2), (4, 3), (2, 5), (1, 1)] {
            join_least(&mut parent, a, b);
        }
        assert_eq!(roots(&mut parent), [0, 1, 2, 3, 3, 2, 2]);
        join_least(&mut parent, 4, 6);
        assert_eq!(roots(&mut parent), [0, 1, 2, 2, 2, 2, 2]);
    }

    #[test]
    fn an_index_outside_the_list_is_its_own_root_and_joins_nothing() {
        let mut parent = apart(3);
        assert_eq!(root(&mut parent, 9), 9);
        join_least(&mut parent, 1, 9);
        join_least(&mut parent, 9, 1);
        assert_eq!(parent, [0, 1, 2]);
        assert_eq!(root(&mut [], 0), 0);
        // an entry that names an index outside the list
        assert_eq!(root(&mut [0, 9], 1), 9);
    }

    /// A chain of `n` is not walked in full again: counted by the entries still more than one
    /// step from the root, and by the steps a walk of every index takes.
    #[test]
    fn a_long_chain_is_walked_in_full_once() {
        let n: usize = 100_000;
        let mut parent: Vec<usize> = (0..n).map(|i| i.saturating_sub(1)).collect();
        let mut steps = 0;
        for i in (0..n).rev() {
            let mut at = i;
            while parent[at] != at {
                at = parent[parent[at]];
                steps += 1;
            }
            assert_eq!(root(&mut parent, i), 0);
        }
        // about n²/4 without the halving
        assert!(steps < 20 * n, "{steps} steps for {n} indices");
    }

    #[test]
    fn a_ring_ends() {
        for n in 2..50 {
            for start in 0..n {
                let mut parent: Vec<usize> = (0..n).map(|i| (i + 1) % n).collect();
                let r = root(&mut parent, start);
                assert!(r < n && parent[r] == r);
            }
        }
    }
}

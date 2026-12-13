//! Loose Bézier pieces sorted into the chains that run on smoothly: the pieces one curve was cut
//! into (a profile split into faces, a projected outline, a sketch spline kept as its spans)
//! found again in order, each turned the way the chain runs, so they can be joined into that
//! curve. Two pieces follow each other where their ends meet within a tolerance and their
//! tangents there agree within about a microradian, so a chain never turns a corner.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust       | Upstream |
//! |------------|----------|
//! | [`chains`] | (none)   |

use crate::math::det;

/// Bézier `pieces` (each its control points, in a plane) sorted into chains that each run on
/// smoothly: a piece follows another where its start or end lies within `tol` of the other's
/// end and leaves it the way the other arrives (their tangents within about a microradian, so
/// never round a corner), turned round where it runs the other way. Each chain is its pieces in
/// order, each with whether it runs backwards. A piece with no tangent at an end (all its points
/// one point there), or with a coordinate that is not finite, joins nothing there.
#[must_use]
pub fn chains(pieces: &[Vec<[f64; 2]>], tol: f64) -> Vec<Vec<(usize, bool)>> {
    // The end of piece `p` at its end `at_end` (its start otherwise), with the unit way out of
    // the piece there: from the nearest other control point to that end.
    fn end(p: &[[f64; 2]], at_end: bool) -> Option<([f64; 2], [f64; 2])> {
        let a = *(if at_end { p.last() } else { p.first() })?;
        let b = *(if at_end {
            p.iter().rev().find(|q| **q != a)
        } else {
            p.iter().find(|q| **q != a)
        })?;
        let d = [a[0] - b[0], a[1] - b[1]];
        let l = det::hypot(d[0], d[1]);
        let finite = a.iter().chain(b.iter()).all(|x| x.is_finite());
        (finite && l > 0.0 && l.is_finite()).then(|| (a, [d[0] / l, d[1] / l]))
    }
    // Two ends meet and run on through each other: within `tol`, their ways out opposite.
    let meet = |x: ([f64; 2], [f64; 2]), y: ([f64; 2], [f64; 2])| {
        det::hypot(x.0[0] - y.0[0], x.0[1] - y.0[1]) <= tol
            && x.1[0] * y.1[0] + x.1[1] * y.1[1] <= -(1.0 - 5e-13)
    };
    // The end of a chain member (`i`, backwards) at the chain's back (or front).
    let member_end = |(i, back): (usize, bool), at_back: bool| {
        pieces.get(i).and_then(|p| end(p, at_back != back))
    };
    let mut used = vec![false; pieces.len()];
    let mut chains = Vec::new();
    for seed in 0..pieces.len() {
        match used.get_mut(seed) {
            Some(u) if !*u => *u = true,
            _ => continue,
        }
        let mut chain = std::collections::VecDeque::from([(seed, false)]);
        for at_back in [true, false] {
            loop {
                let member = if at_back { chain.back() } else { chain.front() };
                let Some(here) = member.and_then(|m| member_end(*m, at_back)) else {
                    break;
                };
                // A free piece one of whose ends meets the chain's end here; it runs on from
                // there forwards when that end is its start (at the back) or its end (at the front).
                let next = pieces
                    .iter()
                    .zip(&used)
                    .enumerate()
                    .filter(|(_, (_, u))| !**u)
                    .find_map(|(j, (p, _))| {
                        [false, true].into_iter().find_map(|its_end| {
                            meet(here, end(p, its_end)?).then_some((j, its_end == at_back))
                        })
                    });
                let Some((j, backwards)) = next else { break };
                if let Some(u) = used.get_mut(j) {
                    *u = true;
                }
                if at_back {
                    chain.push_back((j, backwards));
                } else {
                    chain.push_front((j, backwards));
                }
            }
        }
        chains.push(chain.into_iter().collect());
    }
    chains
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Four Bézier pieces given loose: three that run on smoothly, one of them backwards and
    /// out of order, and one that leaves their end round a corner. The three make one chain in
    /// order, the backwards one turned; the corner piece is a chain of its own. A piece that is
    /// one point has no way out and stays alone too.
    #[test]
    fn bezier_chains_follow_the_pieces_that_run_on_and_stop_at_corners() {
        // A smooth run along y = 0 then curving up: a, b, c, each leaving the way the last arrives.
        let a = vec![[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [3.0, 0.0]];
        let b = vec![[3.0, 0.0], [4.0, 0.0], [5.0, 1.0], [5.0, 2.0]];
        let c = vec![[5.0, 2.0], [5.0, 3.0], [4.0, 4.0], [3.0, 4.0]];
        let back = |p: &Vec<[f64; 2]>| p.iter().rev().copied().collect::<Vec<_>>();
        // Round a corner at a's start: it leaves along y, a arrives there along x.
        let corner = vec![[0.0, 0.0], [0.0, 1.0], [0.0, 2.0], [0.0, 3.0]];
        let point = vec![[9.0, 9.0]; 4];
        let pieces = vec![c.clone(), corner, back(&b), a, point];
        let mut found = chains(&pieces, 1e-9);
        found.sort();
        assert_eq!(
            found,
            vec![
                vec![(1, false)],
                vec![(3, false), (2, true), (0, false)],
                vec![(4, false)]
            ],
            "{found:?}"
        );
        // Ends a little apart, within the tolerance, still meet; past it they do not.
        let mut c_off = c;
        c_off[0] = [5.0, 2.0 + 1e-7];
        c_off[1] = [5.0, 3.0 + 1e-7];
        assert_eq!(
            chains(&[b.clone(), c_off.clone()], 1e-6),
            vec![vec![(0, false), (1, false)]]
        );
        assert_eq!(chains(&[b, c_off], 1e-9).len(), 2);
    }
}

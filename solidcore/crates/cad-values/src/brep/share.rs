//! Holding a record's unchanged geometry once with the records it was made from.
//!
//! An operation gives its result as a record of its own, with every face's spline form and every
//! pcurve written out again though most are the operand's to the bit.
//! [`Brep::share_geometry_with`] swaps those for the operand's own values. Only values equal to
//! the bit are swapped (`-0.0` is not `0.0` here, as it is to `==`), so the record reads, compares
//! and saves exactly as before.

use std::collections::HashMap;

use super::{Brep, Curve, Curve2, Loop, Shared, Surface};

/// A spline read as its kind, the lengths of its lists and the bits of its numbers.
trait Bits {
    /// Gives every word of the value to `word`, in order, the lengths included. `false`: not a
    /// spline, so it is not shared (its numbers are inline and few, or it is a definition).
    fn words(&self, word: &mut impl FnMut(u64)) -> bool;
}

fn numbers<const N: usize>(list: &[[f64; N]], word: &mut impl FnMut(u64)) {
    word(list.len() as u64);
    for x in list.iter().flatten() {
        word(x.to_bits());
    }
}

fn knots(list: &[f64], word: &mut impl FnMut(u64)) {
    word(list.len() as u64);
    for x in list {
        word(x.to_bits());
    }
}

fn net<const N: usize>(rows: &[Vec<[f64; N]>], word: &mut impl FnMut(u64)) {
    word(rows.len() as u64);
    for row in rows {
        numbers(row, word);
    }
}

impl Bits for Curve2 {
    fn words(&self, word: &mut impl FnMut(u64)) -> bool {
        match self {
            Curve2::Spline { knots: k, points } => {
                word(0);
                knots(k, word);
                numbers(points, word);
            }
            Curve2::RationalSpline {
                knots: k,
                homogeneous,
            } => {
                word(1);
                knots(k, word);
                numbers(homogeneous, word);
            }
        }
        true
    }
}

impl Bits for Curve {
    fn words(&self, word: &mut impl FnMut(u64)) -> bool {
        match self {
            Curve::Spline { knots: k, points } => {
                word(0);
                knots(k, word);
                numbers(points, word);
                true
            }
            Curve::RationalSpline {
                knots: k,
                homogeneous,
            } => {
                word(1);
                knots(k, word);
                numbers(homogeneous, word);
                true
            }
            _ => false,
        }
    }
}

impl Bits for Surface {
    fn words(&self, word: &mut impl FnMut(u64)) -> bool {
        match self {
            Surface::Spline {
                u_knots,
                v_knots,
                points,
            } => {
                word(0);
                knots(u_knots, word);
                knots(v_knots, word);
                net(points, word);
                true
            }
            Surface::RationalSpline {
                u_knots,
                v_knots,
                homogeneous,
            } => {
                word(1);
                knots(u_knots, word);
                knots(v_knots, word);
                net(homogeneous, word);
                true
            }
            _ => false,
        }
    }
}

/// The values of one kind that can be shared, by the hash of their bits.
struct Pool<'a, T>(HashMap<u64, Vec<&'a Shared<T>>>);

/// The hash of a value's words; `None`: not a spline. It only finds candidates, each then compared
/// to the bit, and every number of a body goes through it at every step, so it mixes a word with
/// one multiplication (by 2^64 over the golden ratio, odd) instead of taking the standard hasher.
fn hashed<T: Bits>(value: &T) -> Option<u64> {
    let mut hash = 0_u64;
    value
        .words(&mut |w| hash = (hash.rotate_left(5) ^ w).wrapping_mul(0x9e37_79b9_7f4a_7c15))
        .then_some(hash)
}

/// Whether two values are equal to the bit. The words of `a` are listed in `scratch`.
fn identical<T: Bits>(a: &T, b: &T, scratch: &mut Vec<u64>) -> bool {
    scratch.clear();
    if !a.words(&mut |w| scratch.push(w)) {
        return false;
    }
    let (mut at, mut same) = (0, true);
    let spline = b.words(&mut |w| {
        same &= scratch.get(at) == Some(&w);
        at += 1;
    });
    spline && same && at == scratch.len()
}

impl<'a, T: Bits> Pool<'a, T> {
    fn new(values: impl Iterator<Item = &'a Shared<T>>) -> Self {
        let mut pool: HashMap<u64, Vec<&'a Shared<T>>> = HashMap::new();
        let mut scratch = Vec::new();
        for value in values {
            if let Some(hash) = hashed(&**value) {
                // Of values equal to the bit one is enough: the walls of a thousand like holes have
                // the same pcurves, each with an allocation of its own in a body just read.
                let held = pool.entry(hash).or_default();
                let known = |h: &&Shared<T>, scratch: &mut Vec<u64>| {
                    Shared::same(h, value) || identical(&***h, &**value, scratch)
                };
                if !held.iter().any(|h| known(h, &mut scratch)) {
                    held.push(value);
                }
            }
        }
        Pool(pool)
    }

    /// Puts the pool's value in the place of an equal one.
    fn share(&self, value: &mut Shared<T>, scratch: &mut Vec<u64>) {
        let Some(held) = hashed(&**value).and_then(|hash| self.0.get(&hash)) else {
            return;
        };
        if let Some(same) = held.iter().find(|h| identical(&****h, &**value, scratch)) {
            *value = Shared::clone(same);
        }
    }
}

/// Most values with one hash a [`HeldGeometry`] compares a value with. Values that differ seldom
/// have the same hash, unless a file was made so that they do: it then shares less, and reading it
/// takes no longer.
const SAME_HASH: usize = 8;

/// The spline forms and pcurves of many records, each value held once ([`HeldGeometry::hold`]).
///
/// A part placed many times has the same pcurves in every copy, to the bit: a rigid motion moves
/// its points and leaves its parameters. Records read one by one from a file each have their own.
#[derive(Debug, Default)]
pub struct HeldGeometry {
    surfaces: Held<Surface>,
    curves: Held<Curve>,
    traces: Held<Curve2>,
}

/// The values of one kind held so far, by the hash of their bits.
#[derive(Debug)]
struct Held<T>(HashMap<u64, Vec<Shared<T>>>);

impl<T> Default for Held<T> {
    fn default() -> Self {
        Held(HashMap::new())
    }
}

impl<T: Bits> Held<T> {
    /// Puts the value held already in the place of an equal one and says so, or holds this one.
    fn hold(&mut self, value: &mut Shared<T>, scratch: &mut Vec<u64>) -> bool {
        let Some(hash) = hashed(&**value) else {
            return false;
        };
        let held = self.0.entry(hash).or_default();
        if held.iter().any(|h| Shared::same(h, value)) {
            return false;
        }
        if let Some(same) = held.iter().find(|h| identical(&***h, &**value, scratch)) {
            *value = Shared::clone(same);
            return true;
        }
        if held.len() < SAME_HASH {
            held.push(Shared::clone(value));
        }
        false
    }
}

impl HeldGeometry {
    /// Has `brep` hold the spline forms and pcurves it has in common with the records given
    /// before it, or twice itself, once with them. Returns how many copies of its own it let go.
    /// The record's value does not change.
    pub fn hold(&mut self, brep: &mut Brep) -> usize {
        let mut scratch = Vec::new();
        let mut let_go = 0;
        for face in &mut brep.faces {
            if let Some(form) = &mut face.nurbs {
                let_go += usize::from(self.surfaces.hold(form, &mut scratch));
            }
            for l in &mut face.loops {
                if let Loop::Edges { edges } = l {
                    for used in edges {
                        let_go += usize::from(self.traces.hold(&mut used.pcurve, &mut scratch));
                    }
                }
            }
        }
        for form in brep.edges.iter_mut().filter_map(|e| e.nurbs.as_mut()) {
            let_go += usize::from(self.curves.hold(form, &mut scratch));
        }
        let_go
    }
}

fn pcurves(brep: &Brep) -> impl Iterator<Item = &Shared<Curve2>> {
    let uses = brep.faces.iter().flat_map(|f| &f.loops);
    uses.filter_map(|l| match l {
        Loop::Edges { edges } => Some(edges),
        Loop::Vertex { .. } => None,
    })
    .flatten()
    .map(|u| &u.pcurve)
}

impl Brep {
    /// Holds the spline forms and pcurves this record has in common with `sources`, to the bit,
    /// once with them instead of in copies of its own. The record's value does not change.
    pub fn share_geometry_with(&mut self, sources: &[&Brep]) {
        let surfaces = Pool::new(
            sources
                .iter()
                .flat_map(|s| &s.faces)
                .filter_map(|f| f.nurbs.as_ref()),
        );
        let curves = Pool::new(
            sources
                .iter()
                .flat_map(|s| &s.edges)
                .filter_map(|e| e.nurbs.as_ref()),
        );
        let traces = Pool::new(sources.iter().flat_map(|s| pcurves(s)));
        let mut scratch = Vec::new();
        for face in &mut self.faces {
            if let Some(form) = &mut face.nurbs {
                surfaces.share(form, &mut scratch);
            }
            for l in &mut face.loops {
                if let Loop::Edges { edges } = l {
                    for used in edges {
                        traces.share(&mut used.pcurve, &mut scratch);
                    }
                }
            }
        }
        for form in self.edges.iter_mut().filter_map(|e| e.nurbs.as_mut()) {
            curves.share(form, &mut scratch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(x: f64) -> Curve2 {
        Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[x, 0.0], [1.0, 2.0]],
        }
    }

    fn shared(source: Curve2, value: Curve2) -> bool {
        let (source, mut value) = (Shared::from(source), Shared::from(value));
        let before = format!("{value:?}");
        Pool::new([&source].into_iter()).share(&mut value, &mut Vec::new());
        assert_eq!(format!("{value:?}"), before);
        Shared::same(&source, &value)
    }

    #[test]
    fn only_values_equal_to_the_bit_are_shared() {
        assert!(shared(line(0.5), line(0.5)));
        assert!(shared(line(f64::NAN), line(f64::NAN)));
        assert!(!shared(line(0.5), line(0.5_f64.next_up())));
        // Equal to `==`, yet saved differently.
        assert!(!shared(line(0.0), line(-0.0)));
        // The same numbers in lists of other lengths, or of another kind.
        let split = Curve2::Spline {
            knots: vec![0.0, 0.0],
            points: vec![[1.0, 1.0], [0.5, 0.0], [1.0, 2.0]],
        };
        assert!(!shared(line(0.5), split));
    }

    #[test]
    fn values_equal_to_the_bit_are_held_once() {
        let values: Vec<_> = [0.5, 0.5, 0.5, 0.25].map(|x| Shared::from(line(x))).into();
        let pool = Pool::new(values.iter());
        assert_eq!(pool.0.values().map(Vec::len).sum::<usize>(), 2);
    }

    /// Four values, two of them equal to the bit and one equal only to `==`: one copy is let go,
    /// and a value held already is not counted again.
    #[test]
    fn values_of_many_records_are_held_once() {
        let mut held = Held::default();
        let mut values = [0.0, 0.5, -0.0, 0.5].map(|x| Shared::from(line(x)));
        let mut hold = |v: &mut Shared<Curve2>| held.hold(v, &mut Vec::new());
        assert_eq!(
            values.each_mut().map(&mut hold),
            [false, false, false, true]
        );
        assert_eq!(values.each_mut().map(&mut hold), [false; 4]);
        assert!(Shared::same(&values[1], &values[3]));
        assert!(!Shared::same(&values[0], &values[2]));
        let Curve2::Spline { points, .. } = &*values[2] else {
            panic!("a line is a spline");
        };
        assert!(points[0][0].is_sign_negative());
    }

    /// Values a file made to have one hash are compared with [`SAME_HASH`] of them at most.
    #[test]
    fn values_with_one_hash_are_held_up_to_a_limit() {
        let mut held = Held::default();
        let hash = hashed(&line(0.5)).unwrap();
        let others = (1_u32..)
            .take(SAME_HASH)
            .map(|i| Shared::from(line(f64::from(i))));
        held.0.insert(hash, others.collect());
        for _ in 0..2 {
            let mut value = Shared::from(line(0.5));
            assert!(!held.hold(&mut value, &mut Vec::new()));
            assert_eq!(*value, line(0.5));
        }
        assert_eq!(held.0[&hash].len(), SAME_HASH);
    }

    #[test]
    fn changing_a_shared_value_leaves_the_other_holder_alone() {
        let source = Shared::from(line(0.5));
        let mut value = source.clone();
        if let Curve2::Spline { points, .. } = &mut *value {
            points[0][0] = 9.0;
        }
        assert_eq!(*source, line(0.5));
        assert_eq!(*value, line(9.0));
    }
}

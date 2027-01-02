//! The bodies two states of a model do not share, from one feature to the next.
//!
//! A state holds every body of the design, and shares with the state before it those its feature
//! left alone (#27041). What follows the timeline to see what each feature did needs only the
//! others: reading every body of every state costs features x bodies, seconds in a big design.

use std::collections::HashMap;

use solidcraft_doc::{ModelBody, ModelState};

/// Goes along the states of a model, each given once and in order.
#[derive(Default)]
pub(crate) struct BodiesApart<'a> {
    /// How many bodies of the last state have each name, and how many names more than one has.
    named: HashMap<&'a str, usize>,
    doubled: usize,
}

impl<'a> BodiesApart<'a> {
    /// The bodies of `before` and of `after` that the two do not share, each in its state's order.
    /// `before` is the state given last, an empty one at first. What is left out is in both, the
    /// same in everything, and no body given here has its name. Where a state has two bodies of
    /// one name that can't be said, and every body of both is given.
    pub(crate) fn step(&mut self, before: &'a ModelState, after: &'a ModelState) -> (Vec<&'a ModelBody>, Vec<&'a ModelBody>) {
        let was: Vec<_> = before.bodies.apart_from(&after.bodies).map(|(_, b)| b).collect();
        let now: Vec<_> = after.bodies.apart_from(&before.bodies).map(|(_, b)| b).collect();
        let doubled_before = self.doubled > 0;
        for b in &was {
            if let Some(n) = self.named.get_mut(b.name.as_str()) {
                *n = n.saturating_sub(1);
                self.doubled -= usize::from(*n == 1);
            }
        }
        for b in &now {
            let n = self.named.entry(&b.name).or_default();
            *n += 1;
            self.doubled += usize::from(*n == 2);
        }
        if doubled_before || self.doubled > 0 {
            return (before.bodies.iter().collect(), after.bodies.iter().collect());
        }
        (was, now)
    }
}

//! The result rules a feature is made by. A change to the kernel that gives another result for the
//! same input can be a [`Rule`]: a feature made since saves its name, and one saved before goes on
//! being built the way it was, also when it is rebuilt or edited. The evaluator holds the rules of
//! the feature it builds on its thread ([`hold`]), the threads a kernel starts take them from there
//! ([`current`]), and the code a rule chooses between asks [`has`]. With none held every rule
//! holds, so a direct call of the kernel has the results of this build.

use std::cell::Cell;
use std::marker::PhantomData;

/// A change of results that features made before it don't take. Its name is saved in designs: never
/// change or reuse one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// A flat face that cuts reaches as far as it is long, whatever the scale of its body (#41906).
    FlatToolReach,
    /// A curved sheet is extended along the lines of its surface (#37142), and a geodesic on a face
    /// that starts a rounding off a knot line reads the face it runs into: extensions, insets and
    /// offset curves (#37166).
    ExtendAlongLines,
    /// Of several edges extended, each after the first is the one its point picked on the sheet as it
    /// was, wherever those before it moved it (#37052, in 0.76.0).
    ExtendFollowsEdges,
}

impl Rule {
    /// Every rule.
    pub const ALL: [Rule; 3] = [Rule::FlatToolReach, Rule::ExtendAlongLines, Rule::ExtendFollowsEdges];

    /// The name a design saves.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Rule::FlatToolReach => "flat_tool_reach",
            Rule::ExtendAlongLines => "extend_along_lines",
            Rule::ExtendFollowsEdges => "extend_follows_edges",
        }
    }

    fn bit(self) -> u32 {
        match self {
            Rule::FlatToolReach => 1,
            Rule::ExtendAlongLines => 1 << 1,
            Rule::ExtendFollowsEdges => 1 << 2,
        }
    }
}

/// A set of rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules(u32);

impl Rules {
    /// Every rule: the results of this build.
    pub const ALL: Rules = Rules(u32::MAX);

    /// Whether `rule` is one of them.
    #[must_use]
    pub fn has(self, rule: Rule) -> bool {
        self.0 & rule.bit() != 0
    }

    /// These and `rule`.
    #[must_use]
    pub fn with(self, rule: Rule) -> Rules {
        Rules(self.0 | rule.bit())
    }

    /// These but `rule`: for what saves by itself whether it goes by the rule.
    #[must_use]
    pub fn without(self, rule: Rule) -> Rules {
        Rules(self.0 & !rule.bit())
    }
}

impl FromIterator<Rule> for Rules {
    fn from_iter<I: IntoIterator<Item = Rule>>(rules: I) -> Self {
        Rules(rules.into_iter().fold(0, |set, rule| set | rule.bit()))
    }
}

thread_local! {
    static CURRENT: Cell<Rules> = const { Cell::new(Rules::ALL) };
}

/// Whether what this thread builds goes by `rule`: the one question the code behind a rule asks.
#[must_use]
pub fn has(rule: Rule) -> bool {
    current().has(rule)
}

/// The rules this thread builds by, for the threads a kernel starts.
#[must_use]
pub fn current() -> Rules {
    CURRENT.with(Cell::get)
}

/// The rules a thread builds by until this is dropped, when it has the ones from before ([`hold`]).
#[must_use = "the rules hold only while this is kept"]
#[derive(Debug)]
pub struct Held {
    before: Rules,
    /// Held by the thread it sets.
    _thread: PhantomData<*const ()>,
}

impl Drop for Held {
    fn drop(&mut self) {
        CURRENT.with(|c| c.set(self.before));
    }
}

/// This thread builds by `rules` until the returned value is dropped.
pub fn hold(rules: Rules) -> Held {
    Held { before: CURRENT.with(|c| c.replace(rules)), _thread: PhantomData }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_hold_until_dropped_and_all_hold_where_none_is_held() {
        assert!(Rule::ALL.into_iter().all(has));
        {
            let _one = hold([Rule::FlatToolReach].into_iter().collect());
            assert!(has(Rule::FlatToolReach) && !has(Rule::ExtendAlongLines));
            {
                let _other = hold([Rule::ExtendAlongLines].into_iter().collect());
                assert!(!has(Rule::FlatToolReach) && has(Rule::ExtendAlongLines));
                assert_eq!(current().with(Rule::FlatToolReach).with(Rule::ExtendFollowsEdges), Rule::ALL.into_iter().collect());
            }
            assert!(has(Rule::FlatToolReach) && !has(Rule::ExtendAlongLines));
        }
        assert_eq!(current(), Rules::ALL);
        let one = Rules::ALL.without(Rule::ExtendAlongLines);
        assert!(one.has(Rule::FlatToolReach) && !one.has(Rule::ExtendAlongLines));
        assert_eq!(one.with(Rule::ExtendAlongLines), Rules::ALL);
    }

    #[test]
    fn every_rule_has_a_name_and_a_bit_of_its_own() {
        for (i, a) in Rule::ALL.into_iter().enumerate() {
            for b in Rule::ALL.into_iter().skip(i + 1) {
                assert!(a.name() != b.name() && a.bit() & b.bit() == 0, "{a:?} {b:?}");
            }
        }
    }
}

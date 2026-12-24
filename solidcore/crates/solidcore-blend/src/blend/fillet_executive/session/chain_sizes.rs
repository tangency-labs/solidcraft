//! How a chamfer of two distances is held along a chain with no edge between planes, where one
//! pair of offsets for all of it would make a part of it another size (solidcraft#38782).
//!
//! Such a chain took the offsets of its narrowest wedge. They hold the size on the edges of that
//! wedge alone: at an end 43 degrees off square the straight edge beside an arc came out at 0.11 of
//! its size, and where the straight edge has the narrowest wedge, a square end at 0.6. Held at every
//! station ([`ChamferDefinition::at_every_station`]) the setbacks are the same all along, but they
//! are measured from where the faces' tangent planes at the feet meet. Beside a face that bends
//! that is not the edge: on an arc of radius `R` it moves the distance on the other face by about
//! `d_2^2 / 2R`, little for equal distances and more than the whole of a short one beside a long
//! one. So the chain is held at the setbacks that put the feet at the distances asked on its
//! longest edge with one section all along ([`chamfer_section::held_setbacks`]), and what they make
//! of the others is measured and bounded ([`FAR_FROM_THE_SIZE`]).
//!
//! Not upstream (solidcore's). No recursion.

use super::two_offsets::{apart, offsets_at, NEAR_THE_SIZE};
use crate::blend::chamfer_section;
use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};

/// How far, as a part of the distance asked, the chamfer of a held chain may be off on an edge
/// other than the one its setbacks are taken from: a tenth, where a chamfer that comes out narrow
/// is told of (`NARROW_RIM`). Past it the chamfer is refused.
pub(super) const FAR_FROM_THE_SIZE: f64 = 0.1;

/// One edge of the chain.
pub(super) struct Member {
    /// Its place among the blend's edges.
    pub(super) index: usize,
    /// Its wedge, and where it is not `steady` those at its ends and where it is narrowest too.
    pub(super) wedges: Vec<f64>,
    /// Whether it has one wedge all along it.
    pub(super) steady: bool,
    /// How far its faces bend towards each other, the first size's face first; 0 where not
    /// `steady`, whose section changes along it.
    pub(super) bends: [f64; 2],
    /// Its length, roughly.
    pub(super) length: f64,
}

/// How the chain is chamfered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Plan {
    /// With its one pair of offsets; `narrow` is the least distance that leaves, and the one
    /// asked there.
    OneOffset { narrow: Option<[f64; 2]> },
    /// Held at every station at the setbacks `at`. `needed` where one pair of offsets would make that
    /// longest edge another size, so it cannot stand in.
    Held { at: [f64; 2], needed: bool },
    /// `needed`, but the chain is not all one chamfer: each edge has the pair of offsets of its own
    /// wedge, which build only where they meet.
    EachItsOwn,
    /// `needed`, but at the edge `index` (its place among the blend's) the wedge is so sharp that two
    /// distances this unequal have an offset of 0 or less, which no station holds.
    TooSharp { index: usize },
    /// `needed`, but held the chamfer is further than [`FAR_FROM_THE_SIZE`] off on another edge than
    /// `index`, the one the setbacks are taken from. `fits` is the largest factor of the distances
    /// found to keep within it.
    TooFar { index: usize, fits: Option<f64> },
}

/// How far, as a part of the distance asked, the further off of `made` is; infinite for `None`.
fn off(made: Option<[f64; 2]>, asked: [f64; 2]) -> f64 {
    made.map_or(f64::INFINITY, |made| {
        made.iter()
            .zip(asked)
            .map(|(made, asked)| (made - asked).abs() / asked)
            .fold(0.0, f64::max)
    })
}

/// The distances the offsets `r` make at the wedge `w` between straight sections.
fn straight(r: [f64; 2], w: f64) -> Option<[f64; 2]> {
    ChamferDefinition::of_offsets(r, w)
        .ok()
        .map(|c| c.setbacks())
}

impl Member {
    /// The distances the offsets `r` make at each of its wedges.
    fn made_by(&self, r: [f64; 2]) -> impl Iterator<Item = Option<[f64; 2]>> + '_ {
        self.wedges.iter().map(move |&w| {
            if self.steady {
                chamfer_section::distances_of(w, self.bends, r)
            } else {
                straight(r, w)
            }
        })
    }

    /// The distances it has held at the setbacks `at`.
    fn held(&self, at: [f64; 2]) -> impl Iterator<Item = Option<[f64; 2]>> + '_ {
        self.wedges.iter().map(move |&w| {
            if self.steady {
                chamfer_section::distances_held(w, self.bends, at)
            } else {
                Some(at)
            }
        })
    }

    /// The offsets of the distances `d` at each of its wedges.
    fn offsets(&self, d: [f64; 2]) -> impl Iterator<Item = Option<[f64; 2]>> + '_ {
        self.wedges
            .iter()
            .map(move |&w| offsets_at(ChamferSize::Distances(d), w))
    }
}

/// The chain of `members` held at the setbacks that put the feet of the distances `asked` in their
/// places on its edge `longest`: those setbacks, and how far off, as a part of the distance asked,
/// the chamfer then is where it is furthest off. `None` where an edge has no positive offsets for
/// them.
fn held(members: &[Member], longest: &Member, asked: [f64; 2]) -> Option<([f64; 2], f64)> {
    let &w = longest.wedges.first()?;
    let at = chamfer_section::held_setbacks(w, longest.bends, asked)?;
    first_too_sharp(members, at).is_none().then(|| {
        let worst = members
            .iter()
            .flat_map(|m| m.held(at))
            .map(|made| off(made, asked))
            .fold(0.0, f64::max);
        (at, worst)
    })
}

/// The first edge with a wedge at which the setbacks `d` do not have two positive offsets.
fn first_too_sharp(members: &[Member], d: [f64; 2]) -> Option<usize> {
    members
        .iter()
        .find(|m| {
            m.offsets(d)
                .any(|r| !r.is_some_and(|[r1, r2]| r1 > 0.0 && r2 > 0.0))
        })
        .map(|m| m.index)
}

/// The largest factor of the distances `asked` found at which the chain held is within
/// [`FAR_FROM_THE_SIZE`]: how far off it is grows about as the distances do.
fn largest_held(members: &[Member], longest: &Member, asked: [f64; 2]) -> Option<f64> {
    const TURNS: usize = 32;
    let mut factor = 1.0;
    for _ in 0..TURNS {
        let worst = held(members, longest, asked.map(|d| factor * d)).map(|(_, worst)| worst);
        match worst {
            Some(worst) if worst <= FAR_FROM_THE_SIZE => return Some(factor),
            // just under, so that the next turn is within
            Some(worst) => factor *= (0.99 * FAR_FROM_THE_SIZE / worst).max(0.5),
            None => factor *= 0.5,
        }
    }
    None
}

/// How the chain of `members` is chamfered with the distances `asked`, where its one pair of
/// offsets is `one`. Two pairs within `tol` of each other are the same. `one_chamfer` is whether the
/// members are all the chain has: no edge of it has another size. `only_needed` keeps the one pair
/// of offsets wherever it may stand in: a blend tried again after the held one failed.
///
/// Only a chain that has an edge with one section all along it is held here. The longest such edge's
/// size is never given up for another edge's: where the offsets of another wedge take it more than
/// [`NEAR_THE_SIZE`] off, the chain is held or refused. Else the chain is held only where that
/// brings its worst distance nearer to the one asked, and may still be built as before.
pub(super) fn plan(
    members: &[Member],
    asked: [f64; 2],
    one: [f64; 2],
    tol: f64,
    one_chamfer: bool,
    only_needed: bool,
) -> Plan {
    let steady = || members.iter().filter(|m| m.steady);
    let nothing_to_say = Plan::OneOffset { narrow: None };
    let Some(longest) = steady().max_by(|a, b| a.length.total_cmp(&b.length)) else {
        return nothing_to_say;
    };
    let another = steady().any(|m| {
        m.offsets(asked)
            .any(|own| own.is_none_or(|own| apart(own, one, tol)))
    });
    // how far off the wedge alone puts an edge, its faces read as flat across it
    let by_wedge = |m: &Member| {
        m.wedges
            .iter()
            .map(|&w| off(straight(one, w), asked))
            .fold(0.0, f64::max)
    };
    if !another && members.iter().all(|m| by_wedge(m) <= NEAR_THE_SIZE) {
        return nothing_to_say;
    }
    let worst = |m: &Member| {
        m.made_by(one)
            .map(|made| off(made, asked))
            .fold(0.0, f64::max)
    };
    let with_one = members.iter().map(worst).fold(0.0, f64::max);
    // An edge measured at its own wedge has the size a chain of such edges alone may have: what a
    // face that bends then takes it off is no fault of the chain's.
    let needed = worst(longest).min(by_wedge(longest)) > NEAR_THE_SIZE;
    let made = held(members, longest, asked);
    match made {
        Some((at, worst))
            if one_chamfer
                && worst <= FAR_FROM_THE_SIZE
                && (needed || (worst < with_one && !only_needed)) =>
        {
            Plan::Held { at, needed }
        }
        _ if !needed => Plan::OneOffset {
            narrow: narrowest(members, asked, one),
        },
        _ if !one_chamfer => Plan::EachItsOwn,
        _ => match first_too_sharp(members, asked) {
            Some(index) => Plan::TooSharp { index },
            None => Plan::TooFar {
                index: longest.index,
                fits: largest_held(members, longest, asked),
            },
        },
    }
}

/// The least distance, as a part of the one asked, that the offsets `one` make on the chain of
/// `members`, its faces read as flat across it, and the one asked there.
fn narrowest(members: &[Member], asked: [f64; 2], one: [f64; 2]) -> Option<[f64; 2]> {
    members
        .iter()
        .flat_map(|m| &m.wedges)
        .filter_map(|&w| straight(one, w))
        .flat_map(|made| made.into_iter().zip(asked))
        .map(|(made, asked)| [made, asked])
        .min_by(|[a, x], [b, y]| (a * y).total_cmp(&(b * x)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::math::{det, PI};

    /// The straight edge beside an arc of radius `radius` over 8, `out` 1 where it bulges and -1
    /// where it bends in, running on into an end of wedge `end`; and the offsets of `d` at the
    /// narrower of the two wedges.
    fn chain(radius: f64, out: f64, end: f64, d: [f64; 2]) -> (Vec<Member>, [f64; 2]) {
        let wedge = 0.5 * PI + out * det::asin(4.0 / radius);
        let edge = |index, w, bends, length| Member {
            index,
            wedges: vec![w],
            steady: true,
            bends,
            length,
        };
        let one = offsets_at(ChamferSize::Distances(d), wedge.min(end)).unwrap();
        let members = vec![
            edge(4, wedge, [0.0, out / radius], 60.0),
            edge(7, end, [0.0; 2], 8.0),
        ];
        (members, one)
    }

    /// The side bulges out 0.5 over 8: `R` = 16.25, 104.25 degrees at the top, and a square end. For
    /// 0.384 the tangent at the arc's foot has turned by `t = 2 asin(0.192 / 16.25)`, and meets the
    /// top's plane `0.384 sin(t / 2) / sin(w - t)` = 0.0047 past the edge: 1.2 % of the distance.
    /// For 0.2 x 2 that is 0.124, 62 % of the 0.2: too far off on the end, and it falls as the
    /// distances do, to 10 % at 0.158 of them.
    #[test]
    fn a_held_chain_has_its_size_on_its_longest_edge_or_is_refused_with_what_fits() {
        let d = [0.384; 2];
        let (members, one) = chain(16.25, 1.0, 0.5 * PI, d);
        let Plan::Held { at, needed: true } = plan(&members, d, one, 1e-6, true, false) else {
            panic!("0.384 is not held");
        };
        assert!((at[0] - 0.3887).abs() < 1e-4, "{at:?}");
        // still held where one offset is tried, which makes it 0.6 of the size
        let again = plan(&members, d, one, 1e-6, true, true);
        assert!(matches!(again, Plan::Held { needed: true, .. }));
        let d = [0.2, 2.0];
        let (members, one) = chain(16.25, 1.0, 0.5 * PI, d);
        let made = plan(&members, d, one, 1e-6, true, false);
        let Plan::TooFar {
            index: 4,
            fits: Some(fits),
        } = made
        else {
            panic!("0.2 x 2: {made:?}");
        };
        assert!((0.15..0.158).contains(&fits), "{fits}");
        let d = d.map(|d| fits * d);
        let (members, one) = chain(16.25, 1.0, 0.5 * PI, d);
        let made = plan(&members, d, one, 1e-6, true, false);
        assert!(matches!(made, Plan::Held { .. }), "{made:?}");
    }

    /// The side bends in: 75.75 degrees at the top, the chain's narrowest wedge, whose offsets
    /// leave `tan(75.75 / 2)` = 0.778 of the distance on the square end. The straight edge has its
    /// size with them, so they may stand in where the held chain does not build,
    /// and what is left narrow is said.
    #[test]
    fn an_end_wider_than_the_straight_edge_is_held_too_or_told_of() {
        let d = [0.05; 2];
        let (members, one) = chain(16.25, -1.0, 0.5 * PI, d);
        let made = plan(&members, d, one, 1e-6, true, false);
        assert!(matches!(made, Plan::Held { needed: false, .. }), "{made:?}");
        let made = plan(&members, d, one, 1e-6, true, true);
        let Plan::OneOffset {
            narrow: Some([width, asked]),
        } = made
        else {
            panic!("{made:?}");
        };
        assert!((width / asked - 0.778).abs() < 1e-3, "{width}");
    }

    /// 0.4 x 0.2 has no positive offset at a wedge under 60 degrees (0.2 - 0.4 cos w): such an end
    /// is named, as no smaller chamfer of these proportions fits it either. A chain with another
    /// size on it is left to its edges' own offsets.
    #[test]
    fn distances_too_unequal_for_a_sharp_end_are_refused_there() {
        let d = [0.4, 0.2];
        let (members, one) = chain(16.25, 1.0, PI / 3.1, d);
        let made = plan(&members, d, one, 1e-6, true, false);
        assert_eq!(made, Plan::TooSharp { index: 7 });
        let made = plan(&members, d, one, 1e-6, false, false);
        assert_eq!(made, Plan::EachItsOwn);
    }
}

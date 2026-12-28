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
//! longest edge with one wedge all along ([`chamfer_section::held_setbacks`]), and what they make
//! of the others is measured and bounded ([`HELD_NEAR_THE_SIZE`]). An edge whose wedge varies is
//! measured as if its faces were flat across it.
//!
//! One offset that is within [`FAR_FROM_THE_SIZE`] on every edge is never given up for a
//! refusal: it stands where the held chain is further off, or does not build. So it does on a chain
//! that turns a little from one edge into the next, however far off it is: held chamfers seldom
//! close up over a kink. And so on one that runs on into a round whose net is not near enough to the
//! round for a held chamfer to be built on it: none is, at any size.
//!
//! Not upstream (solidcore's). No recursion.

use std::cmp::Ordering;

use super::two_offsets::{apart, offsets_at, NEAR_THE_SIZE as HELD_NEAR_THE_SIZE};
use crate::blend::chamfer_section;
use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};

/// How far, as a part of the distance asked, one offset may take a chain's longest edge from its size
/// before the chain is held instead. Nothing is refused for this alone (that is
/// [`FAR_FROM_THE_SIZE`]).
const NEAR_THE_SIZE: f64 = 0.01;

/// How far, as a part of the distance asked, one offset may be off on any edge and still stand in
/// where the chain cannot be held within [`HELD_NEAR_THE_SIZE`] of its size on the edges other than
/// the one its setbacks are taken from: a tenth, past which a chamfer that comes out narrow is told of
/// (`NARROW_RIM`). Past it the chamfer is refused. So it is for a straight edge beside a curved face
/// on a chain with an edge between planes, whose offsets the one is taken from (#37207).
pub(super) const FAR_FROM_THE_SIZE: f64 = 0.1;

/// One edge of the chain.
pub(super) struct Member {
    /// Its place among the blend's edges.
    pub(super) index: usize,
    /// Its wedge, and where it is not `steady` those at its ends and where it is narrowest too.
    pub(super) wedges: Vec<f64>,
    /// Whether it has one wedge all along it.
    pub(super) steady: bool,
    /// How far its faces bend towards each other at its middle, the first size's face first; 0
    /// where not `steady`, whose section changes along it.
    pub(super) bends: [f64; 2],
    /// Its length, roughly.
    pub(super) length: f64,
    /// The point at its middle.
    pub(super) middle: [f64; 3],
}

/// How the chain is chamfered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Plan {
    /// With its one pair of offsets; `narrow` is the least distance that leaves, and the one
    /// asked there.
    OneOffset { narrow: Option<[f64; 2]> },
    /// Held at every station at the setbacks `at`. `needed` where one pair of offsets would make the
    /// longest edge another size and some edge one more than [`FAR_FROM_THE_SIZE`] off, so it cannot
    /// stand in.
    Held { at: [f64; 2], needed: bool },
    /// `needed`, but the chain is not all one chamfer: each edge has the pair of offsets of its own
    /// section, which build only where they meet.
    EachItsOwn,
    /// `needed`, but at the edge `index` (its place among the blend's) the wedge is so sharp that two
    /// distances this unequal have an offset of 0 or less, which no station holds.
    TooSharp { index: usize },
    /// `needed`, but held the chamfer is further than [`HELD_NEAR_THE_SIZE`] off on another edge than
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

    /// The distances it has held at the setbacks `at`; `None` where no station holds them.
    fn held(&self, at: [f64; 2]) -> impl Iterator<Item = Option<[f64; 2]>> + '_ {
        self.wedges.iter().map(move |&w| {
            if self.steady {
                chamfer_section::distances_held(w, self.bends, at)
            } else {
                offsets_at(ChamferSize::Distances(at), w)
                    .filter(|r| r.iter().all(|&r| r > 0.0))
                    .map(|_| at)
            }
        })
    }

    /// Its order among the edges a chain's setbacks may be taken from, the last being the one: by
    /// length, and of two as long by where the middle is, so never by the order of the picks.
    fn order(&self, other: &Self) -> Ordering {
        let by_place = || {
            let mut places = self.middle.iter().zip(&other.middle);
            places
                .find_map(|(a, b)| Some(a.total_cmp(b)).filter(|o| o.is_ne()))
                .unwrap_or(Ordering::Equal)
        };
        self.length.total_cmp(&other.length).then_with(by_place)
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
/// the chamfer then is on the others where it is furthest off. `None` where a station of one has no
/// chamfer of them.
fn held(members: &[Member], longest: &Member, asked: [f64; 2]) -> Option<([f64; 2], f64)> {
    let &w = longest.wedges.first()?;
    let at = chamfer_section::held_setbacks(w, longest.bends, asked)?;
    let worst = members
        .iter()
        .filter(|m| m.index != longest.index)
        .flat_map(|m| m.held(at))
        .map(|made| off(made, asked))
        .fold(0.0, f64::max);
    worst.is_finite().then_some((at, worst))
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
/// [`HELD_NEAR_THE_SIZE`]: how far off it is grows about as the distances do.
fn largest_held(members: &[Member], longest: &Member, asked: [f64; 2]) -> Option<f64> {
    const TURNS: usize = 32;
    let mut factor = 1.0;
    for _ in 0..TURNS {
        let worst = held(members, longest, asked.map(|d| factor * d)).map(|(_, worst)| worst);
        match worst {
            Some(worst) if worst <= HELD_NEAR_THE_SIZE => return Some(factor),
            // just under, so that the next turn is within
            Some(worst) => factor *= (0.99 * HELD_NEAR_THE_SIZE / worst).max(0.5),
            None => factor *= 0.5,
        }
    }
    None
}

/// When a chain is held though one pair of offsets may stand in ([`plan`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Hold {
    /// Where that brings it nearer to its size.
    Nearer,
    /// Where one pair has the longest edge another size: beside another blend on a shared face.
    AnotherSize,
    /// Never: a blend tried again after the held one failed, or a chain with a face no held chamfer
    /// is built on.
    Never,
}

/// What a chain may be chamfered with ([`plan`]).
#[derive(Clone, Copy)]
pub(super) struct May {
    /// Whether the members are all the chain has: no edge of it has another size.
    pub(super) one_chamfer: bool,
    /// Whether a chain that one pair of offsets makes another size is held or refused: each edge runs
    /// on into the next with no kink, between faces a held chamfer is built on. Where that is not
    /// so, one pair of offsets may always stand in.
    pub(super) held_or_refused: bool,
    /// When it is held though one pair may stand in.
    pub(super) hold: Hold,
}

/// How the chain of `members` is chamfered with the distances `asked`, where its one pair of
/// offsets is `one`. Two pairs within `tol` of each other are the same.
///
/// Only a chain that has an edge with one wedge all along it is held here. Where the offsets of
/// another edge's wedge take the longest such edge more than [`NEAR_THE_SIZE`] off, the chain is
/// held; else only where that brings its worst distance nearer to the one asked. Held it keeps
/// within [`HELD_NEAR_THE_SIZE`] on the others, or, where the one pair may stand in and is further
/// off, within [`FAR_FROM_THE_SIZE`]. Where it cannot be, it is built with the one pair as before:
/// but where that also leaves an edge more than [`FAR_FROM_THE_SIZE`] off, on a chain that may be
/// refused ([`May::held_or_refused`]), the longest edge's size is not given up for it, and it is
/// refused.
pub(super) fn plan(members: &[Member], asked: [f64; 2], one: [f64; 2], tol: f64, may: May) -> Plan {
    let steady = || members.iter().filter(|m| m.steady);
    let nothing_to_say = Plan::OneOffset { narrow: None };
    let Some(longest) = steady().max_by(|a, b| a.order(b)) else {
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
    let another_size = worst(longest).min(by_wedge(longest)) > NEAR_THE_SIZE;
    let needed = another_size && with_one > FAR_FROM_THE_SIZE && may.held_or_refused;
    let chosen = |held: f64| match may.hold {
        Hold::Nearer => another_size || held < with_one,
        Hold::AnotherSize => another_size,
        Hold::Never => false,
    };
    let near = |held: f64| {
        held <= HELD_NEAR_THE_SIZE || (!needed && held <= FAR_FROM_THE_SIZE && held < with_one)
    };
    match held(members, longest, asked) {
        Some((at, worst)) if may.one_chamfer && near(worst) && (needed || chosen(worst)) => {
            Plan::Held { at, needed }
        }
        _ if !needed => Plan::OneOffset {
            narrow: narrowest(members, asked, one),
        },
        _ if !may.one_chamfer => Plan::EachItsOwn,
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
/// `members`, and the one asked there. Where an edge's faces bend the wider of the two readings of
/// it counts, on them and on faces flat across it: neither alone is told as narrow.
fn narrowest(members: &[Member], asked: [f64; 2], one: [f64; 2]) -> Option<[f64; 2]> {
    members
        .iter()
        .flat_map(|m| m.wedges.iter().zip(m.made_by(one)))
        .filter_map(|(&w, bent)| {
            let flat = straight(one, w)?;
            let bent = bent.unwrap_or(flat);
            Some([flat[0].max(bent[0]), flat[1].max(bent[1])])
        })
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
            middle: [f64::from(u32::try_from(index).unwrap()), 0.0, 0.0],
        };
        let one = offsets_at(ChamferSize::Distances(d), wedge.min(end)).unwrap();
        let members = vec![
            edge(4, wedge, [0.0, out / radius], 60.0),
            edge(7, end, [0.0; 2], 8.0),
        ];
        (members, one)
    }

    const FREE: May = May {
        one_chamfer: true,
        held_or_refused: true,
        hold: Hold::Nearer,
    };
    const AGAIN: May = May {
        hold: Hold::Never,
        ..FREE
    };

    /// The side bulges out 0.5 over 8: `R` = 16.25, 104.25 degrees at the top, and a square end. For
    /// 0.384 the tangent at the arc's foot has turned by `t = 2 asin(0.192 / 16.25)`, and meets the
    /// top's plane `0.384 sin(t / 2) / sin(w - t)` = 0.0047 past the edge: 1.2 % of the distance.
    /// For 0.2 x 2 that is 0.124, 62 % of the 0.2: too far off on the end, and it falls as the
    /// distances do, to 5 % at 0.08 of them (`d2^2 / 2R` of `d1` is `0.615 f` for the factor `f`).
    #[test]
    fn a_held_chain_has_its_size_on_its_longest_edge_or_is_refused_with_what_fits() {
        let d = [0.384; 2];
        let (members, one) = chain(16.25, 1.0, 0.5 * PI, d);
        let Plan::Held { at, needed: true } = plan(&members, d, one, 1e-6, FREE) else {
            panic!("0.384 is not held");
        };
        assert!((at[0] - 0.3887).abs() < 1e-4, "{at:?}");
        // still held where one offset is tried, which makes it 0.6 of the size
        let again = plan(&members, d, one, 1e-6, AGAIN);
        assert!(matches!(again, Plan::Held { needed: true, .. }));
        let d = [0.2, 2.0];
        let (members, one) = chain(16.25, 1.0, 0.5 * PI, d);
        let made = plan(&members, d, one, 1e-6, FREE);
        let Plan::TooFar {
            index: 4,
            fits: Some(fits),
        } = made
        else {
            panic!("0.2 x 2: {made:?}");
        };
        assert!((0.077..0.0815).contains(&fits), "{fits}");
        let d = d.map(|d| fits * d);
        let (members, one) = chain(16.25, 1.0, 0.5 * PI, d);
        let made = plan(&members, d, one, 1e-6, FREE);
        assert!(matches!(made, Plan::Held { .. }), "{made:?}");
    }

    /// The same chain with a kink in it: held where that may build, and where it does not one offset
    /// stands in, 0.64 of the size on the straight edge, which is told.
    #[test]
    fn a_chain_with_a_kink_is_never_refused_for_its_size() {
        let kinked = |may| May {
            held_or_refused: false,
            ..may
        };
        let d = [0.384; 2];
        let (members, one) = chain(16.25, 1.0, 0.5 * PI, d);
        let made = plan(&members, d, one, 1e-6, kinked(FREE));
        assert!(matches!(made, Plan::Held { needed: false, .. }), "{made:?}");
        let made = plan(&members, d, one, 1e-6, kinked(AGAIN));
        let Plan::OneOffset {
            narrow: Some([width, asked]),
        } = made
        else {
            panic!("{made:?}");
        };
        assert!(width < 0.9 * asked, "{width}");
        // 7.8 % off held, past what a chain that may be refused is held to: one offset is further off
        let d = [0.2, 0.7];
        let (members, one) = chain(16.25, 1.0, 0.5 * PI, d);
        let made = plan(&members, d, one, 1e-6, kinked(FREE));
        assert!(matches!(made, Plan::Held { needed: false, .. }), "{made:?}");
        let made = plan(&members, d, one, 1e-6, FREE);
        assert!(matches!(made, Plan::TooFar { .. }), "{made:?}");
        // 62 % off held, as in the first test
        let d = [0.2, 2.0];
        let (members, one) = chain(16.25, 1.0, 0.5 * PI, d);
        let made = plan(&members, d, one, 1e-6, kinked(FREE));
        assert!(matches!(made, Plan::OneOffset { .. }), "{made:?}");
    }

    /// The side bends in: 75.75 degrees at the top, the chain's narrowest wedge, whose offsets
    /// leave `tan(75.75 / 2)` = 0.778 of the distance on the square end. The straight edge has its
    /// size with them, so they may stand in where the held chain does not build,
    /// and what is left narrow is said.
    #[test]
    fn an_end_wider_than_the_straight_edge_is_held_too_or_told_of() {
        let d = [0.05; 2];
        let (members, one) = chain(16.25, -1.0, 0.5 * PI, d);
        let made = plan(&members, d, one, 1e-6, FREE);
        assert!(matches!(made, Plan::Held { needed: false, .. }), "{made:?}");
        let made = plan(&members, d, one, 1e-6, AGAIN);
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
        let made = plan(&members, d, one, 1e-6, FREE);
        assert_eq!(made, Plan::TooSharp { index: 7 });
        let several = May {
            one_chamfer: false,
            ..FREE
        };
        let made = plan(&members, d, one, 1e-6, several);
        assert_eq!(made, Plan::EachItsOwn);
    }

    /// A chain of a straight edge of wedge `w` beside an arc of radius `radius` and an end of wedge
    /// `end`, both in degrees, and its offsets for `d` at the narrower.
    fn beside(radius: f64, w: f64, end: f64, d: [f64; 2]) -> (Vec<Member>, [f64; 2]) {
        let (mut members, _) = chain(radius, 1.0, end.to_radians(), d);
        members[0].wedges = vec![w.to_radians()];
        let one = offsets_at(ChamferSize::Distances(d), w.min(end).to_radians()).unwrap();
        (members, one)
    }

    /// 3 on the flat and 1 down a side of radius 5 square to it, into an end of 85.25 degrees: held
    /// at 3 + 0.1 / 0.98 and 0.99^0.5 / 0.98 ([`chamfer_section::held_setbacks`]), 3.4 % off on the end.
    /// Its feet were looked for in turns that ran away past half the radius, and it was refused.
    #[test]
    fn a_distance_past_half_the_radius_beside_it_is_held() {
        for (radius, d, at_0) in [
            (5.0, [3.0, 1.0], 3.0 + 0.1 / 0.98),
            (5.0, [2.4, 1.0], 2.4 + 0.1 / 0.98),
            (5.0, [3.0, 0.5], 3.0 + 0.5 * 0.05 / 0.995),
            (8.0, [4.0, 1.0], 4.0 + 0.0625 / 0.9921875),
        ] {
            let (members, one) = beside(radius, 90.0, 85.25, d);
            let made = plan(&members, d, one, 1e-6, FREE);
            let Plan::Held { at, needed: true } = made else {
                panic!("{radius} {d:?}: {made:?}");
            };
            assert!((at[0] - at_0).abs() < 1e-12, "{radius} {d:?}: {at:?}");
        }
    }

    /// 0.108 x 0.653 beside an arc of radius 11.94 that meets the top at 79.05 degrees, into an end
    /// of 77.58: the end's offsets have the end right and the straight edge 1.04 % off. Held, the
    /// arc's tangent meets the top `0.653 sin(t / 2) / sin(w - t) = 0.0184` past the edge, 17 % of
    /// the 0.108, on the end. So the one offset stands; it was refused. Beside a flatter arc, 1
    /// degree wider than the end, the chain is held, and one offset stands in where that does not
    /// build.
    #[test]
    fn one_offset_near_the_size_everywhere_is_never_refused() {
        let d = [0.108, 0.653];
        let (members, one) = beside(11.94, 79.05, 77.58, d);
        let [a, b] =
            chamfer_section::distances_of(members[0].wedges[0], members[0].bends, one).unwrap();
        let furthest = (a / d[0] - 1.0).abs().max((b / d[1] - 1.0).abs());
        assert!((furthest - 0.0104).abs() < 1e-4, "{a} {b}");
        for may in [FREE, AGAIN] {
            let made = plan(&members, d, one, 1e-6, may);
            let Plan::OneOffset {
                narrow: Some([width, asked]),
            } = made
            else {
                panic!("{made:?}");
            };
            assert!(width > 0.98 * asked, "told of {width} for {asked}");
        }
        // tan(45) / tan(45.5): 1.7 % off
        let d = [0.384; 2];
        let (members, one) = beside(100.0, 91.0, 90.0, d);
        let made = plan(&members, d, one, 1e-6, FREE);
        assert!(matches!(made, Plan::Held { needed: false, .. }), "{made:?}");
        let made = plan(&members, d, one, 1e-6, AGAIN);
        assert!(matches!(made, Plan::OneOffset { .. }), "{made:?}");
    }

    /// Of two straight edges as long as each other the setbacks are one's, whichever was picked
    /// first: beside an arc of radius 16.25 and one of 30, into a square end.
    #[test]
    fn the_edge_a_chain_is_held_by_is_not_the_first_or_last_picked() {
        let d = [0.384; 2];
        let (mut members, one) = chain(16.25, 1.0, 0.5 * PI, d);
        members.push(Member {
            index: 9,
            wedges: members[0].wedges.clone(),
            steady: true,
            bends: [0.0, 1.0 / 30.0],
            length: members[0].length,
            middle: [0.0, 5.0, 0.0],
        });
        let made = plan(&members, d, one, 1e-6, FREE);
        assert!(matches!(made, Plan::Held { .. }), "{made:?}");
        members.reverse();
        assert_eq!(plan(&members, d, one, 1e-6, FREE), made);
    }
}

//! Chamfers of a tangent chain whose edges each have an exact section of their own: every such
//! edge keeps the offsets its own section asks for, on its faces' curves, and an edge between two
//! of them (the short rounded edge where a straight one runs on into a rounded end) takes offsets
//! that go from the one's to the other's along it.
//!
//! One pair of offsets for the whole chain can be right on one of those edges only: beside a face
//! that bends across the edge (an arched top) the straight section's offsets put the feet at
//! other distances than asked, although the faces meet at the same angle along each of them
//! (solidcraft#41158).
//!
//! Not upstream (solidcore's). No recursion.

use super::two_offsets::{section_bends, section_is_exact, wedge_at};
use crate::blend::chamfer_section::{self, Section};
use crate::blend::fillet_standard_solver::p1::{FilletLaw, OffsetRatio};
use crate::geom::extent1d::Extent1d;
use crate::geom::vector3d::Point3;
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};
use crate::topology::{edge, EdgeId, EdgeuseId, VertexId};
use crate::{Kernel, Result};

thread_local! {
    /// [`without_own_sections`] is running on this thread.
    static WITHOUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How many chains this thread has chamfered by their edges' own sections
    /// ([`chains_by_own_sections`]).
    static CHAINS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many tangent chains this thread has chamfered with each edge's own offsets and offsets
/// that change along the edges between them, a count that only grows. A caller whose blend failed
/// with the count moved may try it again as before ([`without_own_sections`]).
#[must_use]
pub fn chains_by_own_sections() -> u64 {
    CHAINS.with(std::cell::Cell::get)
}

/// `f`, with the chains [`chains_by_own_sections`] counts chamfered as before solidcraft#41158.
pub fn without_own_sections<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            WITHOUT.with(|c| c.set(before));
        }
    }
    let _restore = Restore(WITHOUT.with(|c| c.replace(true)));
    f()
}

/// One edge of the chains, as the preparation has measured it.
pub(super) struct Member {
    /// The edge.
    pub(super) id: EdgeId,
    /// Its blend edge use and that one's radial.
    pub(super) uses: [EdgeuseId; 2],
    /// Its size, the first along support 2 where `on_second`.
    pub(super) size: ChamferSize,
    /// Whether the first size is along support 2.
    pub(super) on_second: bool,
    /// Its tangent chain.
    pub(super) chain: usize,
    /// The wedge at its middle.
    pub(super) wedge: f64,
    /// Whether it lies between two planes.
    pub(super) planes: bool,
    /// Whether it is a knife edge.
    pub(super) knife: bool,
}

/// How an edge of such a chain is chamfered.
#[derive(Debug, Clone)]
pub(super) enum OwnOffsets {
    /// By its own section's offsets off supports 1 and 2, the same all along it; `on_curve`:
    /// read on its faces' curves.
    Steady {
        /// The offsets.
        offsets: [f64; 2],
        /// Whether they are the exact section's.
        on_curve: bool,
    },
    /// By offsets that go from one neighbour's to the other's along it.
    Between(Box<OffsetLaws>),
}

/// Two offsets that each follow a law along their edge.
#[derive(Debug, Clone)]
pub(super) struct OffsetLaws {
    /// The offset off the support that is not `ratio`'s, positive all along.
    pub(super) law: FilletLaw,
    /// The other offset, as a multiple of it.
    pub(super) ratio: OffsetRatio,
}

/// `[a, b]` as it is or swapped: from the sizes' frame (the first size's face first) to the
/// supports', or back.
fn turned([a, b]: [f64; 2], swap: bool) -> [f64; 2] {
    if swap {
        [b, a]
    } else {
        [a, b]
    }
}

/// The offsets of `size` on straight sections at `wedge`, the first size's face first.
fn straight(size: ChamferSize, wedge: f64) -> Option<[f64; 2]> {
    ChamferDefinition::new(size, wedge)
        .and_then(|c| c.offsets())
        .ok()
}

/// Where on the law's curve its edge lies ([`law_of`]).
const EDGE: [f64; 2] = [0.25, 0.75];

/// The law that is `from` along the first two fifths of its edge and `to` along the last two,
/// going from the one to the other between them with no corner in its slope or its curvature, and
/// stays so past the edge's ends. Two chamfers' strips meet where their feet cross from face to
/// face, before the edge's end where the faces bend: there the offsets are the neighbour's
/// already. The edge is the middle half of the law's curve, so a corner takes the law as one that
/// goes on there.
fn law_of(from: f64, to: f64) -> Result<FilletLaw> {
    let points: Vec<Point3> = [from; 6]
        .into_iter()
        .chain([to; 6])
        .map(|x| Point3::new(x, 0.0, 0.0))
        .collect();
    let edge = Extent1d::from_min_max(EDGE[0], EDGE[1]);
    let curve = BSplineCurve::create_canonical(&CanonicalData {
        dim: 3,
        degree: 5,
        control_points: &points,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &[6, 3, 3, 6],
        knots: &[0.0, edge.evaluate(0.4), edge.evaluate(0.6), 1.0],
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })?;
    Ok(FilletLaw::bspline(curve, &edge).measured_along_its_edge())
}

/// The laws of offsets that go from `from` to `to` (supports 1 and 2) along an edge; `None` where
/// neither offset is above `least` at both.
fn laws_of(from: [f64; 2], to: [f64; 2], least: f64) -> Result<Option<OffsetLaws>> {
    let [low1, low2] = [from[0].min(to[0]), from[1].min(to[1])];
    let by_second = low2 > low1;
    if low1.max(low2).partial_cmp(&least) != Some(std::cmp::Ordering::Greater) {
        return Ok(None);
    }
    let ([own_from, other_from], [own_to, other_to]) =
        (turned(from, by_second), turned(to, by_second));
    Ok(Some(OffsetLaws {
        law: law_of(own_from, own_to)?,
        ratio: OffsetRatio {
            second: !by_second,
            law: law_of(other_from / own_from, other_to / own_to)?,
        },
    }))
}

/// How each of `members` is chamfered where its chain is one of this module's, `None` for the
/// others. Such a chain is open, of one size and without a knife edge. Each edge on it lies
/// between planes or has an exact section ([`section_is_exact`]), or lies between two edges that
/// do and does not go round from one bent section to another alike ([`goes_round`]), or lies at the
/// chain's end beside one whose offsets its own sections ask for too ([`offsets_at`]). The edges with a section of their own agree on the straight section's
/// offsets within half the body's tolerance: where they do not, the chain is held station by
/// station. On at least one of them a face bends across the edge so that its own offsets are not
/// those within it, and two edges with offsets of their own do not meet unless
/// those agree within it.
///
/// # Errors
///
/// Those of the topology reads and the evaluations.
pub(super) fn own_sections(
    k: &Kernel,
    b: &mut crate::Brep,
    members: &[Member],
) -> Result<Vec<Option<OwnOffsets>>> {
    let mut out: Vec<Option<OwnOffsets>> = members.iter().map(|_| None).collect();
    if WITHOUT.with(std::cell::Cell::get) || super::open_chains_one_offset() {
        return Ok(out);
    }
    let mut seen: Vec<usize> = Vec::new();
    for member in members {
        if seen.contains(&member.chain) {
            continue;
        }
        seen.push(member.chain);
        let on_chain: Vec<(usize, &Member)> = members
            .iter()
            .enumerate()
            .filter(|(_, m)| m.chain == member.chain)
            .collect();
        let alike = |(_, m): &(usize, &Member)| !m.knife && m.size == member.size;
        if on_chain.len() < 2 || !on_chain.iter().all(alike) {
            continue;
        }
        let Some(made) = own_chain(k, b, &on_chain)? else {
            continue;
        };
        CHAINS.with(|c| c.set(c.get().wrapping_add(1)));
        for ((index, _), offsets) in on_chain.iter().zip(made) {
            if let Some(slot) = out.get_mut(*index) {
                *slot = Some(offsets);
            }
        }
    }
    Ok(out)
}

/// Whether edge `e` turns by more than 120 degrees from its one end to the other: well past the
/// right angle of the round between a straight edge and a square end.
///
/// # Errors
///
/// Those of the topology reads and the evaluations.
fn goes_round(k: &Kernel, b: &crate::Brep, e: EdgeId) -> Result<bool> {
    let ivl = edge::interval(b, e)?;
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(false);
    };
    let mut ways = [Point3::default(); 2];
    for (way, (t, on_left)) in ways.iter_mut().zip([(ivl.min(), false), (ivl.max(), true)]) {
        if let Some(along) = curve.evaluate(k, t, 1, on_left, true)?.get(1) {
            *way = along.unitize()?;
        }
    }
    let [start, end] = ways;
    Ok(start.dot(end) < -0.5)
}

/// The offsets the section across `m` at `part` of its edge (0 its start, 1 its end) asks for, the
/// first size's face first. `None` where there are none, or the section cannot be measured.
///
/// # Errors
///
/// A cancel, and those of the topology reads.
fn offsets_at(k: &Kernel, b: &mut crate::Brep, m: &Member, part: f64) -> Result<Option<[f64; 2]>> {
    let t = b.edge(m.id)?.interval.evaluate(part);
    let [u0, u1] = m.uses;
    let mut measured = || -> Result<Option<[f64; 2]>> {
        let wedge = wedge_at(k, b, u0, u1, t)?;
        let Some(bends) = section_bends(k, b, u0, u1, t)? else {
            return Ok(None);
        };
        if bends.iter().all(|x| x.abs() <= chamfer_section::STRAIGHT) {
            return Ok(straight(m.size, wedge));
        }
        let bends = turned(bends, m.on_second);
        Ok(match chamfer_section::offsets(wedge, bends, m.size)? {
            Section::Fits(own) => Some(own),
            Section::NoChamfer(_) => None,
        })
    };
    match measured() {
        Err(e) if e.is_cancelled() => Err(e),
        found => Ok(found.ok().flatten()),
    }
}

/// [`own_sections`] of one chain, in its members' order; `None` where it is not one of them.
fn own_chain(
    k: &Kernel,
    b: &mut crate::Brep,
    on_chain: &[(usize, &Member)],
) -> Result<Option<Vec<OwnOffsets>>> {
    let tol = 0.5 * b.tolerance();
    let apart = |[a, b]: [f64; 2], [c, d]: [f64; 2]| (a - c).abs() > tol || (b - d).abs() > tol;
    // each edge's own offsets, the first size's face first, and whether on its faces' curves
    let mut steady: Vec<Option<([f64; 2], bool)>> = Vec::new();
    let mut ends: Vec<[Option<VertexId>; 2]> = Vec::new();
    let mut bent = false;
    let mut chains_flat: Option<[f64; 2]> = None;
    for (_, m) in on_chain {
        let (start, end) = edge::start_end_vertices(b, m.id)?;
        if start.is_none() || start == end {
            return Ok(None);
        }
        ends.push([start, end]);
        let [u0, u1] = m.uses;
        if !m.planes && !section_is_exact(k, b, m.id, u0, u1)? {
            steady.push(None);
            continue;
        }
        let Some(flat) = straight(m.size, m.wedge) else {
            return Ok(None);
        };
        if apart(*chains_flat.get_or_insert(flat), flat) {
            return Ok(None);
        }
        let middle = b.edge(m.id)?.interval.evaluate(0.5);
        let bends = if m.planes {
            None
        } else {
            section_bends(k, b, u0, u1, middle)?.map(|bends| turned(bends, m.on_second))
        };
        steady.push(Some(match bends {
            Some(bends) if bends.iter().any(|x| x.abs() > chamfer_section::STRAIGHT) => {
                let Section::Fits(own) = chamfer_section::offsets(m.wedge, bends, m.size)? else {
                    return Ok(None);
                };
                bent |= apart(own, flat);
                (own, true)
            }
            _ => (flat, false),
        }));
    }
    if !bent || steady.iter().all(Option::is_some) {
        return Ok(None);
    }
    // A closed chain is held station by station: a slot's round end between two sides with the
    // same offsets needs others in its middle, where the face no longer bends across it.
    let goes_on = |v| ends.iter().flatten().filter(|w| *w == v).count() > 1;
    if ends.iter().flatten().all(goes_on) {
        return Ok(None);
    }
    // the edges of the chain at vertex `v` but the one at `here`
    let beside = |here: usize, v: Option<VertexId>| {
        ends.iter()
            .zip(&steady)
            .enumerate()
            .filter(move |(i, (at, _))| *i != here && at.contains(&v))
            .map(|(_, (_, own))| *own)
            .collect::<Vec<_>>()
    };
    let mut out = Vec::new();
    for (here, ((_, m), own)) in on_chain.iter().zip(&steady).enumerate() {
        let at = ends.get(here).copied().unwrap_or([None; 2]);
        if let Some((offsets, on_curve)) = *own {
            let meets_another = at
                .into_iter()
                .flat_map(|v| beside(here, v))
                .flatten()
                .any(|(other, _)| apart(other, offsets));
            if meets_another {
                return Ok(None);
            }
            out.push(OwnOffsets::Steady {
                offsets: turned(offsets, m.on_second),
                on_curve,
            });
            continue;
        }
        let mut next = [None; 2];
        for (slot, v) in next.iter_mut().zip(at) {
            *slot = match beside(here, v).as_slice() {
                [] => None,
                [Some(own)] => Some(*own),
                _ => return Ok(None),
            };
        }
        let ((from, bent_there), (to, _)) = match next {
            [Some(from), Some(to)] => (from, to),
            // At the chain's end there is no other to go to: the one's offsets are right all along
            // only where the sections in the middle and at the end ask for them too. The point or
            // the quarter round of a slot that runs out at a cylinder's end asks for others.
            [Some(one), None] | [None, Some(one)] => {
                let end = if next[0].is_none() { 0.0 } else { 1.0 };
                for part in [0.5, end] {
                    if offsets_at(k, b, m, part)?.is_none_or(|own| apart(own, one.0)) {
                        return Ok(None);
                    }
                }
                (one, one)
            }
            [None, None] => return Ok(None),
        };
        // An edge that goes round from one bent section to another alike (the round end of a slot
        // that runs out at a cylinder's end) needs other offsets in its middle, as above; and so
        // does one that turns that far between two that are not quite alike.
        let both = next.iter().all(Option::is_some);
        if both && ((bent_there && !apart(from, to)) || goes_round(k, b, m.id)?) {
            return Ok(None);
        }
        let [from, to] = [from, to].map(|offsets| turned(offsets, m.on_second));
        let Some(laws) = laws_of(from, to, 8.0 * b.tolerance())? else {
            return Ok(None);
        };
        out.push(OwnOffsets::Between(Box::new(laws)));
    }
    Ok(Some(out))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The law keeps its two values along both ends' two fifths of its edge and past its ends, whatever
    /// the edge's interval, and rises between them without a corner.
    #[test]
    fn a_law_keeps_its_ends_values_where_strips_meet() {
        let mut law = law_of(2.0, 3.0).unwrap();
        let edge = Extent1d::from_min_max(-1.0, 2.0);
        for (t, want) in [
            (-9.0, 2.0),
            (-1.0, 2.0),
            (-0.5, 2.0),
            (0.5, 2.5),
            (1.5, 3.0),
            (2.0, 3.0),
            (7.0, 3.0),
        ] {
            let [r, slope, _] = law.evaluate(t, &edge, false).unwrap();
            assert!((r - want).abs() < 1e-13, "{t}: {r}");
            assert_eq!(slope.abs() > 1e-12, t == 0.5, "{t}: {slope}");
        }
        assert!(law.corner_parameters(&edge, false).unwrap().is_empty());
    }

    /// Two offsets of which one is negative: the other one is the law, and the multiple gives
    /// the negative one back.
    #[test]
    fn the_positive_offset_is_the_law() {
        let mut laws = laws_of([-0.2, 1.0], [-0.3, 2.0], 1e-6).unwrap().unwrap();
        assert!(!laws.ratio.second);
        let edge = Extent1d::from_min_max(0.0, 1.0);
        for (t, [r, s]) in [(0.0, [-0.2, 1.0]), (1.0, [-0.3, 2.0])] {
            let [own, _, _] = laws.law.evaluate(t, &edge, false).unwrap();
            let [w, _, _] = laws.ratio.law.evaluate(t, &edge, false).unwrap();
            assert!((own - s).abs() < 1e-14 && (own * w - r).abs() < 1e-14);
        }
        assert!(laws_of([-0.2, 1.0], [0.4, -0.5], 1e-6).unwrap().is_none());
    }
}

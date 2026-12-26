//! Open loft sections matched for the loft's walls: each turned to run the way the one before
//! it does, cut at the connectors, and given the same number of runs in every strip between
//! them.
//!
//! Upstream: none (not in SMLib). SolidCraft's open Surface Loft sections (`crates/kernel/src/
//! surfaces.rs`: `open_given`, `open_given_connected`, `cut_at_connectors`,
//! `open_connector_order`, `halve_runs`, `open_shown`), moved into the kernel so no application
//! builds it.
//!
//! | Rust                         | Upstream |
//! |------------------------------|----------|
//! | [`match_open_loft_sections`] | (none; SolidCraft's open sections) |
//!
//! **Without connectors** a section's pieces are its runs where no piece joins another: a section
//! with fewer pieces than the most any section has gets its longest piece (the last of equal
//! ones) cut in half until it has as many, before it is turned. Each section is turned round where
//! its ends lie nearer the other way round to the ends of the section before it. Nothing else is
//! done: runs joined over several pieces are left to [`super::runs::loft_runs`], which cuts them
//! at corners and halves them as open sections need.
//!
//! **With connectors** each connector's point is a hard joint of its section (within the zone
//! tolerance, 1e-5, of a piece's end it is that end, otherwise the piece is cut there), the
//! sections are turned as without them, and the connectors must then come along every section in
//! one order. The connectors and the sections' ends bound strips; in each strip a section's runs
//! are its pieces joined where `joins` says so and broken at corners (the boundaries the kernel's
//! runs take, so no connector stops pairing there), and every section is given the most runs any
//! has in that strip, its longest run halved (at the joint between its pieces nearest half its
//! length, or a single piece in two halves) until it has them.
//!
//! Deviations: none (new code). Work is bounded by the pieces and `max_segments`.

use super::{
    axes_fit, length, nearest_closely, runs, split_at, tangent, to_world, LoftMatch, LoftSection,
    MatchedSection, SectionPoint, ShownConnector, Traced, MIN_EDGE, OP,
};
use crate::error::{sweep::SweepFailure, Result, SolidError};
use crate::math::Vec3;
use crate::prism::profile::Seg2;

mod space;
pub use space::{
    match_open_space_loft_sections, space_curve_fraction, space_curve_point, space_paired_points,
    space_section_point_nearest, SpaceLoftMatch, SpaceMatchedSection, SpaceSection,
};

/// A piece of an open section, as the match cuts, halves, turns and measures it: a planar
/// section's [`Seg2`] in its plane's coordinates, or a 3D section's span in space
/// ([`space`]). Each operation is the one the planar match always made, so a planar section's
/// match is the same, bit for bit, whatever else the match takes.
pub(super) trait OpenSeg: Copy {
    /// A point of the piece, in the coordinates its section holds it in.
    type At: Copy;
    /// Where it starts.
    fn start(&self) -> Self::At;
    /// Where it ends.
    fn end(&self) -> Self::At;
    /// The point at the fraction `t` of its own parameter.
    fn point_at(&self, t: f64) -> Self::At;
    /// The distance between two points.
    fn apart(a: Self::At, b: Self::At) -> f64;
    /// Its length.
    fn length(&self) -> f64;
    /// The two pieces either side of the fraction `t` of its parameter.
    fn halves(&self, t: f64) -> Option<(Self, Self)>;
    /// The pieces between the fractions `ts` of its parameter (increasing, inside (0, 1)); itself
    /// for none.
    fn cut(&self, ts: &[f64]) -> Option<Vec<Self>>;
    /// The piece the other way round.
    fn reversed(&self) -> Self;
    /// Its direction where it starts (`end` false) or ends, in space.
    fn direction(&self, end: bool) -> Vec3;
    /// The fraction of its parameter at its point nearest `p`, and the distance there.
    fn nearest(&self, p: Self::At) -> (f64, f64);
    /// Whether its ends are finite points.
    fn finite(&self) -> bool;
}

/// An open section as the match takes it: its pieces, and its points in space.
pub(super) trait OpenSection {
    /// What its pieces are.
    type Seg: OpenSeg;
    /// Its pieces, end to end.
    fn segs(&self) -> &[Self::Seg];
    /// A point of it in space.
    fn world(&self, p: <Self::Seg as OpenSeg>::At) -> Vec3;
    /// Whether the frame it is held in is one (a 3D section's always is).
    fn framed(&self) -> bool;
}

impl OpenSeg for Seg2 {
    type At = crate::math::Point2;
    fn start(&self) -> Self::At {
        Seg2::start(self)
    }
    fn end(&self) -> Self::At {
        Seg2::end(self)
    }
    fn point_at(&self, t: f64) -> Self::At {
        Seg2::point_at(self, t)
    }
    fn apart(a: Self::At, b: Self::At) -> f64 {
        super::dist(a, b)
    }
    fn length(&self) -> f64 {
        length(self)
    }
    fn halves(&self, t: f64) -> Option<(Self, Self)> {
        split_at(self, t)
    }
    fn cut(&self, ts: &[f64]) -> Option<Vec<Self>> {
        let one = Traced {
            segs: vec![*self],
            from: vec![vec![0]],
            hard: Vec::new(),
            marks: Vec::new(),
        };
        one.cut(&[ts.to_vec()], &[]).map(|c| c.segs)
    }
    fn reversed(&self) -> Self {
        Seg2::reversed(self)
    }
    fn direction(&self, end: bool) -> Vec3 {
        let u = tangent(self, if end { 1.0 } else { 0.0 });
        Vec3::new(u.x, u.y, 0.0)
    }
    fn nearest(&self, p: Self::At) -> (f64, f64) {
        nearest_closely(self, p)
    }
    fn finite(&self) -> bool {
        let finite = |p: crate::math::Point2| p.x.is_finite() && p.y.is_finite();
        finite(Seg2::start(self)) && finite(Seg2::end(self))
    }
}

impl OpenSection for LoftSection {
    type Seg = Seg2;
    fn segs(&self) -> &[Seg2] {
        &self.segs
    }
    fn world(&self, p: crate::math::Point2) -> Vec3 {
        to_world(self.origin, self.x, self.y, p)
    }
    fn framed(&self) -> bool {
        axes_fit(self)
    }
}

/// A piece of an open section as the match carries it: the piece and the given piece it is.
type Piece<S> = (S, usize);

/// An open section as matched so far: its pieces, which go on the run of the piece before, and
/// where each connector is (the index of the piece it starts at; the count at the end).
struct Open<S> {
    pieces: Vec<Piece<S>>,
    joined: Vec<bool>,
    at: Vec<usize>,
}

/// A matched section as the match gives it, whatever its pieces: the pieces, the given piece
/// each is part of, and whether each goes on the run of the piece before.
type Matched<S> = (Vec<S>, Vec<Vec<usize>>, Vec<bool>);

/// The matched sections and the connectors shown, whatever the pieces.
type OpenMatch<S> = (Vec<Matched<S>>, Vec<ShownConnector>);

/// A strip of a section: its runs, each its pieces.
type Strip<S> = Vec<Vec<Piece<S>>>;

/// A joint between runs: the first piece of the run after it, and whether a connector is there.
type Joint<S> = (Piece<S>, bool);

fn off(connector: usize, section: usize) -> SolidError {
    SolidError::sweep(
        OP,
        SweepFailure::LoftConnectorOffSection { connector, section },
    )
}

/// The section's pieces with the longest (the last of equal ones) cut in half until there are
/// `most`. `by_rounding` as [`super::runs::loft_runs`].
fn halve_pieces<S: OpenSeg>(pieces: &mut Vec<Piece<S>>, most: usize, by_rounding: bool) {
    let mut guard = 0usize;
    while pieces.len() < most && guard < most {
        guard += 1;
        let Some(i) = runs::longest(pieces.iter().map(|(s, _)| s.length()), by_rounding) else {
            break;
        };
        let Some(&(s, n)) = pieces.get(i) else { break };
        let Some((a, b)) = s.halves(0.5) else {
            break;
        };
        pieces.splice(i..=i, [(a, n), (b, n)]);
    }
}

/// Where an open section starts and ends, in space.
fn ends<C: OpenSection>(s: &C, pieces: &[Piece<C::Seg>]) -> Option<(Vec3, Vec3)> {
    let (first, last) = (pieces.first()?, pieces.last()?);
    Some((s.world(first.0.start()), s.world(last.0.end())))
}

/// Whether a section running from `s` to `e` runs against the one before it (from `ps` to
/// `pe`): its ends lie nearer the other way round.
fn runs_against(before: Option<(Vec3, Vec3)>, now: Option<(Vec3, Vec3)>) -> bool {
    match (before, now) {
        (Some((ps, pe)), Some((s, e))) => {
            s.distance(ps) + e.distance(pe) > s.distance(pe) + e.distance(ps)
        }
        _ => false,
    }
}

/// Which pieces join the one before them once the section runs the other way round.
fn reversed_joins(joined: &[bool]) -> Vec<bool> {
    let n = joined.len();
    (0..n)
        .map(|i| i > 0 && joined.get(n - i).copied().unwrap_or(false))
        .collect()
}

/// Whether a piece is a loop: it ends where it starts, and is not just that short.
fn is_loop<S: OpenSeg>(seg: &S) -> bool {
    S::apart(seg.start(), seg.end()) <= MIN_EDGE && seg.length() > MIN_EDGE
}

/// Whether the fraction `fraction` of a piece is at the end of a loop, which is also its start.
fn at_loop_end<S: OpenSeg>(seg: &S, fraction: f64) -> bool {
    fraction > 0.5 && is_loop(seg) && S::apart(seg.point_at(fraction), seg.end()) <= MIN_EDGE
}

/// Section `k`'s pieces cut at its connectors' points, which join nothing (a point within
/// [`MIN_EDGE`] of a piece's end is that end; two points within it of each other one cut), and
/// where each connector is. A loop's two ends are one point: with `loop_ends` the connector's
/// fraction says which it is at, without it is at the start.
fn cut_at<C: OpenSection>(
    s: &C,
    flags: Option<&Vec<bool>>,
    connectors: &[Vec<SectionPoint>],
    k: usize,
    loop_ends: bool,
) -> Result<Open<C::Seg>> {
    enum Place {
        Start(usize),
        End(usize),
        Inside,
    }
    let apart = <C::Seg as OpenSeg>::apart;
    let n = s.segs().len();
    let mut inside: Vec<Vec<(f64, usize)>> = vec![Vec::new(); n];
    let mut places = Vec::new();
    for (c, points) in connectors.iter().enumerate() {
        let p = points.get(k).ok_or_else(|| off(c, k))?;
        let seg = s.segs().get(p.piece).ok_or_else(|| off(c, k))?;
        let q = seg.point_at(p.fraction);
        places.push(if loop_ends && at_loop_end(seg, p.fraction) {
            Place::End(p.piece)
        } else if apart(q, seg.start()) <= MIN_EDGE {
            Place::Start(p.piece)
        } else if apart(q, seg.end()) <= MIN_EDGE {
            Place::End(p.piece)
        } else {
            inside
                .get_mut(p.piece)
                .ok_or_else(|| off(c, k))?
                .push((p.fraction, c));
            Place::Inside
        });
    }
    let mut pieces: Vec<Piece<C::Seg>> = Vec::new();
    let mut joined: Vec<bool> = Vec::new();
    let (mut starts, mut finishes) = (Vec::new(), Vec::new());
    let mut at = vec![0usize; connectors.len()];
    for (i, seg) in s.segs().iter().enumerate() {
        starts.push(pieces.len());
        let flag = i > 0 && flags.and_then(|f| f.get(i)).copied().unwrap_or(false);
        let mut cuts = inside.get(i).cloned().unwrap_or_default();
        cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        // The cuts kept apart, each with the connectors at it.
        let mut ts: Vec<f64> = Vec::new();
        let mut owners: Vec<Vec<usize>> = Vec::new();
        let mut from = 0.0;
        for (t, c) in cuts {
            if apart(seg.point_at(t), seg.point_at(from)) > MIN_EDGE {
                ts.push(t);
                owners.push(vec![c]);
                from = t;
            } else if let Some(last) = owners.last_mut() {
                last.push(c);
            } else if let Some(x) = at.get_mut(c) {
                // (a point that meets the piece's start is its start)
                *x = pieces.len();
            }
        }
        let cut = seg.cut(&ts).ok_or_else(|| off(0, k))?;
        for (j, piece) in cut.iter().enumerate() {
            if j > 0 {
                for c in owners.get(j - 1).map_or(&[][..], Vec::as_slice) {
                    if let Some(x) = at.get_mut(*c) {
                        *x = pieces.len();
                    }
                }
            }
            pieces.push((*piece, i));
            joined.push(flag && j == 0);
        }
        finishes.push(pieces.len());
    }
    for (slot, place) in at.iter_mut().zip(places) {
        match place {
            Place::Start(i) => *slot = starts.get(i).copied().unwrap_or(0),
            Place::End(i) => *slot = finishes.get(i).copied().unwrap_or(0),
            Place::Inside => {}
        }
    }
    Ok(Open { pieces, joined, at })
}

/// The connectors in the order they come along the first section (two that meet there in the
/// order given), refused unless they come in that order along every section and two that meet
/// on one section meet on all.
fn connector_order<S>(open: &[Open<S>]) -> Result<Vec<usize>> {
    let Some(first) = open.first() else {
        return Ok(Vec::new());
    };
    let mut order: Vec<usize> = (0..first.at.len()).collect();
    order.sort_by_key(|c| (first.at.get(*c).copied().unwrap_or(0), *c));
    for (s, here) in open.iter().enumerate().skip(1) {
        for w in order.windows(2) {
            let &[a, b] = w else { continue };
            let (Some(a0), Some(b0), Some(a1), Some(b1)) = (
                first.at.get(a),
                first.at.get(b),
                here.at.get(a),
                here.at.get(b),
            ) else {
                continue;
            };
            if (a0 == b0) != (a1 == b1) {
                let section = if a1 == b1 { s } else { 0 };
                return Err(SolidError::sweep(
                    OP,
                    SweepFailure::LoftConnectorsCoincide {
                        first: a.min(b),
                        second: a.max(b),
                        section,
                    },
                ));
            }
            if a1 > b1 {
                return Err(SolidError::sweep(
                    OP,
                    SweepFailure::LoftConnectorsCross {
                        first: a,
                        second: b,
                        section: s,
                    },
                ));
            }
        }
    }
    Ok(order)
}

/// A strip's pieces as runs: each goes on the run before it where `joined` says so and the two
/// meet without a corner (the kernel's runs break at corners).
fn strip_runs<S: OpenSeg>(pieces: &[Piece<S>], joined: &[bool]) -> Vec<Vec<Piece<S>>> {
    let mut out: Vec<Vec<Piece<S>>> = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        let smooth = i > 0
            && pieces.get(i - 1).is_some_and(|(before, _)| {
                runs::smooth(before.direction(true), piece.0.direction(false))
            });
        let goes_on = smooth && joined.get(i).copied().unwrap_or(false);
        match out.last_mut() {
            Some(run) if goes_on => run.push(*piece),
            _ => out.push(vec![*piece]),
        }
    }
    out
}

/// `runs` with the longest (the last of equal ones) cut in half until there are `most`: a run of
/// several pieces at the joint between them nearest half its length (the first of equally near
/// ones), a run of one piece into its two halves. `by_rounding` as [`super::runs::loft_runs`].
fn halve_runs<S: OpenSeg>(runs: &mut Vec<Vec<Piece<S>>>, most: usize, by_rounding: bool) {
    let total = |run: &[Piece<S>]| run.iter().map(|(s, _)| s.length()).sum::<f64>();
    let mut guard = 0usize;
    while runs.len() < most && guard < most {
        guard += 1;
        let Some(i) = runs::longest(runs.iter().map(|r| total(r)), by_rounding) else {
            break;
        };
        let Some(run) = runs.get(i).cloned() else {
            break;
        };
        let halves = if run.len() >= 2 {
            let half = total(&run) / 2.0;
            let mut before = 0.0;
            let mut best = (1usize, f64::INFINITY);
            let same = if by_rounding {
                0.0
            } else {
                runs::SAME_LENGTH * half
            };
            for (m, (s, _)) in run.iter().enumerate().take(run.len() - 1) {
                before += s.length();
                if (before - half).abs() < best.1 - same {
                    best = (m + 1, (before - half).abs());
                }
            }
            let cut = best.0.min(run.len() - 1);
            [
                run.iter().take(cut).copied().collect(),
                run.iter().skip(cut).copied().collect(),
            ]
        } else {
            let Some(&(s, n)) = run.first() else { break };
            let Some((a, b)) = s.halves(0.5) else {
                break;
            };
            [vec![(a, n)], vec![(b, n)]]
        };
        runs.splice(i..=i, halves);
    }
}

/// The end of the last piece of `run` (or its start, with `start`) as a point of section `s` as
/// given: on the given piece it comes from, at that piece's nearest parameter. Where that piece is
/// a loop and the point its two ends, it is the end the piece leaves the point by.
fn given_point<C: OpenSection>(s: &C, piece: &Piece<C::Seg>, start: bool) -> Option<SectionPoint> {
    let (seg, n) = piece;
    let at = if start { seg.start() } else { seg.end() };
    let given = s.segs().get(*n)?;
    let (mut fraction, _) = given.nearest(at);
    if is_loop(given) && <C::Seg as OpenSeg>::apart(at, given.start()) <= MIN_EDGE {
        let leaving = |g: &C::Seg, start: bool| {
            if start {
                g.direction(false)
            } else {
                g.direction(true) * -1.0
            }
        };
        let way = leaving(seg, start);
        let to_end = way.distance(leaving(given, false)) < way.distance(leaving(given, true));
        fraction = if to_end { 1.0 } else { 0.0 };
    }
    Some(SectionPoint {
        piece: *n,
        fraction,
    })
}

/// The loft's open sections, given in loft order, matched as its walls are built through them:
/// each turned to run the way the one before it does, cut at the connectors and given the same
/// number of runs in every strip between them (see the module notes). `joins[s][i]` says piece
/// `i` of section `s` comes from the drawn curve of the piece before it (empty: none does).
///
/// The matched sections' pieces need not be as many on every section: their runs (pieces joined
/// where `joins` says, at no corner) are, strip by strip, with connectors; without connectors
/// the runs are left to [`super::runs::loft_runs`]. A [`ShownConnector`]'s `vertex` is the index
/// of the run joint it is at (0 the sections' starts, the number of runs their ends); shown are
/// the two ends, every connector given and every other run joint where the sections have as
/// many runs.
///
/// # Errors
/// `InvalidInput` for no sections, a section with no pieces or a point that is not finite, or
/// plane axes that are not a frame; [`SweepFailure::LoftMatchTooLarge`] for a section past
/// `max_segments`; [`SweepFailure::LoftConnectorOffSection`] for a connector point that is not on
/// its section (or not one a section), [`SweepFailure::LoftConnectorsCoincide`] for connectors
/// that meet on a section but not on all (or leave no piece between them on one section where
/// others have some), [`SweepFailure::LoftConnectorsCross`] for connectors in another order.
///
/// `by_rounding` as [`super::runs::loft_runs`].
pub fn match_open_loft_sections(
    sections: &[LoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<SectionPoint>],
    max_segments: usize,
    by_rounding: bool,
) -> Result<LoftMatch> {
    let (matched, shown) = matched_open(sections, joins, connectors, max_segments, by_rounding)?;
    Ok(LoftMatch {
        sections: matched
            .into_iter()
            .map(|(segs, from, joins)| MatchedSection { segs, from, joins })
            .collect(),
        shown,
    })
}

/// [`match_open_loft_sections`] for open sections of any pieces ([`OpenSection`]): the matched
/// sections and the connectors shown. A connector at the end of a loop is there; where the
/// sections do not match so, it is at the loop's start, the same point.
fn matched_open<C: OpenSection>(
    sections: &[C],
    joins: &[Vec<bool>],
    connectors: &[Vec<SectionPoint>],
    max_segments: usize,
    by_rounding: bool,
) -> Result<OpenMatch<C::Seg>> {
    let matched = |loop_ends: bool| {
        matched_with(
            sections,
            joins,
            connectors,
            max_segments,
            by_rounding,
            loop_ends,
        )
    };
    let named = matched(true);
    let at_a_loop_end = |points: &Vec<SectionPoint>| {
        sections.iter().zip(points).any(|(s, p)| {
            let seg = s.segs().get(p.piece);
            seg.is_some_and(|g| at_loop_end(g, p.fraction))
        })
    };
    if named.is_err() && connectors.iter().any(at_a_loop_end) {
        return matched(false).or(named);
    }
    named
}

/// [`matched_open`] with a loop's ends told apart or not, as [`cut_at`] takes `loop_ends`.
fn matched_with<C: OpenSection>(
    sections: &[C],
    joins: &[Vec<bool>],
    connectors: &[Vec<SectionPoint>],
    max_segments: usize,
    by_rounding: bool,
    loop_ends: bool,
) -> Result<OpenMatch<C::Seg>> {
    let invalid = |reason: &'static str| SolidError::InvalidInput {
        operation: OP,
        reason,
    };
    let count = sections.len();
    if count == 0 {
        return Err(invalid("a loft needs sections"));
    }
    if sections
        .iter()
        .any(|s| s.segs().is_empty() || !s.framed() || s.segs().iter().any(|g| !g.finite()))
    {
        return Err(invalid(
            "an open loft section has no pieces, a point that is not finite or axes that are not a frame",
        ));
    }
    for (c, points) in connectors.iter().enumerate() {
        if points.len() != count {
            return Err(off(c, points.len().min(count - 1)));
        }
        for (k, (s, p)) in sections.iter().zip(points).enumerate() {
            if s.segs().get(p.piece).is_none() || !(0.0..=1.0).contains(&p.fraction) {
                return Err(off(c, k));
            }
        }
    }
    let pieces_are_runs = !joins.iter().flatten().any(|b| *b);
    let most = sections.iter().map(|s| s.segs().len()).max().unwrap_or(0);
    let mut open: Vec<Open<C::Seg>> = Vec::new();
    let mut before: Option<(Vec3, Vec3)> = None;
    for (k, s) in sections.iter().enumerate() {
        let flags = joins.get(k);
        let mut o = if connectors.is_empty() {
            let mut pieces: Vec<Piece<C::Seg>> = s.segs().iter().copied().zip(0..).collect();
            if pieces_are_runs {
                halve_pieces(&mut pieces, most, by_rounding);
            }
            let joined = (0..pieces.len())
                .map(|i| i > 0 && flags.and_then(|f| f.get(i)).copied().unwrap_or(false))
                .collect();
            Open {
                pieces,
                joined,
                at: Vec::new(),
            }
        } else {
            cut_at(s, flags, connectors, k, loop_ends)?
        };
        if runs_against(before, ends(s, &o.pieces)) {
            let n = o.pieces.len();
            o.pieces = o
                .pieces
                .iter()
                .rev()
                .map(|(g, i)| (g.reversed(), *i))
                .collect();
            o.joined = reversed_joins(&o.joined);
            o.at = o.at.iter().map(|v| n.saturating_sub(*v)).collect();
        }
        before = ends(s, &o.pieces);
        open.push(o);
    }
    // The runs of each section, strip by strip.
    let order = connector_order(&open)?;
    let mut strips: Vec<Vec<Strip<C::Seg>>> = Vec::new();
    let mut bounding: Vec<Vec<usize>> = Vec::new();
    for o in &open {
        let mut bounds = vec![0usize];
        let mut owners: Vec<usize> = Vec::new();
        let mut last: Option<usize> = None;
        for c in &order {
            let v = o.at.get(*c).copied().unwrap_or(0);
            if last != Some(v) {
                bounds.push(v);
                owners.push(*c);
            }
            last = Some(v);
        }
        bounds.push(o.pieces.len());
        let mut these = Vec::new();
        for w in bounds.windows(2) {
            let &[lo, hi] = w else { continue };
            let hi = hi.max(lo);
            let pieces = o.pieces.get(lo..hi).unwrap_or(&[]);
            let flags = o.joined.get(lo..hi).unwrap_or(&[]);
            these.push(strip_runs(pieces, flags));
        }
        strips.push(these);
        bounding.push(owners);
    }
    let columns = strips.first().map_or(0, Vec::len);
    for j in 0..columns {
        let empty: Vec<bool> = strips
            .iter()
            .map(|s| s.get(j).is_none_or(Vec::is_empty))
            .collect();
        if let Some(s) = empty.iter().position(|e| *e) {
            if empty.iter().any(|e| !*e) {
                // The connectors either side of the strip meet on section `s` only.
                let owners = bounding.first().map_or(&[][..], Vec::as_slice);
                let left = j.checked_sub(1).and_then(|i| owners.get(i).copied());
                let right = owners.get(j).copied();
                let a = left.or(right).unwrap_or(0);
                let b = right.unwrap_or(a);
                return Err(SolidError::sweep(
                    OP,
                    SweepFailure::LoftConnectorsCoincide {
                        first: a.min(b),
                        second: a.max(b),
                        section: s,
                    },
                ));
            }
        }
        if connectors.is_empty() {
            continue;
        }
        let most = strips
            .iter()
            .map(|s| s.get(j).map_or(0, Vec::len))
            .max()
            .unwrap_or(0);
        for section in &mut strips {
            if let Some(runs) = section.get_mut(j) {
                halve_runs(runs, most, by_rounding);
            }
        }
    }
    // The matched sections, and the joints between their runs.
    let mut matched = Vec::new();
    let mut joints: Vec<Vec<Joint<C::Seg>>> = Vec::new();
    for (o, section) in open.iter().zip(&strips) {
        let (mut segs, mut from, mut joined): (Vec<C::Seg>, Vec<Vec<usize>>, Vec<bool>) =
            (Vec::new(), Vec::new(), Vec::new());
        let mut at_joint: Vec<Joint<C::Seg>> = Vec::new();
        if connectors.is_empty() {
            // As the pieces are: their runs are the skin's to make.
            for ((g, i), j) in o.pieces.iter().zip(&o.joined) {
                segs.push(*g);
                from.push(vec![*i]);
                joined.push(*j);
            }
            for run in section.iter().flatten() {
                if let Some(first) = run.first() {
                    at_joint.push((*first, false));
                }
            }
        } else {
            for (j, strip) in section.iter().enumerate() {
                for (r, run) in strip.iter().enumerate() {
                    if let Some(first) = run.first() {
                        // a strip's first run starts at a connector (or the section's start)
                        at_joint.push((*first, j > 0 && r == 0));
                    }
                    for (i, (g, n)) in run.iter().enumerate() {
                        segs.push(*g);
                        from.push(vec![*n]);
                        joined.push(i > 0);
                    }
                }
            }
        }
        if segs.len() > max_segments {
            return Err(SolidError::sweep(
                OP,
                SweepFailure::LoftMatchTooLarge {
                    segments: segs.len(),
                    most: max_segments,
                },
            ));
        }
        matched.push((segs, from, joined));
        joints.push(at_joint);
    }
    let owners = bounding.first().map_or(&[][..], Vec::as_slice);
    let shown = open_shown(sections, &open, &joints, connectors, owners);
    Ok((matched, shown))
}

/// The connectors open sections show: their starts and their ends, every connector given, and
/// every other joint between runs where the sections have as many (`joints[s]`: each run's first
/// piece and whether a connector is at its start; `owners`: the connector at each strip's start
/// after the first, in order).
fn open_shown<C: OpenSection>(
    sections: &[C],
    open: &[Open<C::Seg>],
    joints: &[Vec<Joint<C::Seg>>],
    connectors: &[Vec<SectionPoint>],
    owners: &[usize],
) -> Vec<ShownConnector> {
    let end = |start: bool| -> Option<Vec<SectionPoint>> {
        sections
            .iter()
            .zip(open)
            .map(|(s, o)| {
                let piece = if start {
                    o.pieces.first()?
                } else {
                    o.pieces.last()?
                };
                given_point(s, piece, start)
            })
            .collect()
    };
    let runs = joints.first().map_or(0, Vec::len);
    let alike = joints.iter().all(|j| j.len() == runs);
    let mut shown = Vec::new();
    if let Some(points) = end(true) {
        shown.push(ShownConnector {
            connector: None,
            vertex: 0,
            points,
        });
    }
    // Each connector's run joint: the strips' starts in order, the others where they meet one.
    let mut vertex_of: Vec<Option<usize>> = vec![None; connectors.len()];
    let mut strip = 0usize;
    for k in 1..runs {
        let at_connector = joints
            .first()
            .and_then(|j| j.get(k))
            .is_some_and(|(_, c)| *c);
        if at_connector {
            if let Some(slot) = owners.get(strip).and_then(|c| vertex_of.get_mut(*c)) {
                *slot = Some(k);
            }
            strip += 1;
            continue;
        }
        if !alike {
            continue;
        }
        let points = sections
            .iter()
            .zip(joints)
            .map(|(s, j)| given_point(s, &j.get(k)?.0, true))
            .collect::<Option<Vec<_>>>();
        if let Some(points) = points {
            shown.push(ShownConnector {
                connector: None,
                vertex: k,
                points,
            });
        }
    }
    let first = open.first();
    for (c, points) in connectors.iter().enumerate() {
        let place = |c: usize| first.and_then(|o| o.at.get(c).copied());
        // A connector at another's point, or at a section's start or end, takes its joint.
        let vertex = vertex_of.get(c).copied().flatten().or_else(|| {
            owners
                .iter()
                .find(|o| place(**o) == place(c))
                .and_then(|o| vertex_of.get(*o).copied().flatten())
        });
        let vertex = vertex.unwrap_or_else(|| if place(c) == Some(0) { 0 } else { runs });
        shown.push(ShownConnector {
            connector: Some(c),
            vertex,
            points: points.clone(),
        });
    }
    if let Some(points) = end(false) {
        shown.push(ShownConnector {
            connector: None,
            vertex: runs,
            points,
        });
    }
    shown.sort_by_key(|s| s.vertex);
    shown
}

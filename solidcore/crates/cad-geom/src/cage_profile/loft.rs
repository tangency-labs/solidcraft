//! The control cage of a loft through closed flat sections, for a subdivision surface that
//! passes through points set on every section.
//!
//! Each section is one closed chain of sampled curves in a plane of its own, read as an
//! extrusion reads its profile. [`lofted`] turns every section the same way round the loft,
//! which runs from the middle of one section to the middle of the next, and starts each where
//! it lies nearest to the one before, so that the loft does not twist: seen from their middles,
//! the start whose corners, or points at equal arc lengths for a section without corners, lie
//! least far from those of the one before, summed as squares. Sections with sharp corners pair
//! their corners, and a section without any may start anywhere on its outline.
//! Every section takes the same numbers of stations between its corners, so station `i` of one
//! is joined to station `i` of the next, and a corner to a corner all along the loft.
//!
//! Between the sections lie rings of controls. A ring takes a share of every section's ring of
//! controls: the weights of the natural cubic spline through the sections, whose knots lie as
//! far apart as the sections' middles, at the ring's place between two of them. Two sections
//! are joined in straight lines. The curve of a ring is weighed from its controls alike on
//! every ring, so each ring's curve passes through the spline's points on the sections' curves.
//! The rings are then solved along the loft as each section is solved around
//! ([`stack::stacked`]), and the surface passes through every ring's curve: through each
//! section at its own ring.
//!
//! Rails, open curves that touch every section, shape the rings between the sections before
//! they are solved along the loft ([`lofted_along`]): [`rails`]. A loft with rails takes two
//! segments at the least from each section to the next, so that a ring lies between them.
//!
//! Plain maths on points, with no kernel.
use super::{
    Chain, JOIN_TOLERANCE, MAX_LAYERS, MAX_SEGMENTS, Path, ProfileCage, REPEAT, Refused, Search,
    Section, closed_chain, length, outlined, rails, revolve::dips, shares, shares_from, spans,
    stack,
};
use crate::Aabb3;
use crate::polyline::Measured;
use crate::prelude::*;
use crate::ring::Ring;
use cad_values::Vec3;
use std::cmp::Ordering;

/// The most sections of a loft.
pub const MAX_SECTIONS: usize = 32;
/// The cosine of 85 degrees. A section whose normal lies further than that from the way of the
/// loft lies along the loft and not across it.
const EDGEWISE: f64 = 0.087_155_742_747_658_17;
/// The share of two sections' size that their middles lie apart at the least.
const APART: f64 = 1e-6;
/// The places on the outline of a section without corners where it may start, equal arc lengths
/// apart: a circle starts within 1.5 degrees of where it lies nearest to the section before.
const STARTS: usize = 256;

/// How sections are lofted. Lengths are in the unit of the points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loft {
    /// Segments around every section, 3 to [`MAX_SEGMENTS`]. Closed ends take an even number:
    /// an odd one is raised by one.
    pub segments: usize,
    /// Segments along the loft, 1 to [`MAX_LAYERS`], and at least one between two sections:
    /// two where the loft has rails. They are shared out by how far apart the sections lie.
    pub layers: usize,
    /// The change of direction, in degrees from 1 to 180, above which a section has a sharp
    /// corner.
    pub corner_angle: f64,
    /// Fill the first and the last section.
    pub caps: bool,
}

impl Loft {
    /// Whether both segment counts and the corner angle are in their ranges.
    #[must_use]
    pub fn in_range(&self) -> bool {
        (3..=MAX_SEGMENTS).contains(&self.segments)
            && (1..=MAX_LAYERS).contains(&self.layers)
            && (1.0..=180.0).contains(&self.corner_angle)
    }
}

/// Why sections were not lofted. Sections are numbered from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoftRefused {
    /// A segment count or the corner angle is outside its range.
    Settings,
    /// Fewer than two sections or more than [`MAX_SECTIONS`]: how many.
    Sections(usize),
    /// Fewer segments along the loft than gaps between this many sections.
    Layers(usize),
    /// A section is no closed flat outline, or takes no stations, or an end section takes no
    /// closed end: which one, and why an extrusion would refuse it too.
    Section(usize, Refused),
    /// A section has another number of sharp corners than the first.
    CornerCounts {
        /// The sharp corners of the first section.
        first: usize,
        /// The section that differs.
        section: usize,
        /// Its sharp corners.
        corners: usize,
    },
    /// The middles of these two sections lie at one place: two neighbours, or the two beside a
    /// section, between which the loft would turn back.
    Coincident(usize, usize),
    /// This section lies along the loft: within 5 degrees of the way from the section before
    /// it to the one after it.
    Edgewise(usize),
    /// The loft turns back at this section and would pass it backwards: the natural cubic
    /// spline through the sections' middles runs through it against its normal, which points
    /// from the section before it towards the one after it.
    Backward(usize),
    /// This section and the next meet: two neighbouring rings from one to the other share a
    /// point the surface passes through, or a control.
    Touching(usize),
    /// The sections lie so unevenly for the segments along the loft that the cage runs back
    /// along it.
    Uneven,
    /// Between this section and the next the loft folds through itself: two columns of the
    /// cage come together or pass one another between two of its rings, as where the spline
    /// through the sections swings past a narrow one and comes out inside out.
    Folded(usize),
    /// More rails than [`rails::MAX_RAILS`]: how many. Rails are numbered from 0.
    Rails(usize),
    /// Too few segments along the loft for its rails, which shape a ring between each two
    /// sections: how many segments the sections need at the least, two for each gap.
    RailLayers(usize),
    /// Between this section and the next the loft turns half round, so that no plane across
    /// it lies between theirs for a rail to pass.
    RailsTurn(usize),
    /// The curves of this rail join into no chain: why.
    Rail(usize, Refused),
    /// This rail closes on itself.
    RailClosed(usize),
    /// A rail does not reach the plane of a section, or crosses it more than
    /// [`rails::MAX_RAIL_CROSSINGS`] times.
    RailShort {
        /// The rail.
        rail: usize,
        /// The section whose plane it does not reach.
        section: usize,
    },
    /// Where a rail crosses the plane of a section, it lies further than
    /// [`rails::RAIL_REACH`] from the section's outline.
    RailMisses {
        /// The rail.
        rail: usize,
        /// The section it misses.
        section: usize,
        /// By how much, in thousandths of the unit of the points, rounded up: `u32::MAX` for
        /// more than that counts.
        thousandths: u32,
    },
    /// A rail does not touch the sections one after another in their order: it touches this
    /// section no further along than the one before it.
    RailOrder {
        /// The rail.
        rail: usize,
        /// The section it touches out of turn.
        section: usize,
    },
    /// Between this section and the next a rail does not pass the plane of a ring exactly
    /// once: it runs back along the loft, or the two sections lean against each other.
    RailTurnsBack {
        /// The rail.
        rail: usize,
        /// The section before the ring.
        section: usize,
    },
    /// Between this section and the next a stretch of a rail lies in the plane of a ring: it
    /// runs across the loft there and passes the ring at no one point.
    RailAlongRing {
        /// The rail.
        rail: usize,
        /// The section before the ring.
        section: usize,
    },
    /// These two rails lie less than one segment apart around the loft, the lower number
    /// first: where they touch a section, at a ring between two sections as far between
    /// their places on the two as the ring lies, or where their points lie square off such a
    /// ring as it is lofted without rails. Two rails that lie beyond one corner of such a
    /// ring both have that corner for their place, and are such.
    RailsClose(usize, usize),
    /// Between this section and the next no ring was found that passes through all the
    /// rails: moved pass after pass, a ring stopped coming nearer to its rails, or was moved
    /// as often as a ring is at the most, and still lies further than
    /// [`rails::RAIL_REACH`] from a rail.
    RailsUnmet {
        /// The first of the rails that the ring lies furthest from.
        rail: usize,
        /// The section before the ring.
        section: usize,
        /// By how much, in thousandths of the unit of the points, rounded up: `u32::MAX` for
        /// more than that counts.
        thousandths: u32,
    },
}

/// A section as it is read: running anticlockwise about its normal, which points along the
/// loft.
pub(super) struct Outline {
    /// Its stretches from one sharp corner to the next, each ending on the point the next one
    /// starts on. A section without corners is one stretch, once round and back onto its start.
    pub(super) spans: Vec<Vec<Vec3>>,
    /// It has no sharp corner.
    smooth: bool,
    /// The unit normal of its plane.
    pub(super) normal: Vec3,
}

impl Outline {
    /// How many sharp corners it has.
    pub(super) fn corners(&self) -> usize {
        if self.smooth { 0 } else { self.spans.len() }
    }

    /// The places that are compared with those of the section before, as seen from its middle
    /// `centre`: its sharp corners, or [`STARTS`] points at equal arc lengths from its start.
    fn marks(&self, centre: Vec3) -> Vec<Vec3> {
        let marks: Vec<Vec3> = match self.spans.as_slice() {
            [span] if self.smooth => {
                let (measured, total) = (Measured::new(span), length(span));
                let at = |step: usize| measured.along(total * step as f64 / STARTS as f64);
                (0..STARTS).filter_map(at).collect()
            }
            spans => spans
                .iter()
                .filter_map(|span| span.first().copied())
                .collect(),
        };
        marks.into_iter().map(|mark| mark - centre).collect()
    }

    /// Starts the section `shift` of its marks further on.
    fn start_at(&mut self, shift: usize) {
        match self.spans.as_mut_slice() {
            [span] if self.smooth => {
                *span = restarted(span, length(span) * shift as f64 / STARTS as f64);
            }
            spans => spans.rotate_left(shift.min(spans.len())),
        }
    }
}

/// The middle of the closed chain `points`, the mean of the middles of its sides, each weighed
/// by its length, and how far the chain reaches from there. Summed about the first point, so
/// that a small chain far from the origin keeps its digits.
pub(super) fn middle(points: &[Vec3]) -> (Vec3, f64) {
    let origin = points.first().copied().unwrap_or(Vec3::ZERO);
    let ring = Ring::new(points.to_vec());
    let (mut sum, mut total) = (Vec3::ZERO, 0.0);
    for (a, b) in ring.edges() {
        let long = a.dist(*b);
        sum += ((*a - origin) + (*b - origin)) * (0.5 * long);
        total += long;
    }
    let centre = if total > 0.0 {
        origin + sum / total
    } else {
        origin
    };
    let reach = points.iter().map(|point| point.dist(centre));
    (centre, reach.fold(0.0, f64::max))
}

/// From the middle of one section to that of another, each with its reach; `None` when the two
/// lie at one place.
fn apart(from: (Vec3, f64), to: (Vec3, f64)) -> Option<Vec3> {
    let way = to.0 - from.0;
    (way.len() > APART * (1.0 + from.1.max(to.1))).then_some(way)
}

/// How many of `marks` a section is started further on so that they lie nearest to `before`,
/// those of the section before it, mark by mark: the least sum of squared distances, and among
/// shifts that are as near, the smallest.
fn nearest_shift(before: &[Vec3], marks: &[Vec3]) -> usize {
    let cost = |shift: usize| -> f64 {
        let own = marks.iter().cycle().skip(shift);
        before.iter().zip(own).map(|(a, b)| (*b - *a).len2()).sum()
    };
    let mut best = (0, cost(0));
    for shift in 1..marks.len() {
        let cost = cost(shift);
        if cost < best.1 * (1.0 - 1e-9) {
            best = (shift, cost);
        }
    }
    best.0
}

/// The closed polyline `span`, which ends on its first point, from its point at the arc length
/// `start` once round and back onto that point.
fn restarted(span: &[Vec3], start: f64) -> Vec<Vec3> {
    let measured = Measured::new(span);
    let Some(from) = measured.along(start) else {
        return span.to_vec();
    };
    // The points beyond the start, then those up to it. The last point is the first again.
    let ahead = measured.marks().partition_point(|mark| *mark <= start);
    let once = span.len().saturating_sub(1);
    let beyond = span.iter().take(once).skip(ahead);
    let up_to = span.iter().take(ahead.min(once));
    let mut out = vec![from];
    for &point in beyond.chain(up_to) {
        if out.last().is_some_and(|last| last.dist(point) > REPEAT) {
            out.push(point);
        }
    }
    let more = out.len() > 1;
    match out.last_mut() {
        Some(last) if more && last.dist(from) <= REPEAT => *last = from,
        _ => out.push(from),
    }
    out
}

/// For each inner knot of the natural cubic spline whose knots lie `gaps` apart, its second
/// derivative there for the value 1 at one knot and 0 at all others, knot by knot. At the two
/// end knots a natural spline has none.
///
/// With `h` the gap before an inner knot and `k` the one after it, the second derivatives `m`
/// of three neighbouring knots and their values `y` meet
/// `h m[j-1] + 2 (h + k) m[j] + k m[j+1] = 6 ((y[j+1] - y[j]) / k - (y[j] - y[j-1]) / h)`:
/// solved by elimination along the diagonal, which outweighs the rest of its row.
fn bends(gaps: &[f64]) -> Vec<Vec<f64>> {
    let knots = gaps.len() + 1;
    let one = |knot: usize, at: usize| if knot == at { 1.0 } else { 0.0 };
    let mut uppers = Vec::new();
    let mut rows = Vec::<Vec<f64>>::new();
    let mut upper = 0.0;
    for (before, (&h, &k)) in gaps.iter().zip(gaps.iter().skip(1)).enumerate() {
        let knot = before + 1;
        let pivot = 2.0 * (h + k) - h * upper;
        let row = (0..knots).map(|at| {
            let right = 6.0
                * ((one(knot + 1, at) - one(knot, at)) / k - (one(knot, at) - one(before, at)) / h);
            let above = rows.last().and_then(|row| row.get(at));
            (right - h * above.copied().unwrap_or(0.0)) / pivot
        });
        let row: Vec<f64> = row.collect();
        upper = k / pivot;
        uppers.push(upper);
        rows.push(row);
    }
    let mut below = vec![0.0; knots];
    for (row, upper) in rows.iter_mut().zip(uppers).rev() {
        for (value, below) in row.iter_mut().zip(&below) {
            *value -= upper * below;
        }
        below.clone_from(row);
    }
    rows
}

/// The way the loft runs through each section between the first and the last: the first
/// derivative there of the natural cubic spline through the sections' `middles`, whose knots
/// lie `gaps` apart. Where the loft turns at a section, that leans towards the way of the
/// shorter of the two gaps beside it, and the way from the section before to the one after
/// towards that of the longer: through the second of three sections at heights 0, 10 and 5 the
/// spline runs downward, and the third lies above the first.
///
/// With `h` the gap before a knot, `m` the second derivatives ([`bends`]) and `y` the values,
/// the spline arrives at knot `j` with `(y[j] - y[j-1]) / h + h (m[j-1] + 2 m[j]) / 6`.
pub(super) fn headings(middles: &[(Vec3, f64)], gaps: &[f64]) -> Vec<Vec3> {
    // A bend weighs straight-line data to nothing, so the middles are taken from the first of
    // them: sections far from the origin keep their digits.
    let origin = middles.first().map_or(Vec3::ZERO, |(first, _)| *first);
    let bend = |row: &Vec<f64>| {
        let shares = row.iter().zip(middles);
        shares.fold(Vec3::ZERO, |sum, (&weight, (middle, _))| {
            sum + (*middle - origin) * weight
        })
    };
    let steps = middles.iter().zip(middles.iter().skip(1)).zip(gaps);
    let mut before = Vec3::ZERO;
    let mut headings = Vec::new();
    for ((((from, _), (to, _)), &gap), bend) in steps.zip(bends(gaps).iter().map(bend)) {
        headings.push((*to - *from) / gap + (before + bend * 2.0) * (gap / 6.0));
        before = bend;
    }
    headings
}

/// How far `points` reach along the axis X, Y or Z along which they reach furthest: the nominal
/// size of a loft, from the controls of its cage. Zero for no points; a point that is not
/// finite is left out.
#[must_use]
pub fn largest_extent(points: &[Vec3]) -> f64 {
    let size = points.iter().copied().collect::<Aabb3>().size();
    size.x.max(size.y).max(size.z)
}

/// For each ring of a loft, how much of each section it takes. The sections lie `gaps` apart,
/// and `counts` segments lie between each two of them, so that a ring lies on every section. A
/// ring between two sections lies at an even share of the way from one to the other and takes
/// the natural cubic spline's weights there: on a section it takes that section alone.
fn ring_weights(gaps: &[f64], counts: &[usize]) -> Vec<Vec<f64>> {
    let bends = bends(gaps);
    // The second derivative at a knot: none at the first and the last.
    let bend = |knot: usize, section: usize| {
        let row = knot.checked_sub(1).and_then(|inner| bends.get(inner));
        row.and_then(|row| row.get(section)).copied().unwrap_or(0.0)
    };
    let mut rings = Vec::new();
    for (gap, (&long, &count)) in gaps.iter().zip(counts).enumerate() {
        let last = gap + 1 == gaps.len();
        for step in 0..count + usize::from(last) {
            let to = step as f64 / count as f64;
            let from = 1.0 - to;
            let ring = (0..=gaps.len()).map(|section| {
                let own = if section == gap {
                    from
                } else if section == gap + 1 {
                    to
                } else {
                    0.0
                };
                let curved = (from * from * from - from) * bend(gap, section)
                    + (to * to * to - to) * bend(gap + 1, section);
                own + curved * (long * long / 6.0)
            });
            rings.push(ring.collect());
        }
    }
    rings
}

/// The first section after which the loft folds through itself before the next: where two
/// columns of the cage come together or pass one another between the two. `controls` are the
/// cage's rings of `around` controls, solved along the columns, with `counts` segments from
/// each section to the next.
///
/// Along the loft the curve of a column is a uniform cubic B-spline, so the way from one
/// column's curve to another's is the same spline over the ways between their controls, ring
/// by ring, and so is how far it reaches along any one direction. Beside the first and the
/// last ring, whose controls are held, a span takes the mirror image of its neighbour for the
/// control beyond. From one section to the next every pair of columns is measured along the
/// direction midway between its way on the one and on the other: at each ring, and in each
/// span where it reaches least between two rings ([`dips`]). Two columns whose way reaches no
/// further than [`JOIN_TOLERANCE`] there have met, or turned over: a loft that narrows to
/// nothing and comes out inside out, or one whose walls pass through each other.
pub(super) fn folds(controls: &[Vec3], around: usize, counts: &[usize]) -> Option<usize> {
    let last = (controls.len().checked_div(around).unwrap_or(0)).saturating_sub(1);
    let at = |ring: usize, column: usize| controls.get(ring * around + column).copied();
    // From one column to another in a ring of controls.
    let across = |ring: usize, [from, to]: [usize; 2]| {
        at(ring, to).zip(at(ring, from)).map(|(to, from)| to - from)
    };
    // The ways between the controls of the span from `ring` to the next, and from where that
    // span starts on the two curves.
    let span = |ring: usize, pair: [usize; 2]| {
        let (near, far) = across(ring, pair).zip(across(ring + 1, pair))?;
        let before = ring.checked_sub(1).and_then(|ring| across(ring, pair));
        let before = before.unwrap_or(near * 2.0 - far);
        let after = across(ring + 2, pair).unwrap_or(far * 2.0 - near);
        Some((
            [before, near, far, after],
            (before + near * 4.0 + far) / 6.0,
        ))
    };
    let folded = |first: usize, count: usize, pair: [usize; 2]| {
        // The last ring is its own control.
        let on = |ring: usize| match span(ring, pair) {
            Some((_, start)) => Some(start),
            None => across(ring, pair),
        };
        let units = |(here, there): (Vec3, Vec3)| here.normalized().zip(there.normalized());
        let ends = on(first).zip(on(first + count)).and_then(units);
        // Two ways that point against each other have turned over between the sections.
        let Some(way) = ends.and_then(|(here, there)| (here + there).normalized()) else {
            return true;
        };
        let short = |reach: f64| reach <= JOIN_TOLERANCE;
        (first..first + count).any(|ring| {
            span(ring, pair).is_some_and(|(ways, start)| {
                short(start.dot(way)) || dips(ways.map(|across| across.dot(way)), JOIN_TOLERANCE)
            })
        })
    };
    let pairs = (0..around).flat_map(|from| (from + 1..around).map(move |to| [from, to]));
    let mut first = 0;
    counts.iter().position(|&count| {
        let folds = first + count <= last && pairs.clone().any(|pair| folded(first, count, pair));
        first += count;
        folds
    })
}

/// The cage of the loft through `sections` in their order. Each is one closed chain of paths,
/// as [`super::extruded`] takes one, in a plane of its own that the loft passes through.
pub fn lofted(sections: &[Vec<Path>], loft: &Loft) -> Result<ProfileCage, LoftRefused> {
    lofted_along(sections, &[], loft)
}

/// [`lofted`], with the rings between the sections shaped by `rails`: each one open chain of
/// paths that touches every section ([`rails`]). Without rails it is [`lofted`].
pub fn lofted_along(
    sections: &[Vec<Path>],
    rails: &[Vec<Path>],
    loft: &Loft,
) -> Result<ProfileCage, LoftRefused> {
    let count = sections.len();
    if !loft.in_range() {
        return Err(LoftRefused::Settings);
    }
    if !(2..=MAX_SECTIONS).contains(&count) {
        return Err(LoftRefused::Sections(count));
    }
    // A rail shapes rings, and a ring lies between two sections only where two segments do.
    if !rails.is_empty() && loft.layers < 2 * (count - 1) {
        return Err(LoftRefused::RailLayers(2 * (count - 1)));
    }
    if loft.layers + 1 < count {
        return Err(LoftRefused::Layers(count));
    }
    let segments = loft.segments + usize::from(loft.caps && loft.segments % 2 == 1);
    let of = |section: usize| move |refused: Refused| LoftRefused::Section(section, refused);
    let chains = sections.iter().enumerate();
    let chains = chains.map(|(section, paths)| closed_chain(paths).map_err(of(section)));
    let chains: Vec<Chain> = chains.collect::<Result<_, _>>()?;
    let middles: Vec<(Vec3, f64)> = chains.iter().map(|chain| middle(&chain.points)).collect();
    let mut gaps = Vec::new();
    for (section, (from, to)) in middles.iter().zip(middles.iter().skip(1)).enumerate() {
        let way = apart(*from, *to).ok_or(LoftRefused::Coincident(section, section + 1))?;
        gaps.push(way.len());
    }
    let headings = headings(&middles, &gaps);
    let mut outlines = Vec::new();
    // One budget for whether the sections meet themselves, shared by all of them, so that a
    // loft takes no longer to read than one section can.
    let mut search = Search::default();
    for (section, (chain, paths)) in chains.into_iter().zip(sections).enumerate() {
        // The loft passes a section on its way from the one before it to the one after it, and
        // leaves its first and arrives at its last on the way between the two at that end.
        let (before, after) = (section.saturating_sub(1), (section + 1).min(count - 1));
        let ends = middles.get(before).zip(middles.get(after));
        let way = ends.and_then(|(from, to)| apart(*from, *to));
        let way = way.ok_or(LoftRefused::Coincident(before, after))?;
        let (source, turns, normal) =
            outlined(chain, paths, Some(way), &mut search).map_err(of(section))?;
        if normal.dot(way) < EDGEWISE * way.len() {
            return Err(LoftRefused::Edgewise(section));
        }
        // Where the loft turns back, it runs through a section against the way from the one
        // before it to the one after it. The first and the last section are turned along the
        // gap beside them. A heading that is not a number counts as running back.
        let heading = section.checked_sub(1).and_then(|inner| headings.get(inner));
        let backward =
            |heading: &Vec3| normal.dot(*heading).partial_cmp(&0.0) != Some(Ordering::Greater);
        if heading.is_some_and(backward) {
            return Err(LoftRefused::Backward(section));
        }
        let (spans, smooth) = spans(&source, &turns, true, loft.corner_angle.to_radians());
        outlines.push(Outline {
            spans,
            smooth,
            normal,
        });
    }
    let corners = outlines.first().map_or(0, Outline::corners);
    let differs = |(_, outline): &(usize, &Outline)| outline.corners() != corners;
    if let Some((section, outline)) = outlines.iter().enumerate().find(differs) {
        return Err(LoftRefused::CornerCounts {
            first: corners,
            section,
            corners: outline.corners(),
        });
    }
    if corners > segments {
        return Err(LoftRefused::Section(0, Refused::Corners(corners)));
    }
    // Each section starts where it lies nearest to the one before it, as that one starts.
    let mut before: Option<Vec<Vec3>> = None;
    for (outline, (centre, _)) in outlines.iter_mut().zip(&middles) {
        let mut marks = outline.marks(*centre);
        if let Some(before) = &before {
            let shift = nearest_shift(before, &marks);
            outline.start_at(shift);
            let count = marks.len();
            marks.rotate_left(shift.min(count));
        }
        before = Some(marks);
    }
    // Every section takes the same numbers of segments between its corners: by the share of
    // its outline that each stretch has, added up over the sections.
    let mut parts = vec![0.0; outlines.first().map_or(0, |outline| outline.spans.len())];
    for outline in &outlines {
        let lengths: Vec<f64> = outline.spans.iter().map(|span| length(span)).collect();
        let whole: f64 = lengths.iter().sum();
        for (part, long) in parts.iter_mut().zip(lengths) {
            *part += long / whole;
        }
    }
    let parts = shares(&parts, segments);
    let read = outlines.iter().enumerate().map(|(section, outline)| {
        Section::from_spans(&outline.spans, &parts, outline.smooth, true).map_err(of(section))
    });
    let read: Vec<Section> = read.collect::<Result<_, _>>()?;
    // Without rails one segment at the least from each section to the next, as ever; with
    // rails two, so that every rail has a ring to shape between each two sections.
    let counts = if rails.is_empty() {
        shares(&gaps, loft.layers)
    } else {
        shares_from(&gaps, loft.layers, 2)
    };
    let weights = ring_weights(&gaps, &counts);
    // Every ring weighs the sections' stations or controls alike. The sections are solved
    // around alike, so each ring's controls make a curve through its stations.
    let blend = |points: fn(&Section) -> &[Vec3]| -> Vec<Vec<Vec3>> {
        let ring = |weights: &Vec<f64>| {
            let mut ring = vec![Vec3::ZERO; segments];
            for (section, &weight) in read.iter().zip(weights) {
                for (point, own) in ring.iter_mut().zip(points(section)) {
                    *point += *own * weight;
                }
            }
            ring
        };
        weights.iter().map(ring).collect()
    };
    let mut through = blend(|section| section.controls.as_slice());
    let mut stations = blend(|section| section.stations.as_slice());
    let sharp = read.first().map_or(&[][..], |section| &section.sharp);
    if !rails.is_empty() {
        let rings = rails::Rings {
            outlines: &outlines,
            parts: &parts,
            sharp,
            counts: &counts,
        };
        rails::follow(rails, &rings, &mut through, &mut stations)?;
    }
    // From each point to the one of its column in the next ring.
    let steps = |points: &[Vec3]| -> Vec<Vec3> {
        let next = points.iter().skip(segments);
        points.iter().zip(next).map(|(a, b)| *b - *a).collect()
    };
    let along = steps(&through.concat());
    // A step that is not a number counts as short and as running back.
    let short = |step: &Vec3| step.len().partial_cmp(&JOIN_TOLERANCE) != Some(Ordering::Greater);
    let at = steps(&stations.concat()).iter().position(short);
    if let Some(at) = at.into_iter().chain(along.iter().position(short)).min() {
        // The ring it is in, and the section that ring follows.
        let ring = at / segments;
        let mut reached = 0;
        let gap = counts.iter().position(|count| {
            reached += count;
            ring < reached
        });
        return Err(LoftRefused::Touching(gap.unwrap_or(0)));
    }
    // Seen against the loft every ring runs anticlockwise, and the next ring lies further
    // along: a side quad faces outward as it is.
    let mut cage = stack::stacked(stack::Stack {
        rings: through,
        sharp,
        columns: stack::Columns::Closed,
        closed: false,
        solve: true,
        keep: true,
    });
    let solved = steps(&cage.points);
    if solved
        .iter()
        .zip(&along)
        .any(|(control, point)| control.dot(*point).partial_cmp(&0.0) != Some(Ordering::Greater))
    {
        return Err(LoftRefused::Uneven);
    }
    if let Some(gap) = folds(&cage.points, segments, &counts) {
        return Err(LoftRefused::Folded(gap));
    }
    if loft.caps {
        // A section's grid runs anticlockwise about its normal, which points along the loft:
        // out of the last section, and into the first.
        let ends = [(0, 0, false), (count - 1, loft.layers, true)];
        for (section, ring, keep) in ends {
            let (Some(end), Some(outline)) = (read.get(section), outlines.get(section)) else {
                continue;
            };
            let normal = outline.normal;
            stack::capped(
                &mut cage,
                &end.controls,
                &end.sharp,
                normal,
                [(ring, keep)],
                |_, at| at,
            )
            .map_err(of(section))?;
        }
    }
    Ok(cage)
}

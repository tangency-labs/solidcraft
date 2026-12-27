//! Contacts between a guide and sections without a distinct crossing plane.
//! Keep separate crossings until the neighbouring wires can disambiguate them.

use super::{invalid, plain_of, Anchor, NurbCurve, Plain, Point3, Result, SectionCurve, Side};
use crate::geom::geom_utility::p1::segment_point_distance;
use crate::geom::geom_utility::p2::segment_segment_closest_point;
use crate::nurbs::crv_geom::{Polyline, ToleranceKind};
use crate::nurbs::crv_nurb::Projection;

// Bound storage and pair comparisons for a rail running along a wire.
const MAX_CONTACTS: usize = 1 << 16;
const MAX_PAIRS: usize = 1 << 20;

/// All the contacts on one section. A fixed crossing needs no hull test.
pub(super) struct Row {
    anchors: Vec<Anchor>,
    hull: Vec<Point3>,
}

impl Row {
    pub(super) fn fixed(anchor: Anchor) -> Self {
        Self {
            anchors: vec![anchor],
            hull: Vec::new(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.anchors.is_empty()
    }

    fn shares_plane(&self, other: &Self, tol: f64) -> bool {
        if self.hull.is_empty() || other.hull.is_empty() {
            return false;
        }
        let points: Vec<_> = self.hull.iter().chain(&other.hull).copied().collect();
        super::side_planes::plane_through(&points, tol).is_some()
    }
}

/// The rail chords locate candidates only. A polyline is exact. For a curved
/// guide include the chord error in the search, then test the curve itself.
pub(super) struct Guide {
    chords: Polyline,
    curve: Option<NurbCurve>,
    error: f64,
}

impl Guide {
    pub(super) fn new(plain: &Plain, tol: f64) -> Result<Self> {
        let curve = plain.nurb()?;
        let linear = plain.degree == 1 && !plain.is_rational();
        let error = if linear { 0.0 } else { tol * 0.5 };
        let chords = curve.approx_with_polyline(error, ToleranceKind::Absolute)?;
        Ok(Self {
            chords,
            curve: (!linear).then_some(curve),
            error,
        })
    }

    pub(super) fn contacts(&self, curves: &[(Plain, NurbCurve)], tol: f64) -> Result<Row> {
        let mut out = Vec::new();
        let search = tol + self.error;
        for (i, (plain, curve)) in curves.iter().enumerate() {
            let (lo, hi) = curve.param_bounds();
            let bounds = curve.bbox()?;
            let start = curve.eval(lo, Side::Left)?;
            let end = curve.eval(hi, Side::Left)?;
            for (points, params) in self
                .chords
                .points
                .windows(2)
                .zip(self.chords.params.windows(2))
            {
                let (&[a, b], &[ta, tb]) = (points, params) else {
                    continue;
                };
                let d = b - a;
                // Reject a span only if its whole control hull is on one side.
                if a.x.max(b.x) < bounds.xl - search
                    || a.x.min(b.x) > bounds.xr + search
                    || a.y.max(b.y) < bounds.yb - search
                    || a.y.min(b.y) > bounds.yt + search
                    || a.z.max(b.z) < bounds.zn - search
                    || a.z.min(b.z) > bounds.zf + search
                {
                    continue;
                }
                let mut add = |u: f64, s: f64| -> Result<()> {
                    let on = curve.eval(u, Side::Left)?;
                    // The transverse speed converts the distance tolerance
                    // to uncertainty in the wire parameter at this crossing.
                    let tangent = *curve
                        .derivs(u, Side::Left, 1)?
                        .get(1)
                        .ok_or_else(|| invalid("a curve's derivative"))?
                        * (hi - lo);
                    let speed = d
                        .unitize()
                        .map_or(tangent, |axis| tangent.cross(axis))
                        .length();
                    let band = if speed > tol { tol / speed } else { 1.0 };
                    let mut record = |t, hit: Point3| {
                        if hit.distance(on) <= tol {
                            out.push(Anchor {
                                band: Some(band),
                                g: i as f64 + (u - lo) / (hi - lo),
                                nudge: on - hit,
                                t,
                                hit,
                            });
                        }
                    };
                    if let Some(rail) = &self.curve {
                        for t in rail.places_near(on, tol)? {
                            record(t, rail.eval(t, Side::Left)?);
                        }
                    } else {
                        record(ta + s * (tb - ta), a + d * s);
                    }
                    if out.len() > MAX_CONTACTS {
                        return Err(invalid("too many contacts between a guide and a section"));
                    }
                    Ok(())
                };
                // Keep wire vertices even when the rail passes a little closer
                // farther along the same leg. They are shared by adjacent legs.
                for (u, p) in [(lo, start), (hi, end)] {
                    let (distance, s) = segment_point_distance(a, b, p);
                    if distance <= search {
                        add(u, s)?;
                        if p.distance(a) <= search {
                            add(u, 0.0)?;
                        }
                        if p.distance(b) <= search {
                            add(u, 1.0)?;
                        }
                    }
                }
                if plain.degree == 1 && plain.points.len() == 2 && !plain.is_rational() {
                    let near = segment_segment_closest_point(a, b, start, end, 0.0)?;
                    for (&s, &f) in near.params1.iter().zip(&near.params2).take(near.count) {
                        add(lo + (hi - lo) * f, s)?;
                    }
                    for (p, s) in [(a, 0.0), (b, 1.0)] {
                        let (_, f) = segment_point_distance(start, end, p);
                        add(lo + (hi - lo) * f, s)?;
                    }
                } else {
                    // In projection along the segment, distance to its line
                    // is distance to a point. Find every separate passage,
                    // including returns on the same spline. The finite segment
                    // also has two end caps.
                    if let Ok(n) = d.unitize() {
                        let projected = curve.project_onto_plane(a, n, n, Projection::Parallel)?;
                        for u in projected.places_near(a, search)? {
                            let (_, s) = segment_point_distance(a, b, curve.eval(u, Side::Left)?);
                            add(u, s)?;
                        }
                    }
                    for (p, s) in [(a, 0.0), (b, 1.0)] {
                        for u in curve.places_near(p, search)? {
                            add(u, s)?;
                        }
                    }
                }
            }
        }
        out.sort_by(|a, b| a.t.total_cmp(&b.t).then(a.g.total_cmp(&b.g)));
        out.dedup_by(|a, b| a.g == b.g && a.t == b.t);
        Ok(Row {
            anchors: out,
            hull: curves
                .iter()
                .flat_map(|(c, _)| c.points.iter().copied())
                .collect(),
        })
    }
}

/// The adapter opens a ring at its first contact, so the same point can
/// start either route. Measure each route by length, independent of how
/// many segments the user drew on either side.
struct Ring<'a> {
    guide: &'a Guide,
    lengths: Vec<f64>,
}

impl<'a> Ring<'a> {
    fn new(guide: &'a Guide, tol: f64) -> Option<Self> {
        let points = &guide.chords.points;
        if points.len() < 3 || points.first()?.distance(*points.last()?) > tol {
            return None;
        }
        let mut lengths = vec![0.0];
        let mut length = 0.0;
        for (a, b) in points.iter().zip(points.iter().skip(1)) {
            length += a.distance(*b);
            lengths.push(length);
        }
        Some(Self { guide, lengths })
    }

    fn position(&self, anchor: &Anchor, tol: f64) -> Result<f64> {
        if let Some(curve) = &self.guide.curve {
            return curve.arc_length(
                curve.param_bounds().0,
                anchor.t,
                tol,
                ToleranceKind::Absolute,
            );
        }
        let chords = &self.guide.chords;
        let i = chords
            .params
            .partition_point(|&t| t <= anchor.t)
            .saturating_sub(1);
        let (Some(&start), Some(&length)) = (chords.points.get(i), self.lengths.get(i)) else {
            return Err(invalid("a closed guide rail's parameter"));
        };
        Ok(length + start.distance(anchor.hit))
    }
}

/// A path through the contacts, one per section. Tracking both directions
/// avoids choosing the orientation from an overhanging end.
#[derive(Clone, Copy)]
struct Path {
    travel: f64,
    start: f64,
    span: f64,
    gap: f64,
    previous: usize,
}

impl Path {
    fn score(self, closed: bool) -> (f64, f64, f64) {
        if closed {
            (self.span, self.travel, self.gap)
        } else {
            (self.travel, -self.span, self.gap)
        }
    }
}

fn competing(row: &[Anchor]) -> bool {
    let lo = row.iter().map(|a| a.g).fold(f64::INFINITY, f64::min);
    row.iter().any(|a| a.g > lo.floor() + 1.0)
}

pub(super) fn select(rows: &[Row], guide: Option<&Guide>, tol: f64) -> Result<Vec<Anchor>> {
    let mut budget = MAX_PAIRS;
    let mut shared = vec![false];
    for (a, b) in rows.iter().zip(rows.iter().skip(1)) {
        budget = budget
            .checked_sub(a.anchors.len().saturating_mul(b.anchors.len()))
            .ok_or_else(|| invalid("too many contacts to match a guide across sections"))?;
        shared.push(a.shares_plane(b, tol));
    }
    let ring = guide.and_then(|g| Ring::new(g, tol));
    let better = |a: Path, b: Path| a.score(ring.is_some()) < b.score(ring.is_some());
    let ambiguous: Vec<_> = rows.iter().map(|r| competing(&r.anchors)).collect();
    let mut unrelated = false;
    let mut best: Option<(bool, Path, Vec<Anchor>)> = None;
    for forward in [true, false] {
        let mut paths: Vec<Vec<Option<Path>>> = Vec::new();
        for (i, (row, &coplanar)) in rows.iter().zip(&shared).enumerate() {
            let mut next = Vec::new();
            for b in &row.anchors {
                let position = match &ring {
                    Some(ring) => ring.position(b, tol)?,
                    None => b.t,
                };
                let mut path = None;
                if let Some(prev) = paths.last() {
                    let before = rows.get(i - 1).ok_or_else(|| invalid("a loft section"))?;
                    for (j, (a, cost)) in before.anchors.iter().zip(prev).enumerate() {
                        let Some(cost) = cost else { continue };
                        let advance = if forward { b.t - a.t } else { a.t - b.t };
                        if advance <= 0.0 {
                            continue;
                        }
                        // On coplanar wires a crossing on an unrelated leg
                        // cannot stand in for a missed contact. A vertex can
                        // guide either incident leg. Plane crossings already
                        // locate their stations independently.
                        if let (true, Some(da), Some(db)) = (coplanar, a.band, b.band) {
                            // With competing legs, a shared curve alone
                            // cannot justify jumping to a different station.
                            let multiple = ambiguous.get(i - 1) == Some(&true)
                                || ambiguous.get(i) == Some(&true);
                            if a.g.min(b.g).floor() + 1.0 < a.g.max(b.g)
                                || (multiple && (a.g - b.g).abs() > da + db)
                            {
                                unrelated = true;
                                continue;
                            }
                        }
                        let candidate = Path {
                            travel: cost.travel + (b.g - a.g).abs(),
                            start: cost.start,
                            span: (position - cost.start).abs(),
                            gap: cost.gap + b.nudge.length(),
                            previous: j,
                        };
                        if path.is_none_or(|p| better(candidate, p)) {
                            path = Some(candidate);
                        }
                    }
                } else {
                    path = Some(Path {
                        travel: 0.0,
                        start: position,
                        span: 0.0,
                        gap: b.nudge.length(),
                        previous: 0,
                    });
                }
                next.push(path);
            }
            paths.push(next);
        }
        let Some(last) = paths.last() else { continue };
        for (mut j, cost) in last.iter().enumerate() {
            let Some(cost) = cost else { continue };
            let replaces = match &best {
                None => true,
                Some((true, p, _)) if ring.is_some() && !forward => cost.span + tol < p.span,
                Some((_, p, _)) => better(*cost, *p),
            };
            if !replaces {
                continue;
            }
            let mut anchors = Vec::new();
            for (row, step) in rows.iter().zip(&paths).rev() {
                let (Some(&a), Some(Some(p))) = (row.anchors.get(j), step.get(j)) else {
                    return Err(invalid("a rail's anchors"));
                };
                anchors.push(a);
                j = p.previous;
            }
            anchors.reverse();
            best = Some((forward, *cost, anchors));
        }
    }
    best.map(|(_, _, a)| a).ok_or_else(|| {
        if unrelated {
            invalid("a guide rail must meet corresponding curves in section order")
        } else {
            invalid("a guide rail turns back between sections: it has to run on from one section to the next")
        }
    })
}

/// A contact on a polyline guide, for callers placing their own loft stations.
#[derive(Clone, Copy)]
pub struct RailContact {
    /// Segment index and fraction along it.
    pub at: (usize, f64),
    /// Section curve index plus its parameter fraction.
    pub g: f64,
    /// Point on the section.
    pub on: [f64; 3],
    /// Point on the guide.
    pub hit: [f64; 3],
}

/// A wire needing a direct search, or the fixed crossing of a distinct plane.
pub enum GuideSection {
    /// Matched section curves, in wire order.
    Wire(Vec<SectionCurve>),
    /// A crossing already admitted by the caller.
    Crossing(RailContact),
}

/// The result of matching a polyline to a sequence of sections.
pub enum RailMatch {
    /// One contact per section, in section order.
    Contacts(Vec<RailContact>),
    /// Index of the first section without a contact, for the caller's diagnostic.
    Missed(usize),
}

/// Match a polyline to ordered sections, keeping fixed plane crossings.
/// A single section gives its first contact, for opening a closed guide.
///
/// # Errors
/// Invalid input for an invalid curve or tolerance or no consistent contacts.
pub fn polyline_contacts(
    points: &[[f64; 3]],
    sections: &[GuideSection],
    tol: f64,
) -> Result<RailMatch> {
    if points.len() < 2
        || !tol.is_finite()
        || tol <= 0.0
        || points.iter().flatten().any(|x| !x.is_finite())
    {
        return Err(invalid("a polyline guide and a positive tolerance"));
    }
    let guide = Guide {
        chords: Polyline {
            points: points.iter().copied().map(Point3::from).collect(),
            params: (0..points.len()).map(|i| i as f64).collect(),
        },
        curve: None,
        error: 0.0,
    };
    let mut rows = Vec::new();
    for (i, section) in sections.iter().enumerate() {
        let row = match section {
            GuideSection::Wire(wire) => {
                let curves = wire
                    .iter()
                    .map(|c| {
                        let plain = plain_of(c)?;
                        let nurb = plain.nurb()?;
                        Ok((plain, nurb))
                    })
                    .collect::<Result<Vec<_>>>()?;
                guide.contacts(&curves, tol)?
            }
            GuideSection::Crossing(c) => {
                if c.at.0 >= points.len() - 1
                    || !(0.0..=1.0).contains(&c.at.1)
                    || !c.g.is_finite()
                    || c.g < 0.0
                    || c.hit.iter().chain(&c.on).any(|x| !x.is_finite())
                {
                    return Err(invalid("a guide rail plane crossing"));
                }
                let hit = Point3::from(c.hit);
                Row::fixed(Anchor {
                    band: None,
                    g: c.g,
                    nudge: Point3::from(c.on) - hit,
                    t: c.at.0 as f64 + c.at.1,
                    hit,
                })
            }
        };
        if row.is_empty() {
            return Ok(RailMatch::Missed(i));
        }
        rows.push(row);
    }
    let anchors = if let [row] = rows.as_slice() {
        vec![*row
            .anchors
            .first()
            .ok_or_else(|| invalid("a guide rail misses the section"))?]
    } else {
        select(&rows, Some(&guide), tol)?
    };
    Ok(RailMatch::Contacts(
        anchors
            .into_iter()
            .map(|a| {
                let index = (a.t as usize).min(points.len() - 2);
                RailContact {
                    at: (index, a.t - index as f64),
                    g: a.g,
                    on: (a.hit + a.nudge).to_array(),
                    hit: a.hit.to_array(),
                }
            })
            .collect(),
    ))
}

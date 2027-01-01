//! Paper geometry for a centre mark. The caller projects the circle into the view first.
//! Both the radii and overshoot given here are paper millimetres. Styling,
//! reference resolution and gaps against other annotations belong to the scene builder.

use std::cell::Cell;
use std::ops::Range;

use cad_geom::circle_points::{cross_turn, gapped_cross, radial_through, turned_about};
use cad_values::{Seg2, Vec2, Vec3};
use solidcraft_geom::{Aabb3, Bvh};
use solidcraft_math::prelude::*;

use crate::paper_gaps;
use solidcraft_geom::paper::{MAX_COORDINATE_MM, MAX_SIDE_MM};

/// A centre mark that cannot be represented on the paper scene.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("centre mark: {0}")]
pub struct Invalid(pub &'static str);

/// Two perpendicular, view-aligned strokes through `centre_mm`. The strokes each reach
/// `overshoot_mm` beyond the circle on both sides. A caller applies view scale to the circle,
/// not to the overshoot. Each returned segment is a complete path for the paper scene's line
/// style; no dashes or interruption gaps are baked into the geometry.
pub fn strokes(centre_mm: Vec2, radius_mm: f64, overshoot_mm: f64) -> Result<[Seg2; 2], Invalid> {
    strokes_ends(centre_mm, radius_mm, [overshoot_mm; 4])
}

/// [`strokes`] with each arm its own overshoot past the circle, by +x, +y, -x and -y, as a drag on
/// the sheet sets them. The first stroke runs from the -x end to the +x end, the second from the -y
/// end to the +y end. With every overshoot the same, the strokes are [`strokes`]'s to the bit.
pub fn strokes_ends(centre_mm: Vec2, radius_mm: f64, overshoot_mm: [f64; 4]) -> Result<[Seg2; 2], Invalid> {
    projected_strokes(centre_mm, [radius_mm; 2], overshoot_mm)
}

/// As [`strokes_ends`], with the distance to the projected rim along each sheet axis.
pub fn projected_strokes(centre_mm: Vec2, radii_mm: [f64; 2], overshoot_mm: [f64; 4]) -> Result<[Seg2; 2], Invalid> {
    if !centre_mm.is_finite() {
        return Err(Invalid("the centre must be finite"));
    }
    if !radii_mm.iter().all(|r| r.is_finite() && *r > 0.0) {
        return Err(Invalid("the paper radius must be finite and above zero"));
    }
    if !overshoot_mm.iter().all(|o| o.is_finite() && (0.0..=MAX_SIDE_MM).contains(o)) {
        return Err(Invalid("the paper overshoot must be finite and between zero and the maximum sheet side"));
    }
    paper_gaps::projected_centre_cross([centre_mm.x, centre_mm.y], radii_mm, overshoot_mm)
        .map(|strokes| strokes.map(|[a, b]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) }))
        .ok_or(Invalid("the mark must have length and fit within the paper scene's coordinate limit"))
}

/// [`strokes_ends`] in a drawing's centre style. With no `gap_mm` it is the plain cross, the two
/// strokes of [`strokes_ends`] to the bit. With a gap, the four arms come first, along +x, +y, -x
/// and -y, each from its inner end out; then the small cross, `mark_mm` across, along x and then
/// along y, unless `mark_mm` is 0 ([`gapped_cross`]). A circle too small for an arm to reach past the
/// gap keeps the plain cross. Both lengths are paper millimetres, as the overshoot is.
pub fn styled_strokes(centre_mm: Vec2, radius_mm: f64, overshoot_mm: [f64; 4], gap_mm: f64, mark_mm: f64) -> Result<Vec<Seg2>, Invalid> {
    projected_styled_strokes(centre_mm, [radius_mm; 2], overshoot_mm, gap_mm, mark_mm)
}

/// As [`styled_strokes`], with the distance to the projected rim along each of the mark's two axes.
pub fn projected_styled_strokes(
    centre_mm: Vec2,
    radii_mm: [f64; 2],
    overshoot_mm: [f64; 4],
    gap_mm: f64,
    mark_mm: f64,
) -> Result<Vec<Seg2>, Invalid> {
    let plain = projected_strokes(centre_mm, radii_mm, overshoot_mm)?;
    if ![gap_mm, mark_mm].iter().all(|v| v.is_finite() && (0.0..=MAX_SIDE_MM).contains(v)) {
        return Err(Invalid("the centre style's gap and mark size must be finite and between zero and the maximum sheet side"));
    }
    if gap_mm <= 0.0 {
        return Ok(plain.to_vec());
    }
    let line = |[a, b]: [Vec2; 2]| Seg2::Line { a, b };
    // Each arm's whole length from the centre: the rim can be nearer along one axis than the other.
    let ([rx, ry], [px, py, nx, ny]) = (radii_mm, overshoot_mm);
    Ok(match gapped_cross(centre_mm, 0.0, [rx + px, ry + py, rx + nx, ry + ny], mark_mm, gap_mm) {
        Some((arms, small)) => arms.into_iter().chain(small.into_iter().filter(|_| mark_mm > 0.0)).map(line).collect(),
        None => plain.to_vec(),
    })
}

/// [`styled_strokes`] turned about the centre to lie along a straight edge whose ends on paper are
/// `along`: the +x arm along the edge's way nearest the sheet's +x, the others a quarter turn apart,
/// in the same order ([`cross_turn`]). The caller has found the edge straight and not end on in
/// its view; one with no length on paper leaves the mark on the sheet's axes.
pub fn turned_strokes(
    centre_mm: Vec2,
    radius_mm: f64,
    overshoot_mm: [f64; 4],
    gap_mm: f64,
    mark_mm: f64,
    along: [Vec2; 2],
) -> Result<Vec<Seg2>, Invalid> {
    projected_turned_strokes(centre_mm, [radius_mm; 2], overshoot_mm, gap_mm, mark_mm, along)
}

/// As [`turned_strokes`], with the distance to the projected rim along each of the turned arms.
pub fn projected_turned_strokes(
    centre_mm: Vec2,
    radii_mm: [f64; 2],
    overshoot_mm: [f64; 4],
    gap_mm: f64,
    mark_mm: f64,
    along: [Vec2; 2],
) -> Result<Vec<Seg2>, Invalid> {
    let strokes = projected_styled_strokes(centre_mm, radii_mm, overshoot_mm, gap_mm, mark_mm)?;
    let Some(x) = cross_turn(along, 0.0) else { return Ok(strokes) };
    // Turned, an arm can reach past the scene's limit along an axis where it fitted before.
    let turn = |p| Some(turned_about(centre_mm, x, p)).filter(|p: &Vec2| p.is_finite() && p.x.abs().max(p.y.abs()) <= MAX_COORDINATE_MM);
    let unfit = || Invalid("the mark must fit within the paper scene's coordinate limit");
    strokes
        .into_iter()
        .map(|stroke| match stroke {
            Seg2::Line { a, b } => Ok(Seg2::Line { a: turn(a).ok_or_else(unfit)?, b: turn(b).ok_or_else(unfit)? }),
            other => Ok(other),
        })
        .collect()
}

/// A centre line between two already projected paper points, extended by `overshoot_mm` at each
/// end. Selection and associativity are the caller's responsibility; this does not choose what
/// model references establish the endpoints.
pub fn centre_line(a: Vec2, b: Vec2, overshoot_mm: f64) -> Result<Seg2, Invalid> {
    centre_line_ends(a, b, [overshoot_mm; 2])
}

/// [`centre_line`] with its own overshoot past each end, past `a` and then past `b`, as a drag on the
/// sheet sets them. With both the same, the line is [`centre_line`]'s to the bit.
pub fn centre_line_ends(a: Vec2, b: Vec2, overshoot_mm: [f64; 2]) -> Result<Seg2, Invalid> {
    if !a.is_finite() || !b.is_finite() {
        return Err(Invalid("the endpoints must be finite"));
    }
    if !overshoot_mm.iter().all(|o| o.is_finite() && (0.0..=MAX_SIDE_MM).contains(o)) {
        return Err(Invalid("the paper overshoot must be finite and between zero and the maximum sheet side"));
    }
    let (start, end) =
        crate::ops::paper_gaps::extend_ends([a.x, a.y], [b.x, b.y], overshoot_mm).map_err(|_| Invalid("the endpoints must be distinct"))?;
    let (start, end) = (Vec2::new(start[0], start[1]), Vec2::new(end[0], end[1]));
    if !start.is_finite() || !end.is_finite() || [start.x, start.y, end.x, end.y].iter().any(|v| v.abs() > MAX_COORDINATE_MM) {
        return Err(Invalid("the line must fit within the paper scene's coordinate limit"));
    }
    Ok(Seg2::Line { a: start, b: end })
}

/// A pitch circle through hole centres, on paper: two half circles of `radius_mm` about
/// `centre_mm`, split a quarter turn either side of the first hole, so a dash centred on each half
/// sits on the first hole and opposite it. Also a radial centre line through each hole, running
/// `overshoot_mm` past its rim. `holes` are each hole's projected centre and radius, in paper mm.
pub fn pitch_circle(centre_mm: Vec2, radius_mm: f64, holes: &[(Vec2, f64)], overshoot_mm: f64) -> Result<([Seg2; 2], Vec<Seg2>), Invalid> {
    use std::f64::consts::{FRAC_PI_2, PI};
    if !centre_mm.is_finite() {
        return Err(Invalid("the centre must be finite"));
    }
    if !radius_mm.is_finite() || radius_mm <= 0.0 || [centre_mm.x, centre_mm.y].iter().any(|v| v.abs() + radius_mm > MAX_COORDINATE_MM) {
        return Err(Invalid("the paper radius must be above zero and the circle within the paper scene's coordinate limit"));
    }
    // Each hole's diameter along the radius through it, and the first hole's angle about the centre.
    let radial = |&(at, hole_mm): &(Vec2, f64)| {
        if !hole_mm.is_finite() || hole_mm <= 0.0 {
            return Err(Invalid("a hole's paper radius must be finite and above zero"));
        }
        radial_through(centre_mm, at, hole_mm).ok_or(Invalid("a hole must be finite and away from the circle's centre"))
    };
    let (_, at_first) = radial(holes.first().ok_or(Invalid("a pitch circle needs at least one hole"))?)?;
    let halves = [at_first - FRAC_PI_2, at_first + FRAC_PI_2].map(|start| Seg2::Arc { center: centre_mm, radius: radius_mm, start, sweep: PI });
    let mut lines = Vec::with_capacity(holes.len());
    for hole in holes {
        let ([a, b], _) = radial(hole)?;
        lines.push(centre_line(a, b, overshoot_mm)?);
    }
    Ok((halves, lines))
}

/// Starts [`pitch_circle`]'s radial `lines` at the circle's centre, their outer ends as they are.
pub fn start_at(centre_mm: Vec2, lines: &mut [Seg2]) {
    for line in lines {
        if let Seg2::Line { a, .. } = line {
            *a = centre_mm;
        }
    }
}

#[cfg(test)]
#[path = "drawing_centre_mark_tests.rs"]
mod tests;

/// Paper obstacles from dimension lines and measured text, in sheet coordinates.
#[derive(Clone, Debug, Default)]
pub struct GapObstacles {
    pub lines: Vec<(Vec2, Vec2)>,
    pub boxes: Vec<[Vec2; 4]>,
}

/// Split a straight centre stroke around dimension crossings and measured text boxes.
/// Returned start distances let the caller advance the dash phase without restarting it.
pub fn gaps(a: Vec2, b: Vec2, obstacles: &GapObstacles, margin: f64) -> Result<Vec<(Seg2, f64)>, Invalid> {
    if obstacles.lines.len().saturating_add(obstacles.boxes.len()) > paper_gaps::MAX_OBSTACLES {
        return Err(Invalid("too many dimension obstacles for centre annotation gaps"));
    }
    let lines = obstacles.lines.iter().map(|(p, q)| ([p.x, p.y], [q.x, q.y])).collect::<Vec<_>>();
    let boxes = obstacles.boxes.iter().map(|c| c.map(|p| [p.x, p.y])).collect::<Vec<_>>();
    crate::ops::paper_gaps::cut([a.x, a.y], [b.x, b.y], &lines, &boxes, margin)
        .map(|pieces| {
            pieces.into_iter().map(|p| (Seg2::Line { a: Vec2::new(p.start[0], p.start[1]), b: Vec2::new(p.end[0], p.end[1]) }, p.distance)).collect()
        })
        .map_err(|_| INVALID_GAP)
}

const INVALID_GAP: Invalid = Invalid("invalid or excessive dimension gap geometry");
const GAP_WORK_LIMIT: Invalid = Invalid("centre annotation gap work exceeds the sheet limit");
const MAX_GAP_WORK: usize = 1_000_000;

/// The sheet's dimension obstacles indexed once for all its centre strokes.
pub struct GapCutter<'a> {
    obstacles: &'a GapObstacles,
    index: Result<(Bvh, Vec<Aabb3>), Invalid>,
    margin: f64,
    remaining: usize,
    /// The obstacles [`Self::spare`] leaves out of the next strokes, by their places among the lines
    /// then the boxes.
    spared: Vec<Range<usize>>,
}

impl<'a> GapCutter<'a> {
    /// Prepare the paper bounds. Malformed obstacles are refused even if they lie far from a stroke.
    pub fn new(obstacles: &'a GapObstacles, margin: f64) -> Self {
        Self { obstacles, index: obstacle_index(obstacles, margin), margin, remaining: MAX_GAP_WORK, spared: Vec::new() }
    }

    /// Leave the obstacles at `spared`, each a range of lines and one of boxes by their places in
    /// [`GapObstacles`], out of every stroke cut until the next call: a dimension never breaks the
    /// centre annotation it measures.
    pub fn spare(&mut self, spared: impl IntoIterator<Item = (Range<usize>, Range<usize>)>) {
        let lines = self.obstacles.lines.len();
        self.spared.clear();
        for (line, boxes) in spared {
            self.spared.push(line);
            self.spared.push(boxes.start.saturating_add(lines)..boxes.end.saturating_add(lines));
        }
    }

    /// Cut one stroke using only the obstacles that can reach it. Charge each candidate
    /// obstacle tested at a leaf against the sheet's budget.
    pub fn cut(&mut self, a: Vec2, b: Vec2) -> Result<Vec<(Seg2, f64)>, Invalid> {
        let near = self.nearby(paper_bounds([a, b]))?;
        gaps(a, b, near.as_ref().unwrap_or(self.obstacles), self.margin)
    }

    /// Cut one arc (`sweep` radians from `start` on the circle of `radius` about `centre`) as
    /// [`Self::cut`] cuts a straight stroke, returning arc pieces and their distances along it.
    pub fn cut_arc(&mut self, centre: Vec2, radius: f64, start: f64, sweep: f64) -> Result<Vec<(Seg2, f64)>, Invalid> {
        if !centre.is_finite() || !radius.is_finite() || radius <= 0.0 {
            return Err(INVALID_GAP);
        }
        let reach = Vec2::new(radius, radius);
        let near = self.nearby(paper_bounds([centre - reach, centre + reach]))?;
        let near = near.as_ref().unwrap_or(self.obstacles);
        let lines = near.lines.iter().map(|(p, q)| ([p.x, p.y], [q.x, q.y])).collect::<Vec<_>>();
        let boxes = near.boxes.iter().map(|c| c.map(|p| [p.x, p.y])).collect::<Vec<_>>();
        crate::ops::paper_gaps::cut_arc([centre.x, centre.y], radius, start, sweep, &lines, &boxes, self.margin)
            .map(|pieces| pieces.into_iter().map(|p| (Seg2::Arc { center: centre, radius, start: p.start, sweep: p.sweep }, p.distance)).collect())
            .map_err(|_| INVALID_GAP)
    }

    /// The obstacles whose bounds meet `stroke`, or `None` when the sheet has none to index.
    fn nearby(&mut self, stroke: Aabb3) -> Result<Option<GapObstacles>, Invalid> {
        let (tree, bounds) = self.index.as_ref().map_err(Clone::clone)?;
        if bounds.is_empty() {
            return Ok(None);
        }
        let remaining = Cell::new(Some(self.remaining));
        let spend = || {
            let left = remaining.get().and_then(|left| left.checked_sub(1));
            remaining.set(left);
            left.is_some()
        };
        let spared = &self.spared;
        let mut nearby = Vec::new();
        tree.visit(
            |node| remaining.get().is_some() && node.meets(&stroke),
            |id| {
                let id = id as usize;
                let kept = !spared.iter().any(|range| range.contains(&id));
                if spend() && kept && bounds.get(id).is_some_and(|obstacle| obstacle.meets(&stroke)) {
                    nearby.push(id);
                }
            },
        );
        self.remaining = remaining.get().unwrap_or(0);
        if remaining.get().is_none() {
            return Err(GAP_WORK_LIMIT);
        }
        nearby.sort_unstable();
        let mut obstacles = GapObstacles::default();
        for id in nearby {
            if let Some(&line) = self.obstacles.lines.get(id) {
                obstacles.lines.push(line);
            } else if let Some(&corners) = self.obstacles.boxes.get(id - self.obstacles.lines.len()) {
                obstacles.boxes.push(corners);
            }
        }
        Ok(Some(obstacles))
    }
}

fn paper_bounds(points: impl IntoIterator<Item = Vec2>) -> Aabb3 {
    points.into_iter().map(|point| Vec3::new(point.x, point.y, 0.0)).collect()
}

fn obstacle_index(obstacles: &GapObstacles, margin: f64) -> Result<(Bvh, Vec<Aabb3>), Invalid> {
    let count = obstacles.lines.len().saturating_add(obstacles.boxes.len());
    if count > paper_gaps::MAX_OBSTACLES {
        return Err(Invalid("too many dimension obstacles for centre annotation gaps"));
    }
    if !(0.0..=paper_gaps::MAX_MARGIN).contains(&margin) {
        return Err(INVALID_GAP);
    }
    // Keep the broad phase conservative around the narrow phase's near-collinear tests.
    const PAD: f64 = 1e-7;
    let mut bounds = Vec::new();
    bounds.try_reserve_exact(count).map_err(|_| INVALID_GAP)?;
    for &(p, q) in &obstacles.lines {
        paper_gaps::line_edge(p.into(), q.into()).map_err(|_| INVALID_GAP)?;
        bounds.push(paper_bounds([p, q]).inflated(margin + PAD));
    }
    for &corners in &obstacles.boxes {
        let (_, edges, _) = paper_gaps::box_edges(corners.map(Into::into)).map_err(|_| INVALID_GAP)?;
        let [a, b, c, d] = edges;
        // Text is rectangular. More generally, if each corner's sine is at least 1/2,
        // its interior angle is at least 30 degrees and the offset corner moves less
        // than four margins. An acute corner can reach farther, so keep that box for
        // every permitted stroke and let the exact half-plane cuts decide.
        let bounded =
            [(a, b), (b, c), (c, d), (d, a)].into_iter().all(|(first, second)| first.cross(second).abs() >= 0.5 * first.length() * second.length());
        let limit = paper_gaps::LIMIT;
        bounds.push(if bounded {
            paper_bounds(corners).inflated(4.0 * margin + PAD)
        } else {
            paper_bounds([Vec2::new(-limit, -limit), Vec2::new(limit, limit)])
        });
    }
    let tree = Bvh::try_new(&bounds).map_err(|_| INVALID_GAP)?;
    Ok((tree, bounds))
}

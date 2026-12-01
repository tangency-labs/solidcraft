//! A dimension's lines stop short of the open sketch's curves (#25124): where an extension line,
//! dimension line or leader crosses or runs along a curve it leaves a gap a few pixels wide, so the
//! curve is never drawn over (nor cut by the dimension's rim) and an edge never looks broken.
//! Display only: the gaps are worked out on screen from the curves as drawn.

use egui::{Pos2, Rect};

/// How far from a curve's centre line a dimension's line stops, in points: half a sketch line
/// (2 px) and the dimension's rim (3 px), so neither touches the curve.
pub(crate) const GAP: f32 = 3.5;

/// The open sketch's curves as screen segments, with their boxes grown by [`GAP`] for a quick
/// first test.
#[derive(Default)]
pub(crate) struct Curves {
    segs: Vec<(Pos2, Pos2, Rect)>,
}

impl Curves {
    /// From the curves' screen polylines.
    pub(crate) fn new(polylines: impl IntoIterator<Item = Vec<Pos2>>) -> Self {
        let mut segs = Vec::new();
        for line in polylines {
            for w in line.windows(2) {
                if let [a, b] = w {
                    segs.push((*a, *b, Rect::from_two_pos(*a, *b).expand(GAP)));
                }
            }
        }
        Self { segs }
    }

    /// `line` split into the runs that keep clear of every curve; a run shorter than half a point
    /// is dropped.
    pub(crate) fn clear_runs(&self, line: &[Pos2]) -> Vec<Vec<Pos2>> {
        let mut runs: Vec<Vec<Pos2>> = Vec::new();
        let mut open = false;
        for w in line.windows(2) {
            let [a, b] = w else { continue };
            let spans = self.clear_spans(*a, *b);
            if spans.is_empty() {
                open = false;
            }
            for (s, e) in spans {
                let (p, q) = (a.lerp(*b, s), a.lerp(*b, e));
                if p.distance(q) < 0.5 {
                    open = false;
                    continue;
                }
                match runs.last_mut() {
                    // A span that starts where the last run ended carries it on.
                    Some(run) if open && s <= 0.0 && run.last().is_some_and(|l| l.distance(p) < 1e-3) => run.push(q),
                    _ => runs.push(vec![p, q]),
                }
                open = e >= 1.0;
            }
        }
        runs
    }

    /// The parts of the segment `a`–`b` (as fractions of it, in order) that keep clear of every
    /// curve.
    fn clear_spans(&self, a: Pos2, b: Pos2) -> Vec<(f32, f32)> {
        let reach = Rect::from_two_pos(a, b);
        let mut covered: Vec<(f32, f32)> =
            self.segs.iter().filter(|(_, _, r)| r.intersects(reach)).filter_map(|(c, d, _)| near_span(a, b, *c, *d, GAP)).collect();
        covered.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut spans = Vec::new();
        let mut from = 0.0f32;
        for (s, e) in covered {
            if s > from {
                spans.push((from, s.min(1.0)));
            }
            from = from.max(e);
            if from >= 1.0 {
                break;
            }
        }
        if from < 1.0 {
            spans.push((from, 1.0));
        }
        spans
    }
}

/// The fractions `t` of the segment `a`–`b` whose points lie within `r` of the segment `c`–`d`,
/// clamped to [0, 1]; `None` when no point does. The points within `r` of a segment form a convex
/// capsule, so they meet the line through `a` and `b` in one span: the union of where it crosses
/// the band along `c`–`d` and the two end discs.
fn near_span(a: Pos2, b: Pos2, c: Pos2, d: Pos2, r: f32) -> Option<(f32, f32)> {
    let u = b - a;
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    let mut take = |s: f32, e: f32| {
        if s <= e {
            lo = lo.min(s);
            hi = hi.max(e);
        }
    };
    for centre in [c, d] {
        if let Some((s, e)) = disc_span(a, u, centre, r) {
            take(s, e);
        }
    }
    let v = d - c;
    let len = v.length();
    if len > 1e-6 {
        let along = v / len;
        let across = egui::vec2(-along.y, along.x);
        // Along the curve segment 0 ≤ (p − c)·along ≤ len, across it |(p − c)·across| ≤ r.
        let band = slab(a - c, u, along, 0.0, len).and_then(|(s0, e0)| slab(a - c, u, across, -r, r).map(|(s1, e1)| (s0.max(s1), e0.min(e1))));
        if let Some((s, e)) = band {
            take(s, e);
        }
    }
    let (s, e) = (lo.max(0.0), hi.min(1.0));
    (s < e).then_some((s, e))
}

/// Where `a + t·u` lies within `r` of `centre`.
fn disc_span(a: Pos2, u: egui::Vec2, centre: Pos2, r: f32) -> Option<(f32, f32)> {
    let w = a - centre;
    let qa = u.dot(u);
    if qa < 1e-12 {
        return (w.length() <= r).then_some((f32::NEG_INFINITY, f32::INFINITY));
    }
    let qb = 2.0 * u.dot(w);
    let qc = w.dot(w) - r * r;
    let disc = qb * qb - 4.0 * qa * qc;
    if disc < 0.0 {
        return None;
    }
    let root = disc.sqrt();
    Some(((-qb - root) / (2.0 * qa), (-qb + root) / (2.0 * qa)))
}

/// Where `lo ≤ (w + t·u)·n ≤ hi`.
fn slab(w: egui::Vec2, u: egui::Vec2, n: egui::Vec2, lo: f32, hi: f32) -> Option<(f32, f32)> {
    let k = u.dot(n);
    let at = w.dot(n);
    if k.abs() < 1e-9 {
        return (lo <= at && at <= hi).then_some((f32::NEG_INFINITY, f32::INFINITY));
    }
    let (s, e) = ((lo - at) / k, (hi - at) / k);
    Some((s.min(e), s.max(e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    #[test]
    fn a_crossing_line_leaves_a_gap_around_the_curve() {
        let curves = Curves::new([vec![pos2(50.0, 0.0), pos2(50.0, 100.0)]]);
        let runs = curves.clear_runs(&[pos2(0.0, 50.0), pos2(100.0, 50.0)]);
        assert_eq!(runs.len(), 2, "{runs:?}");
        assert!((runs[0][1].x - (50.0 - GAP)).abs() < 1e-3, "{runs:?}");
        assert!((runs[1][0].x - (50.0 + GAP)).abs() < 1e-3, "{runs:?}");
    }

    #[test]
    fn a_line_along_a_curve_is_not_drawn_over_it_and_a_clear_line_is_whole() {
        let curves = Curves::new([vec![pos2(0.0, 0.0), pos2(100.0, 0.0)]]);
        // An extension line on top of the edge, carried on past its end.
        let runs = curves.clear_runs(&[pos2(20.0, 0.0), pos2(130.0, 0.0)]);
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert!((runs[0][0].x - (100.0 + GAP)).abs() < 1e-3, "{runs:?}");
        // A polyline (a dimension arc) clear of every curve stays one run with all its points.
        let arc = [pos2(0.0, 20.0), pos2(10.0, 25.0), pos2(20.0, 20.0)];
        assert_eq!(curves.clear_runs(&arc), vec![arc.to_vec()]);
        // Degenerate input never panics.
        assert!(Curves::new([vec![pos2(1.0, 1.0)], vec![]]).clear_runs(&[pos2(1.0, 1.0), pos2(1.0, 1.0)]).is_empty());
        let nan = Curves::new([vec![pos2(f32::NAN, 0.0), pos2(1.0, f32::INFINITY)]]);
        let _ = nan.clear_runs(&[pos2(0.0, 0.0), pos2(f32::NAN, 5.0)]);
    }
}

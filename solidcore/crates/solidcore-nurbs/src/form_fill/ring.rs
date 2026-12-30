//! The four sides of the ring that fills a closed loop with fewer than three corners (a circle in
//! any number of edges, three arcs meeting smoothly): four stretches of the loop of about one
//! length, every corner ending one, each stretch a list of pieces of the loop's edges.
//!
//! An application's fill (SolidCraft's `fill_iso`) builds one patch on each side about an inner
//! patch, two meeting at every point of the loop; it hands the loop's edges here as plain
//! rational B-splines (degree, knots and homogeneous control points `(w·x, w·y, w·z, w)`) and
//! gets back where the sides start and end. The lengths are measured along the edges, sampled
//! ([`RING_LENGTH_SAMPLES`] chords an edge): they only place the breaks, and each side is exactly
//! its pieces of the edges whatever their lengths.
//!
//! Input is hostile: every lookup is checked, and a loop with no length, or whose breaks do not
//! make four distinct sides, gives `None`.

use cad_geom::bezier::HPoint;
use cad_geom::det::DetMath;
use cad_geom::vec_geom::Vec3Geom;
use cad_values::Vec3;

use super::linkage::Jet;
use crate::spline_space::Space;

/// Samples per edge for the lengths the ring's sides are evened out by.
pub const RING_LENGTH_SAMPLES: usize = 64;
/// A break of the ring's sides within this share of a side's length of a vertex of the loop is
/// that vertex: no sliver of an edge, and a loop of four even edges keeps them as its sides.
pub const RING_SNAP_SHARE: f64 = 0.1;

/// An edge of the loop, the loop's way round: a B-spline of `degree` on `knots` with homogeneous
/// control points `(w·x, w·y, w·z, w)`.
#[derive(Clone, Copy, Debug)]
pub struct RingEdge<'a> {
    /// The degree.
    pub degree: usize,
    /// The knot vector.
    pub knots: &'a [f64],
    /// The homogeneous control points.
    pub points: &'a [[f64; 4]],
}

impl RingEdge<'_> {
    /// The edge's parameter interval.
    #[must_use]
    pub fn domain(&self) -> [f64; 2] {
        [
            self.knots.get(self.degree).copied().unwrap_or(0.0),
            self.knots.get(self.points.len()).copied().unwrap_or(0.0),
        ]
    }

    /// The unit tangent and the curvature vector at parameter `t`, `None` where the edge stops.
    fn bending(&self, t: f64) -> Option<(Vec3, Vec3)> {
        let space = Space::new(self.degree, self.knots.to_vec()).ok()?;
        let at = |der: usize| -> Option<(Vec3, f64)> {
            let [x, y, z, w] = space.eval(self.points, t, der).ok()?;
            Some((Vec3::new(x, y, z), w))
        };
        let ((a, w), (da, dw), (dda, ddw)) = (at(0)?, at(1)?, at(2)?);
        let p = HPoint {
            x: a.x,
            y: a.y,
            z: a.z,
            w,
        }
        .project()?;
        let d = (da - p * dw) * (1.0 / w);
        let dd = (dda - d * (2.0 * dw) - p * ddw) * (1.0 / w);
        let tangent = d.normalized()?;
        Some((tangent, (dd - tangent * dd.dot(tangent)) * (1.0 / d.dot(d))))
    }

    /// How the edge bends at parameter `t` beside a surface through its point there, with unit
    /// `normal`, `leave` the unit tangent across the shared edge and the height `jet` in the
    /// frame `(normal x leave, leave)`. `None` where the edge stops or the jet has no second
    /// form.
    #[must_use]
    pub fn curvature_beside(
        &self,
        t: f64,
        jet: &Jet,
        normal: Vec3,
        leave: Vec3,
    ) -> Option<BesideSurface> {
        let (d, curvature) = self.bending(t)?;
        let form = jet.form(2, [d.dot(normal.cross(leave)), d.dot(leave)])?;
        Some(BesideSurface {
            out_of_plane: d.dot(normal).abs(),
            excess: (normal.dot(curvature) - form).abs(),
        })
    }
}

/// How an edge bends at a point of a surface ([`RingEdge::curvature_beside`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BesideSurface {
    /// The sine of the angle between the edge and the surface's tangent plane.
    pub out_of_plane: f64,
    /// How far the edge's normal curvature is from the surface's in the edge's direction: 0 for
    /// a curve on the surface (Meusnier).
    pub excess: f64,
}

/// A stretch of a loop edge on one side of the ring: edge `edge` over its parameters `range`
/// (the loop's way), on the fraction `at` of the side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RingPiece {
    /// The edge's index in the loop.
    pub edge: usize,
    /// The edge's parameters at the piece's ends.
    pub range: [f64; 2],
    /// The fractions of the side at the piece's ends.
    pub at: [f64; 2],
}

/// The four sides of the ring on a loop with fewer than three corners (`corner[k]`: the loop
/// turns where edge `k` starts). On sides of very different lengths (a quarter of the loop
/// against a third), a fill converged slowly, refined until its equations were too
/// ill-conditioned to solve. A break is the loop's start (its first corner, if any), or a share
/// of its length from there: a quarter each with one corner or none; with two, the two other
/// breaks share out the stretches between them as evenly as the stretches allow. A break near a
/// vertex ([`RING_SNAP_SHARE`] of a side) is that vertex; one inside an edge is exactly on one
/// of the edge's own knots there, as a conic's quarter points are. Each side's pieces share its
/// fraction by their lengths. `None` when the loop has no length or the breaks do not give four
/// distinct sides.
#[must_use]
pub fn ring_sides(edges: &[RingEdge<'_>], corner: &[bool]) -> Option<Vec<Vec<RingPiece>>> {
    let n = edges.len();
    let tables = length_tables(edges)?;
    let total = tables.last().and_then(|t| t.last()).map(|x| x.1)?;
    if !(total.is_finite() && total > 0.0) {
        return None;
    }
    // Where each edge starts along the loop.
    let start = |k: usize| tables.get(k).and_then(|t| t.first()).map_or(0.0, |x| x.1);
    let domain = |k: usize| edges.get(k).map(RingEdge::domain);
    let corners: Vec<f64> = (0..n)
        .filter(|k| corner.get(*k).copied().unwrap_or(false))
        .map(start)
        .collect();
    // The breaks, as lengths along the loop from the first.
    let first = corners.first().copied().unwrap_or(0.0);
    let mut breaks: Vec<(f64, bool)> = match corners.as_slice() {
        [_, second] => {
            let a = second - first;
            let b = total - a;
            // The two other breaks: both in one stretch or one in each, whichever is most even.
            let spread = |sides: &[f64]| {
                sides.iter().copied().fold(0.0, f64::max)
                    / sides.iter().copied().fold(f64::INFINITY, f64::min)
            };
            let options = [(2usize, 0usize), (1, 1), (0, 2)];
            let sides = |(x, y): (usize, usize)| -> Vec<f64> {
                let mut s = vec![a / (x + 1) as f64; x + 1];
                s.extend(vec![b / (y + 1) as f64; y + 1]);
                s
            };
            let (x, y) = options
                .into_iter()
                .min_by(|p, q| spread(&sides(*p)).total_cmp(&spread(&sides(*q))))?;
            let mut out = vec![(0.0, true)];
            out.extend((1..=x).map(|i| (a * i as f64 / (x + 1) as f64, false)));
            out.push((a, true));
            out.extend((1..=y).map(|i| (a + b * i as f64 / (y + 1) as f64, false)));
            out
        }
        _ => (0..4)
            .map(|i| (total * f64::from(i) / 4.0, i == 0 && !corners.is_empty()))
            .collect(),
    };
    // Each break as an edge and its parameter, along the loop from its start.
    let side = total / 4.0;
    let mut at: Vec<(usize, f64)> = Vec::with_capacity(4);
    for (s, is_corner) in &mut breaks {
        let along = (first + *s) % total;
        // The vertex nearest, and how far.
        let (vertex, gap) = (0..n)
            .map(|k| {
                let d = (start(k) - along).abs();
                (k, d.min(total - d))
            })
            .min_by(|x, y| x.1.total_cmp(&y.1))?;
        if *is_corner || gap <= RING_SNAP_SHARE * side {
            at.push((vertex, domain(vertex)?[0]));
            continue;
        }
        let k = (0..n).rev().find(|k| start(*k) <= along)?;
        let table = tables.get(k)?;
        let i = table
            .windows(2)
            .position(|w| matches!(w, [_, (_, s1)] if *s1 >= along))
            .unwrap_or_else(|| table.len().saturating_sub(2));
        let ((t0, s0), (t1, s1)) = (*table.get(i)?, *table.get(i + 1)?);
        let t = if s1 > s0 {
            t0 + (t1 - t0) * (along - s0) / (s1 - s0)
        } else {
            t0
        };
        let [a, b] = domain(k)?;
        // The edge's own knot nearest along it, if within the share: a side then gets no
        // sliver of a span.
        let own = edges.get(k).map_or(&[][..], |e| e.knots);
        let near = own
            .iter()
            .copied()
            .filter(|x| *x > a && *x < b)
            .map(|x| (x, (length_at(&tables, k, x) - along).abs()))
            .min_by(|p, q| p.1.total_cmp(&q.1))
            .filter(|(_, d)| *d <= RING_SNAP_SHARE * side);
        let t = near.map_or(t, |(x, _)| x);
        if t <= a {
            at.push((k, a));
        } else if t >= b {
            at.push(((k + 1) % n, domain((k + 1) % n)?[0]));
        } else {
            at.push((k, t));
        }
    }
    // Four distinct breaks in order round the loop.
    let mut sorted = at.clone();
    sorted.dedup();
    if sorted.len() != 4
        || at.windows(2).any(|w| matches!(w, [x, y] if x == y))
        || at.first() == at.last()
    {
        return None;
    }
    let mut sides = Vec::with_capacity(4);
    for i in 0..4 {
        let ((k0, t0), (k1, t1)) = (*at.get(i)?, *at.get((i + 1) % 4)?);
        // The pieces from (k0, t0) round to (k1, t1), with their lengths.
        let mut pieces: Vec<(RingPiece, f64)> = Vec::new();
        let (mut k, mut t) = (k0, t0);
        for _ in 0..=n {
            let [_, b] = domain(k)?;
            let end = if k == k1 && t1 > t && !(pieces.is_empty() && k0 == k1 && t1 <= t0) {
                t1
            } else {
                b
            };
            if end > t {
                let l =
                    (length_at(&tables, k, end) - length_at(&tables, k, t)).max(f64::MIN_POSITIVE);
                pieces.push((
                    RingPiece {
                        edge: k,
                        range: [t, end],
                        at: [0.0, 1.0],
                    },
                    l,
                ));
            }
            if k == k1 && end == t1 && !pieces.is_empty() {
                break;
            }
            k = (k + 1) % n;
            t = domain(k)?[0];
            if k == k1 && t == t1 {
                break;
            }
        }
        let sum: f64 = pieces.iter().map(|(_, l)| l).sum();
        let count = pieces.len();
        let mut from = 0.0;
        let side: Vec<RingPiece> = pieces
            .into_iter()
            .enumerate()
            .map(|(j, (p, l))| {
                let to = if j + 1 == count { 1.0 } else { from + l / sum };
                let piece = RingPiece {
                    at: [from, to],
                    ..p
                };
                from = to;
                piece
            })
            .collect();
        if side.is_empty() {
            return None;
        }
        sides.push(side);
    }
    Some(sides)
}

/// Per edge, its parameters at [`RING_LENGTH_SAMPLES`] + 1 even samples and the length along the
/// loop (by chords) to each. `None` where an edge does not evaluate.
fn length_tables(edges: &[RingEdge<'_>]) -> Option<Vec<Vec<(f64, f64)>>> {
    let mut tables: Vec<Vec<(f64, f64)>> = Vec::with_capacity(edges.len());
    let mut from = 0.0;
    for e in edges {
        let space = Space::new(e.degree, e.knots.to_vec()).ok()?;
        let [a, b] = e.domain();
        let mut table = Vec::with_capacity(RING_LENGTH_SAMPLES + 1);
        let mut last: Option<Vec3> = None;
        for i in 0..=RING_LENGTH_SAMPLES {
            let t = if i == RING_LENGTH_SAMPLES {
                b
            } else {
                a + (b - a) * i as f64 / RING_LENGTH_SAMPLES as f64
            };
            let [x, y, z, w] = space.eval(e.points, t, 0).ok()?;
            let p = HPoint { x, y, z, w }.project()?;
            if let Some(q) = last {
                from += q.dist(p);
            }
            last = Some(p);
            table.push((t, from));
        }
        tables.push(table);
    }
    Some(tables)
}

/// The length along the loop to parameter `t` of edge `k`, from its sampled `tables`.
fn length_at(tables: &[Vec<(f64, f64)>], k: usize, t: f64) -> f64 {
    let Some(table) = tables.get(k) else {
        return 0.0;
    };
    let i = table
        .windows(2)
        .position(|w| matches!(w, [_, (t1, _)] if *t1 >= t))
        .unwrap_or_else(|| table.len().saturating_sub(2));
    match (table.get(i), table.get(i + 1)) {
        (Some(&(t0, s0)), Some(&(t1, s1))) if t1 > t0 => {
            s0 + (s1 - s0) * ((t - t0) / (t1 - t0)).clamp(0.0, 1.0)
        }
        (Some(&(_, s0)), _) => s0,
        _ => 0.0,
    }
}

/// The gluing at a ring spoke's foot on the loop ([`foot_gluing`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootGluing {
    /// Ratio of the two sides' cross derivatives at the foot (`D_a + β·D_b = α·L`).
    pub beta: f64,
    /// Component along the spoke `L` (`D_a + β·D_b = α·L`), zero at a smooth point or an
    /// out-of-plane kink.
    pub alpha: f64,
    /// Whether the boundary turns out of the spoke's plane at the foot (the kink vector
    /// `D_a + β·D_b` stands more than 45° off `L`), so no G1 join across the spoke at `t = 0`
    /// can keep the spoke in the opening.
    pub kink: bool,
}

/// The gluing at a spoke's foot on the loop: `(β, α)` with `D_a + β·D_b = α·L` for the two
/// patches' derivatives across it away from themselves (there, the loop's two sides' tangents,
/// run apart) and the spoke's own `L`, least squares in their plane. Where the loop runs
/// straight on, `α = 0` and `β` is the ratio of the sides' speeds.
///
/// Where the boundary turns out of the plane of `L` (two curves meeting at a ridge or crease
/// whose bisector stands nearly perpendicular to `L`, as two tilted half-ellipses on a tube
/// do), projecting `D_a + β·D_b` onto `L` gives a vanishing `α`, and holding `D_a + β·D_b = α·L`
/// forces `L` to scale by `1 / α` straight out of the opening into a tall dome. Whenever the
/// out-of-plane residual `|D_a + β·D_b − α·L|` exceeds `|α·L|`, `α` is dropped to `0` and
/// `β = |D_a| / |D_b|`; the foot is flagged `kink = true` only when that out-of-plane bend also
/// exceeds `angle_tol` (`residual > sin(angle_tol) · |D_a|`, floored at `1e-9 · |D_a|`), so a
/// near-level rim within the tangency tolerance stays smooth and never frees the seam.
#[must_use]
pub fn foot_gluing(da: Vec3, db: Vec3, l: Vec3, angle_tol: f64) -> FootGluing {
    let (la, lb) = (da.len(), db.len());
    let ratio = if lb > 0.0 { la / lb } else { 1.0 };
    let beta_speed = if ratio.is_finite() { ratio } else { 1.0 };
    // [db, −l]·(β, α) = −da.
    let (a11, a12, a22) = (db.dot(db), -db.dot(l), l.dot(l));
    let (r1, r2) = (-db.dot(da), l.dot(da));
    let det = a11 * a22 - a12 * a12;
    if !(det.abs() > 1e-300) {
        return FootGluing {
            beta: beta_speed,
            alpha: 0.0,
            kink: false,
        };
    }
    let beta = (r1 * a22 - a12 * r2) / det;
    let alpha = (a11 * r2 - a12 * r1) / det;
    if !(beta.is_finite() && alpha.is_finite()) {
        return FootGluing {
            beta: beta_speed,
            alpha: 0.0,
            kink: false,
        };
    }
    let residual = (da + db * beta - l * alpha).len();
    let projected = (l * alpha).len();
    let sin_tol = if angle_tol.is_finite() && angle_tol > 0.0 {
        angle_tol
            .min(std::f64::consts::FRAC_PI_2)
            .det_sin()
            .max(1e-9)
    } else {
        1e-9
    };
    let tol = sin_tol * la;
    if residual > projected {
        return FootGluing {
            beta: beta_speed,
            alpha: 0.0,
            kink: residual > tol,
        };
    }
    FootGluing {
        beta,
        alpha,
        kink: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    /// A circle of radius `r` about the origin in the xy plane from angle `a0` to `a1`
    /// (radians, at most a half turn), as a rational quadratic arc: its knots and homogeneous
    /// points.
    fn arc(r: f64, a0: f64, a1: f64) -> (Vec<f64>, Vec<[f64; 4]>) {
        let half = 0.5 * (a1 - a0);
        let w = half.det_cos();
        let mid = 0.5 * (a0 + a1);
        let m = r / w;
        let points = vec![
            [r * a0.det_cos(), r * a0.det_sin(), 0.0, 1.0],
            [w * m * mid.det_cos(), w * m * mid.det_sin(), 0.0, w],
            [r * a1.det_cos(), r * a1.det_sin(), 0.0, 1.0],
        ];
        (vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points)
    }

    /// Halfway along a quarter circle of radius 2 about the origin, the curvature vector is
    /// 1/2 towards the centre. Beside a surface with the outward normal there, its second form
    /// along the arc is -1/2 when the arc lies on it, so a form of -1/5 is 3/10 off. With the
    /// circle's axis as normal, the arc bends in the tangent plane: its normal curvature is 0.
    #[test]
    fn an_arc_beside_a_surface_is_off_by_the_difference_of_their_curvatures() {
        let quarter = std::f64::consts::FRAC_PI_2;
        let (knots, points) = arc(2.0, 0.0, quarter);
        let edge = RingEdge {
            degree: 2,
            knots: &knots,
            points: &points,
        };
        let (sin, cos) = ((0.5 * quarter).det_sin(), (0.5 * quarter).det_cos());
        let (out, axis) = (Vec3::new(cos, sin, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let jet = |along: f64| {
            let mut jet = Jet {
                order: 2,
                forms: Default::default(),
            };
            jet.forms[0][0] = along;
            jet
        };
        for (along, normal, leave, excess) in [
            (-0.5, out, axis, 0.0),
            (-0.2, out, axis, 0.3),
            (0.0, axis, out, 0.0),
        ] {
            let got = edge
                .curvature_beside(0.5, &jet(along), normal, leave)
                .unwrap();
            assert!(got.out_of_plane < 1e-12, "{got:?}");
            assert!((got.excess - excess).abs() < 1e-12, "{along}: {got:?}");
        }
    }

    /// The point of `edge` at `t`, projected.
    fn at(edge: &RingEdge<'_>, t: f64) -> Vec3 {
        let space = Space::new(edge.degree, edge.knots.to_vec()).unwrap();
        let [x, y, z, w] = space.eval(edge.points, t, 0).unwrap();
        HPoint { x, y, z, w }.project().unwrap()
    }

    /// Each side's pieces run on from the last and share the side's fractions from 0 to 1, and
    /// the sides close the loop.
    fn assert_chained(edges: &[RingEdge<'_>], sides: &[Vec<RingPiece>]) {
        assert_eq!(sides.len(), 4);
        for (i, side) in sides.iter().enumerate() {
            assert_eq!(side.first().unwrap().at[0], 0.0);
            assert_eq!(side.last().unwrap().at[1], 1.0);
            for w in side.windows(2) {
                assert_eq!(w[0].at[1], w[1].at[0]);
            }
            let end = side.last().unwrap();
            let next = sides[(i + 1) % 4].first().unwrap();
            let (a, b) = (
                at(&edges[end.edge], end.range[1]),
                at(&edges[next.edge], next.range[0]),
            );
            assert!(
                a.dist(b) <= 1e-12,
                "side {i} ends at {a:?}, the next starts at {b:?}"
            );
        }
    }

    /// A whole circle in one edge, its quarters joined at knots: the ring's breaks are those
    /// knots exactly, a quarter of the circle each.
    #[test]
    fn a_circle_in_one_edge_breaks_at_its_quarter_knots() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let knots = vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ];
        let points = vec![
            [10.0, 0.0, 0.0, 1.0],
            [10.0 * s, 10.0 * s, 0.0, s],
            [0.0, 10.0, 0.0, 1.0],
            [-10.0 * s, 10.0 * s, 0.0, s],
            [-10.0, 0.0, 0.0, 1.0],
            [-10.0 * s, -10.0 * s, 0.0, s],
            [0.0, -10.0, 0.0, 1.0],
            [10.0 * s, -10.0 * s, 0.0, s],
            [10.0, 0.0, 0.0, 1.0],
        ];
        let edges = [RingEdge {
            degree: 2,
            knots: &knots,
            points: &points,
        }];
        let sides = ring_sides(&edges, &[false]).unwrap();
        assert_chained(&edges, &sides);
        for (i, side) in sides.iter().enumerate() {
            let q = 0.25 * i as f64;
            assert_eq!(side.len(), 1, "side {i}: {side:?}");
            assert_eq!(side[0].range, [q, q + 0.25], "side {i}");
        }
    }

    /// Three arcs of a third of a circle each, meeting smoothly: no vertex is near a quarter of
    /// the loop's length, so three breaks fall inside arcs, each a quarter turn on from the
    /// last (to the length tables' sampling), and two sides span a vertex.
    #[test]
    fn three_smooth_arcs_break_at_quarter_turns() {
        let third = 2.0 * std::f64::consts::PI / 3.0;
        let arcs: Vec<(Vec<f64>, Vec<[f64; 4]>)> = (0..3)
            .map(|k| arc(5.0, third * f64::from(k), third * f64::from(k + 1)))
            .collect();
        let edges: Vec<RingEdge<'_>> = arcs
            .iter()
            .map(|(knots, points)| RingEdge {
                degree: 2,
                knots,
                points,
            })
            .collect();
        let sides = ring_sides(&edges, &[false; 3]).unwrap();
        assert_chained(&edges, &sides);
        for (i, side) in sides.iter().enumerate() {
            let start = side[0];
            let p = at(&edges[start.edge], start.range[0]);
            let angle = p.y.det_atan2(p.x).rem_euclid(2.0 * std::f64::consts::PI);
            let want = std::f64::consts::FRAC_PI_2 * i as f64;
            assert!(
                (angle - want).abs() < 1e-3,
                "side {i} starts at {angle}, not {want}"
            );
        }
        assert_eq!(
            sides.iter().filter(|s| s.len() == 2).count(),
            2,
            "{sides:?}"
        );
    }

    /// A loop of no length has no ring.
    #[test]
    fn a_loop_of_no_length_has_no_ring() {
        let knots = [0.0, 0.0, 1.0, 1.0];
        let points = [[1.0, 2.0, 3.0, 1.0]; 2];
        let edge = RingEdge {
            degree: 1,
            knots: &knots,
            points: &points,
        };
        assert_eq!(ring_sides(&[edge, edge], &[false, false]), None);
    }

    /// `foot_gluing` keeps smooth points and in-plane corners exact, and flags out-of-plane
    /// crease kinks (like two slightly tilted half-ellipses on a tube) with `alpha = 0` so the
    /// spoke is not blown up by `1 / alpha`.
    #[test]
    fn foot_gluing_distinguishes_smooth_in_plane_and_out_of_plane_kinks() {
        let angle_tol = 0.05_f64.to_radians();
        // Smooth point with speed ratio 2:1.
        let smooth = foot_gluing(
            Vec3::new(0.0, 4.0, 0.0),
            Vec3::new(0.0, -2.0, 0.0),
            Vec3::new(-5.0, 0.0, 0.0),
            angle_tol,
        );
        assert!(!smooth.kink);
        assert!((smooth.beta - 2.0).abs() < 1e-12);
        assert!(smooth.alpha.abs() < 1e-12);

        // Near-level rim within angle_tol (e.g. 0.001 mm rise on a 10 mm tube, slope 1e-4):
        // must NOT flag as a kink (keeps alpha = 0 without freeing the seam).
        for s in [1e-7_f64, 1e-4] {
            let gentle = foot_gluing(
                Vec3::new(0.0, 1.0, -s),
                Vec3::new(0.0, -1.0, -s),
                Vec3::new(-5.0, 0.0, 2.5 * s),
                angle_tol,
            );
            assert!(!gentle.kink, "tiny slope {s} must stay smooth: {gentle:?}");
            assert_eq!(gentle.alpha, 0.0);
            assert!((gentle.beta - 1.0).abs() < 1e-12);
        }

        // In-plane 60° lens corner: da + db lies right along -l.
        let lens = foot_gluing(
            Vec3::new(0.5, 0.866_025_403_784_438_6, 0.0),
            Vec3::new(0.5, -0.866_025_403_784_438_6, 0.0),
            Vec3::new(-5.0, 0.0, 0.0),
            angle_tol,
        );
        assert!(!lens.kink);
        assert!((lens.beta - 1.0).abs() < 1e-12);
        assert!((lens.alpha + 0.2).abs() < 1e-12);

        // Out-of-plane kinks above angle_tol for rises 0.1, 1, 3, 6 on a radius-10 cylinder.
        for s in [0.01_f64, 0.1, 0.3, 0.6] {
            let g = foot_gluing(
                Vec3::new(0.0, 1.0, -s),
                Vec3::new(0.0, -1.0, -s),
                Vec3::new(-5.0, 0.0, 2.5 * s),
                angle_tol,
            );
            assert!(g.kink, "slope {s} should be an out-of-plane kink: {g:?}");
            assert_eq!(g.alpha, 0.0);
            assert!((g.beta - 1.0).abs() < 1e-12);
        }
    }
}

//! Where a sheet passes through a face, read on the sheet's own parameters with no surface
//! intersection: for where an imprint or a split of one by the other refuses (a sheet that runs
//! back through the face it continues, across the face's whole height). The caller supplies the
//! queries ([`SheetQueries`]); this module does the sampling, the sides and the halving.

use crate::vector::{cross, dot, sub, unit};

/// The face's point nearest a point and its unit normal there ([`SheetQueries::nearest`]).
pub type Nearest = Option<([f64; 3], [f64; 3])>;

/// Which side of the face a point is on and how far, with the face's [`Nearest`].
type Side = Option<(f64, [f64; 3], [f64; 3])>;

/// What [`crossings_on_grid`] asks of the sheet and the face it reads against.
pub trait SheetQueries {
    /// The caller's error, a stop among them.
    type Error;
    /// The sheet's point at parameters `uv`.
    fn point(&self, uv: [f64; 2]) -> Option<[f64; 3]>;
    /// The sheet's first partial derivatives at `uv`.
    fn partials(&self, uv: [f64; 2]) -> Option<([f64; 3], [f64; 3])>;
    /// Whether `p`, a point of the sheet's surface, lies inside the sheet's trim.
    fn inside(&mut self, p: [f64; 3]) -> Result<bool, Self::Error>;
    /// The face's point nearest `p` and the face's unit normal there; `None` where that point is
    /// not clear of the face's edges, or there is no normal there.
    fn nearest(&mut self, p: [f64; 3]) -> Result<Nearest, Self::Error>;
}

/// At most this many crossings are read.
pub const MAX_CROSSINGS: usize = 16;

/// Halvings of a span the side changes across.
const HALVINGS: usize = 48;

/// Where a sheet crosses a face: the sheet's parameter box `domain` sampled on a `grid` x `grid`
/// grid, each sample inside the sheet measured against the face, signed along the face's normal
/// at its nearest point there ([`SheetQueries::nearest`]). Between two neighbouring samples on
/// opposite sides the sheet passes through the face's surface; that span of the sheet's
/// parameters is halved down to a point of the sheet within `tolerance` of the face. It is a
/// crossing where the sheet's normal there, from its own parameters (not a point dropped onto
/// its surface, which a surface that curls back through the face carries twice), and the face's
/// are apart by more than the angle whose cosine is `max_cos` (|n · m| < `max_cos`). The face's
/// point at each crossing, at most [`MAX_CROSSINGS`].
///
/// The span lies within one cell of the grid, between two samples inside the sheet: the sheet is
/// taken as unbroken across a cell, as a strip an extension adds past an edge is. A `grid` under
/// 2 reads nothing.
///
/// # Errors
///
/// Those of the queries.
pub fn crossings_on_grid<Q: SheetQueries>(
    q: &mut Q,
    domain: [[f64; 2]; 2],
    grid: usize,
    tolerance: f64,
    max_cos: f64,
) -> Result<Vec<[f64; 3]>, Q::Error> {
    let mut found = Vec::new();
    if grid < 2 {
        return Ok(found);
    }
    let [[u0, u1], [v0, v1]] = domain;
    let at = |s: [f64; 2]| [u0 + (u1 - u0) * s[0], v0 + (v1 - v0) * s[1]];
    let last = (grid - 1) as f64;
    let share = |i: usize, j: usize| [i as f64 / last, j as f64 / last];
    // The side of the face the sheet's point at `s` is on, how far, and the face's point and
    // normal there.
    let side = |q: &mut Q, s: [f64; 2], inside: bool| -> Result<Side, Q::Error> {
        let Some(p) = q.point(at(s)) else {
            return Ok(None);
        };
        if inside && !q.inside(p)? {
            return Ok(None);
        }
        Ok(q.nearest(p)?.map(|(c, n)| (dot(sub(p, c), n), c, n)))
    };
    let mut signs = vec![vec![None; grid]; grid];
    for (i, row) in signs.iter_mut().enumerate() {
        for (j, slot) in row.iter_mut().enumerate() {
            *slot = side(q, share(i, j), true)?.map(|(s, _, _)| s);
        }
    }
    let sign_at = |i: usize, j: usize| signs.get(i).and_then(|r| r.get(j)).copied().flatten();
    for i in 0..grid {
        for j in 0..grid {
            for (k, l) in [(i + 1, j), (i, j + 1)] {
                if found.len() >= MAX_CROSSINGS {
                    return Ok(found);
                }
                let (Some(sa), Some(sb)) = (sign_at(i, j), sign_at(k, l)) else {
                    continue;
                };
                if sa.signum() == sb.signum() {
                    continue;
                }
                // Halve the span [p, r], keeping the change of side inside it.
                let (mut p, mut r, mut sp) = (share(i, j), share(k, l), sa);
                for _ in 0..HALVINGS {
                    let m = [(p[0] + r[0]) / 2.0, (p[1] + r[1]) / 2.0];
                    let Some((sm, c, n)) = side(q, m, false)? else {
                        break;
                    };
                    if sm.abs() <= tolerance / 2.0 {
                        let normal = q.partials(at(m)).and_then(|(du, dv)| unit(cross(du, dv)));
                        if normal.is_some_and(|w| dot(w, n).abs() < max_cos) {
                            found.push(c);
                        }
                        break;
                    }
                    if sm.signum() == sp.signum() {
                        (p, sp) = (m, sm);
                    } else {
                        r = m;
                    }
                }
            }
        }
    }
    Ok(found)
}

/// How far each end of a straight run lies past a finite bend tangent, measured along
/// the run. `inward` points from the bend's anchor into the panel; the tangent is
/// `setback` inside that anchor. Parallel runs and runs clear of the tangent span
/// have no overrun. This reads analytic lines only, independently of tessellation.
#[must_use]
pub fn bend_end_overruns(
    run: [cad_values::Vec2; 2],
    anchor: cad_values::Vec2,
    direction: cad_values::Vec2,
    length: f64,
    inward: f64,
    setback: f64,
    tolerance: f64,
) -> [f64; 2] {
    use crate::prelude::*;
    let [a, b] = run;
    let span = a.dist(b);
    if !span.is_finite() || span <= tolerance {
        return [0.0; 2];
    }
    let normal = cad_values::Vec2::new(-direction.y, direction.x) * inward;
    let tangent = anchor + normal * setback;
    let one = |p: cad_values::Vec2, other: cad_values::Vec2| {
        let depth = -(p - tangent).dot(normal);
        let rate = ((other - p) / span).dot(normal);
        if !depth.is_finite() || depth <= tolerance || rate <= tolerance {
            return 0.0;
        }
        let distance = depth / rate;
        let crossing = p + (other - p) * (distance / span);
        let along = (crossing - tangent).dot(direction);
        if distance <= span + tolerance && along >= -tolerance && along <= length + tolerance {
            distance
        } else {
            0.0
        }
    };
    [one(a, b), one(b, a)]
}

/// The ends of an anchor in its panel chart, as points ready for a spatial placement.
#[must_use]
pub fn anchor_ends(
    origin: cad_values::Vec2,
    direction: cad_values::Vec2,
    length: f64,
) -> [cad_values::Vec2; 2] {
    [origin, origin + direction * length]
}

/// A chart point on a planar panel's surface.
#[must_use]
pub fn chart_surface_point(p: cad_values::Vec2) -> cad_values::Vec3 {
    cad_values::Vec3::new(p.x, p.y, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet on the plane y = x (its parameters (u, v) at (u, u, v), 0 to 2 each way, normal
    /// (1, -1, 0) / sqrt 2) read against the face z-free plane x = 1 for |y| and |z| under 5
    /// (normal +x): they cross along the line (1, 1, v), at 45 degrees. A sheet on the plane
    /// x = 3 never reaches the face, and one on the face's own plane, x = 1 + 1e-12, lies on it.
    struct Planes {
        sheet: fn([f64; 2]) -> [f64; 3],
        du: [f64; 3],
        dv: [f64; 3],
    }

    impl SheetQueries for Planes {
        type Error = ();
        fn point(&self, uv: [f64; 2]) -> Option<[f64; 3]> {
            Some((self.sheet)(uv))
        }
        fn partials(&self, _: [f64; 2]) -> Option<([f64; 3], [f64; 3])> {
            Some((self.du, self.dv))
        }
        fn inside(&mut self, _: [f64; 3]) -> Result<bool, ()> {
            Ok(true)
        }
        fn nearest(&mut self, p: [f64; 3]) -> Result<Nearest, ()> {
            Ok((p[1].abs() < 5.0 && p[2].abs() < 5.0)
                .then_some(([1.0, p[1], p[2]], [1.0, 0.0, 0.0])))
        }
    }

    #[test]
    fn a_sheet_through_a_face_crosses_it_where_they_meet_and_one_beside_it_never_does() {
        let mut diagonal = Planes {
            sheet: |[u, v]| [u, u, v],
            du: [1.0, 1.0, 0.0],
            dv: [0.0, 0.0, 1.0],
        };
        let found = crossings_on_grid(
            &mut diagonal,
            [[0.0, 2.0], [0.0, 2.0]],
            8,
            1e-9,
            0.999_847_695_156_391,
        )
        .unwrap();
        assert!(!found.is_empty());
        for c in &found {
            assert!(
                (c[0] - 1.0).abs() < 1e-15
                    && (c[1] - 1.0).abs() < 1e-9
                    && (0.0..=2.0).contains(&c[2]),
                "{c:?}"
            );
        }
        let mut apart = Planes {
            sheet: |[u, v]| [3.0, u, v],
            du: [0.0, 1.0, 0.0],
            dv: [0.0, 0.0, 1.0],
        };
        assert!(
            crossings_on_grid(&mut apart, [[0.0, 2.0], [0.0, 2.0]], 8, 1e-9, 0.9998)
                .unwrap()
                .is_empty()
        );
        let mut on = Planes {
            sheet: |[u, v]| [1.0 + 1e-12, u, v],
            du: [0.0, 1.0, 0.0],
            dv: [0.0, 0.0, 1.0],
        };
        assert!(
            crossings_on_grid(&mut on, [[0.0, 2.0], [0.0, 2.0]], 8, 1e-9, 0.9998)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn bend_overruns_follow_the_run_and_respect_the_finite_tangent_and_tolerance() {
        use cad_values::Vec2;
        let read = |a, b| {
            bend_end_overruns(
                [a, b],
                Vec2::ZERO,
                Vec2::new(1.0, 0.0),
                40.0,
                1.0,
                4.0,
                1e-6,
            )
        };
        assert_eq!(read(Vec2::ZERO, Vec2::new(0.0, 30.0)), [4.0, 0.0]);
        assert_eq!(read(Vec2::new(0.0, 30.0), Vec2::ZERO), [0.0, 4.0]);
        // A 3-4-5 direction crosses Y=4 after 5 mm along the run.
        assert_eq!(read(Vec2::ZERO, Vec2::new(6.0, 8.0)), [5.0, 0.0]);
        assert_eq!(read(Vec2::new(-1.0, 0.0), Vec2::new(-1.0, 30.0)), [0.0; 2]);
        assert_eq!(read(Vec2::new(0.0, 30.0), Vec2::new(40.0, 30.0)), [0.0; 2]);
        assert_eq!(
            read(Vec2::new(0.0, 4.0 - 1e-7), Vec2::new(0.0, 30.0)),
            [0.0; 2]
        );
    }
}

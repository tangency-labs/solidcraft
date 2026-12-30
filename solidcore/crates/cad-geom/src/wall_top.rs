//! The top of a thin wall: which of its long edges lie open beside the solids the wall is built
//! against, and the radius of the round that runs from one side of it to the other.
//!
//! The kernel holding the solids answers where a line crosses them and whether a point is in them;
//! what to ask, and what the answers make of an edge, is here.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom;

/// A long edge of a wall's top, with the outward unit normals of the top and of the side there.
#[derive(Clone, Debug, PartialEq)]
pub enum TopEdgeRun {
    /// A straight edge between two flat faces.
    Straight {
        /// Its two ends.
        ends: [Vec3; 2],
        /// The normals of the top and the side.
        normals: [Vec3; 2],
    },
    /// Points inside any other edge, each with the normals there.
    Stations(Vec<(Vec3, [Vec3; 2])>),
}

/// How a long edge of a wall's top lies to the solids round it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TopEdgeLie {
    /// Open above and beside it, wherever it is not inside a solid.
    Free,
    /// Against a solid, above or beside it, wherever it is not inside one.
    Covered,
    /// Open in one place and against a solid in another.
    PartlyCovered,
    /// Inside a solid from end to end.
    Buried,
}

/// The points that tell how an edge lies at `at`: one in the wall, one over its top and one
/// beside its side, `step` off the edge. The last two stay half as far within the wall the other
/// way, so a face level with the top beside it, or with the side above it, is told by its material.
fn probes(at: Vec3, [above, beside]: [Vec3; 2], step: f64) -> [Vec3; 3] {
    [
        at - above * step - beside * step,
        at + above * step - beside * (0.5 * step),
        at + beside * step - above * (0.5 * step),
    ]
}

/// How `run` lies to the solids round the wall. `crossings` gives how far along a ray (a point and
/// a unit direction) it meets their faces; `material` whether a point is in or on them. A
/// straight edge is judged between every two crossings, so nothing beside it is passed over, a
/// stretch shorter than `step` aside. Any other edge is judged at its stations.
///
/// # Errors
/// Those of `crossings` and `material`.
pub fn top_edge_lie<E>(
    run: &TopEdgeRun,
    step: f64,
    mut crossings: impl FnMut(Vec3, Vec3) -> Result<Vec<f64>, E>,
    mut material: impl FnMut(Vec3) -> Result<bool, E>,
) -> Result<TopEdgeLie, E> {
    let mut places = Vec::new();
    match run {
        TopEdgeRun::Stations(stations) => {
            places.extend(
                stations
                    .iter()
                    .map(|&(at, normals)| probes(at, normals, step)),
            );
        }
        TopEdgeRun::Straight {
            ends: [a, b],
            normals,
        } => {
            let length = (*b - *a).len();
            if let Some(along) = (*b - *a).normalized() {
                let mut cuts = vec![0.0, length];
                for from in probes(*a, *normals, step) {
                    let found = crossings(from, along)?;
                    cuts.extend(found.into_iter().filter(|at| *at > 0.0 && *at < length));
                }
                cuts.sort_by(f64::total_cmp);
                for (from, to) in cuts.iter().zip(cuts.iter().skip(1)) {
                    if to - from > step {
                        places.push(probes(*a + along * (0.5 * (from + to)), *normals, step));
                    }
                }
            }
        }
    }
    let (mut open, mut covered) = (false, false);
    for [within, above, beside] in places {
        if material(within)? {
            continue;
        }
        if material(above)? || material(beside)? {
            covered = true;
        } else {
            open = true;
        }
    }
    Ok(match (open, covered) {
        (true, false) => TopEdgeLie::Free,
        (true, true) => TopEdgeLie::PartlyCovered,
        (false, true) => TopEdgeLie::Covered,
        (false, false) => TopEdgeLie::Buried,
    })
}

/// A straight long edge of a flat top and the outward unit normal of the flat side it bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TopLine {
    /// The edge's two ends.
    pub ends: [Vec3; 2],
    /// The side's normal.
    pub side: Vec3,
}

/// The radius of the round tangent to the top and to the two sides, across each of `lines` to the
/// one facing it on the same top, whose outward unit normal is `top`. With `w` between the edges,
/// a round takes `r tan(φ / 2)` of the top beside a side at the angle `φ` to it (between their
/// normals), so the two meet at `r = w / (tan(φ₁ / 2) + tan(φ₂ / 2))`: half the width of a wall
/// with parallel sides, more where it widens below the top and less where it narrows.
///
/// `None` for a line with none facing it, or whose distance to it changes along the wall.
#[must_use]
pub fn full_round_radii(top: Vec3, lines: &[TopLine]) -> Vec<Option<f64>> {
    let turn = |line: &TopLine| line.side.cross(top).len() / (1.0 + line.side.dot(top));
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let [a, b] = line.ends;
            let across = (top * line.side.dot(top) - line.side).normalized()?;
            // How far `other`'s line is from `p`, straight across the top, and where on it.
            let reach = |p: Vec3, other: &TopLine| {
                let [c, e] = other.ends;
                let square = (e - c).cross(top);
                let far = (c - p).dot(square) / across.dot(square);
                let on = (p + across * far - c).dot(e - c) / (e - c).dot(e - c);
                (far.is_finite() && on.is_finite()).then_some((far, on))
            };
            let middle = (a + b) * 0.5;
            let tol = 1e-7 * (1.0 + (b - a).len());
            let (width, other) = lines
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .filter_map(|(_, other)| Some((reach(middle, other)?, other)))
                .filter(|((far, on), _)| *far > tol && (-1e-9..=1.0 + 1e-9).contains(on))
                .map(|((far, _), other)| (far, other))
                .min_by(|x, y| x.0.total_cmp(&y.0))?;
            let level = [a, b]
                .iter()
                .all(|p| reach(*p, other).is_some_and(|(far, _)| (far - width).abs() <= tol));
            let radius = width / (turn(line) + turn(other));
            (level && radius.is_finite() && radius > 0.0).then_some(radius)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// A wall 4 wide along x from 0 to 40 with its top at z 10, against the boxes `solids`.
    fn lie(solids: &[[Vec3; 2]], side: f64) -> TopEdgeLie {
        let run = TopEdgeRun::Straight {
            ends: [v(0.0, 2.0 * side, 10.0), v(40.0, 2.0 * side, 10.0)],
            normals: [Vec3::Z, Vec3::Y * side],
        };
        let within = |p: Vec3, [lo, hi]: &[Vec3; 2]| {
            (lo.x..=hi.x).contains(&p.x)
                && (lo.y..=hi.y).contains(&p.y)
                && (lo.z..=hi.z).contains(&p.z)
        };
        let crossings = |from: Vec3, along: Vec3| {
            assert_eq!(along, Vec3::X);
            let hits = solids
                .iter()
                .filter(|b| within(v(b[0].x, from.y, from.z), b))
                .flat_map(|b| [b[0].x - from.x, b[1].x - from.x])
                .collect::<Vec<_>>();
            Ok::<_, ()>(hits)
        };
        top_edge_lie(&run, 0.004, crossings, |p| {
            Ok(solids.iter().any(|b| within(p, b)))
        })
        .unwrap()
    }

    #[test]
    fn a_top_edge_is_free_where_nothing_lies_against_it() {
        // A plate it stands on, and the walls of a box level with its top that it runs into.
        let plate = [v(-9.0, -9.0, -5.0), v(49.0, 9.0, 0.0)];
        let level = [
            [v(-9.0, -9.0, 0.0), v(1.0, 9.0, 10.0)],
            [v(39.0, -9.0, 0.0), v(49.0, 9.0, 10.0)],
        ];
        assert_eq!(lie(&[plate, level[0], level[1]], 1.0), TopEdgeLie::Free);
        assert_eq!(lie(&[], -1.0), TopEdgeLie::Free);
        // A solid it is inside of from end to end.
        assert_eq!(
            lie(&[[v(-9.0, -9.0, 0.0), v(49.0, 9.0, 10.0)]], 1.0),
            TopEdgeLie::Buried
        );
        assert_eq!(
            lie(&[[v(-9.0, -9.0, 0.0), v(49.0, 9.0, 20.0)]], 1.0),
            TopEdgeLie::Buried
        );
    }

    #[test]
    fn a_top_edge_against_a_face_is_covered_there() {
        // Under a plate, beside a wall level with its top, and only for 0.05 of its length.
        assert_eq!(
            lie(&[[v(-9.0, -9.0, 10.0), v(49.0, 9.0, 12.0)]], 1.0),
            TopEdgeLie::Covered
        );
        let beside = [v(-9.0, 2.0, 0.0), v(49.0, 9.0, 10.0)];
        assert_eq!(lie(&[beside], 1.0), TopEdgeLie::Covered);
        assert_eq!(lie(&[beside], -1.0), TopEdgeLie::Free);
        assert_eq!(
            lie(&[[v(20.0, -9.0, 10.0), v(20.05, 9.0, 12.0)]], 1.0),
            TopEdgeLie::PartlyCovered
        );
        // The end a wall stands on is no free one.
        let run = TopEdgeRun::Stations(vec![(v(3.0, 2.0, 0.0), [-Vec3::Z, Vec3::Y])]);
        let stands = top_edge_lie(
            &run,
            0.004,
            |_, _| Ok::<_, ()>(Vec::new()),
            |p| Ok(p.z <= 0.0),
        );
        assert_eq!(stands, Ok(TopEdgeLie::Covered));
    }

    fn line(a: Vec3, b: Vec3, side: Vec3) -> TopLine {
        TopLine {
            ends: [a, b],
            side: side.normalized().unwrap(),
        }
    }

    #[test]
    fn a_full_round_is_tangent_to_the_top_and_both_sides() {
        let wall = |tilt: f64| {
            [
                line(v(0.0, 2.0, 10.0), v(40.0, 2.0, 10.0), v(0.0, 1.0, tilt)),
                line(v(40.0, -2.0, 10.0), v(0.0, -2.0, 10.0), v(0.0, -1.0, tilt)),
            ]
        };
        let near = |found: Vec<Option<f64>>, wanted: f64| {
            assert!(
                found
                    .iter()
                    .all(|r| r.is_some_and(|r| (r - wanted).abs() < 1e-12)),
                "{found:?}, not {wanted}"
            );
        };
        near(full_round_radii(Vec3::Z, &wall(0.0)), 2.0);
        // Sides drafted by α: r = 2 tan(45° + α / 2), wider below, or tan(45° − α / 2), narrower.
        let a = 5f64.to_radians();
        near(
            full_round_radii(Vec3::Z, &wall(a.det_tan())),
            2.0 * (std::f64::consts::FRAC_PI_4 + a / 2.0).det_tan(),
        );
        near(
            full_round_radii(Vec3::Z, &wall(-a.det_tan())),
            2.0 * (std::f64::consts::FRAC_PI_4 - a / 2.0).det_tan(),
        );
        // An L: each line faces the one across its own leg, not the parallel one further off.
        let l = [
            line(v(0.0, -2.0, 0.0), v(22.0, -2.0, 0.0), -Vec3::Y),
            line(v(22.0, -2.0, 0.0), v(22.0, 20.0, 0.0), Vec3::X),
            line(v(18.0, 20.0, 0.0), v(18.0, 2.0, 0.0), -Vec3::X),
            line(v(18.0, 2.0, 0.0), v(0.0, 2.0, 0.0), Vec3::Y),
        ];
        near(full_round_radii(Vec3::Z, &l), 2.0);
    }

    #[test]
    fn a_full_round_needs_a_side_facing_it_at_one_distance() {
        let side = line(v(0.0, 2.0, 0.0), v(40.0, 2.0, 0.0), Vec3::Y);
        assert_eq!(full_round_radii(Vec3::Z, &[side]), [None]);
        let leaning = line(v(0.0, -2.0, 0.0), v(40.0, -3.0, 0.0), v(-1.0, -40.0, 0.0));
        assert_eq!(full_round_radii(Vec3::Z, &[side, leaning]), [None, None]);
        let none = line(v(0.0, 2.0, 0.0), v(0.0, 2.0, 0.0), Vec3::Y);
        assert_eq!(full_round_radii(Vec3::Z, &[none, side]), [None, None]);
    }
}
